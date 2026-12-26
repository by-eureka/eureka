//! One hardened Docker container per attempt.
//!
//! Each container has a native Beam/Lean runtime. Networking is disabled by
//! default; an internal Docker network can connect optional retrieval services.
//! Only the attempt root is writable. Prepared dependencies are mounted read-only.
//!
//! With the image `local`, attempts are processes on this machine instead. That is for a host
//! which is itself a disposable container without Docker, such as First Proof's. Each attempt
//! then has its own user, and the launcher of [`crate::confine`] gives it no network and no
//! files but the system, the packages, its project and a home directory. A watchdog bounds its
//! memory. There is no CPU limit, and /proc shows the other processes.
//!
//! Nothing is cleaned up on drop. Callers must `close` the sandbox before
//! freezing the workspace, and `prune` removes whatever a run left behind.

use crate::confine;
use anyhow::{Context, Result, bail};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::OnceCell;

/// Path of the attempt root as seen from inside the container.
pub const WORK: &str = "/work";
const HOME: &str = "/tmp/home";
static NEXT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug)]
pub struct SandboxSpec {
    /// Image containing the pinned Lean SDK and native Beam runtime.
    pub image: String,
    pub tapis: Option<crate::tapis::TapisSpec>,
    /// Docker network name, or `none` for disconnected execution.
    pub network: String,
    /// Host directory holding the image's prepared `.lake/packages`.
    pub packages: PathBuf,
    /// Labels every container with this run so crashed runs can be pruned.
    pub run_id: String,
    pub memory_mib: u64,
    pub cpus: f32,
    pub pids: u32,
    /// Explicit runtime environment passed to every command; no host credentials.
    pub env: Vec<(String, String)>,
    /// Resolved controller image and internal network for optional TACC tools.
    pub tools: Option<(String, String)>,
}

enum Backend {
    Docker {
        packages: PathBuf,
    },
    Local {
        packages: PathBuf,
        work: PathBuf,
        home: PathBuf,
        user: u32,
    },
    Tapis(crate::tapis::TapisPod),
}

pub struct Sandbox {
    name: String,
    backend: Backend,
    env: Vec<(String, String)>,
    closed: OnceCell<()>,
}

/// Docker could still hold the workspace mount after both operations failed.
#[derive(Debug, thiserror::Error)]
#[error("{startup:#}. Docker startup cleanup also failed ({cleanup:#})")]
pub(crate) struct StartupCleanupFailed {
    startup: anyhow::Error,
    cleanup: anyhow::Error,
}

impl Sandbox {
    /// Start a container for the attempt at `root`. Returns once it is running.
    pub async fn create(spec: &SandboxSpec, attempt: &str, root: &Path) -> Result<Self> {
        if let Some(tapis) = &spec.tapis {
            let (name, pod) = tapis
                .create(attempt, root, &spec.image, spec.memory_mib, spec.cpus)
                .await?;
            return Ok(Self {
                name,
                backend: Backend::Tapis(pod),
                env: vec![],
                closed: OnceCell::new(),
            });
        }
        if spec.image == confine::LOCAL {
            return Self::create_local(spec, root);
        }
        let root = std::fs::canonicalize(root)?;
        let packages = std::fs::canonicalize(&spec.packages)?;
        // Docker would create a missing mount point as root; keep it ours.
        std::fs::create_dir_all(root.join(".lake/packages"))?;
        // Files the agent creates must belong to the harness user, like the root.
        let meta = std::fs::metadata(&root)?;
        let name = format!(
            "harness-{}-{}",
            spec.run_id,
            NEXT.fetch_add(1, Ordering::Relaxed)
        );

        let mut cmd = Command::new("docker");
        // The container only sleeps; all work goes through `docker exec`.
        cmd.args(["run", "-d", "--name", &name])
            .args(["--label", &format!("harness.run={}", spec.run_id)])
            .args(["--label", &format!("harness.attempt={attempt}")])
            .args(["--network", &spec.network])
            .args(["--read-only", "--tmpfs", "/tmp:rw,size=2g"])
            .args(["--cap-drop", "ALL", "--security-opt", "no-new-privileges"])
            .args(["--pids-limit", &spec.pids.to_string()])
            .args(["--memory", &format!("{}m", spec.memory_mib)])
            .args(["--cpus", &spec.cpus.to_string()])
            .args(["--user", &format!("{}:{}", meta.uid(), meta.gid())])
            .args(["-e", &format!("HOME={HOME}")])
            .args(["-v", &format!("{}:{WORK}:rw", root.display())])
            .args([
                "-v",
                &format!("{}:{WORK}/.lake/packages:ro", packages.display()),
            ])
            .args(["-w", WORK, "--entrypoint", "sleep", &spec.image, "infinity"]);
        let sandbox = Self {
            name,
            backend: Backend::Docker { packages },
            env: spec.env.clone(),
            closed: OnceCell::new(),
        };
        // HOME must exist for Lean and Beam; /tmp is the only scratch space.
        let startup = match run(cmd).await.context("docker run") {
            Ok(_) => run(sandbox.command("mkdir", &["-p", HOME]))
                .await
                .context("prepare Docker sandbox home"),
            Err(error) => Err(error),
        };
        if let Err(startup) = startup {
            return match sandbox.close().await {
                Ok(()) => Err(startup),
                Err(cleanup) => Err(StartupCleanupFailed { startup, cleanup }.into()),
            };
        }
        Ok(sandbox)
    }

    fn create_local(spec: &SandboxSpec, root: &Path) -> Result<Self> {
        anyhow::ensure!(confine::is_root(), "local attempts need root");
        let work = std::fs::canonicalize(root)?;
        let packages = std::fs::canonicalize(&spec.packages)?;
        let link = work.join(".lake/packages");
        std::fs::create_dir_all(work.join(".lake"))?;
        if !link.is_symlink() {
            // An empty mount point from the template goes. Anything else is an error.
            if link.is_dir() {
                std::fs::remove_dir(&link).context("replace .lake/packages with a link")?;
            }
            std::os::unix::fs::symlink(&packages, &link)?;
        }
        let home = tempfile::Builder::new().prefix("attempt-").tempdir()?;
        let user = confine::attempt_user(spec.memory_mib << 20, &[&work, home.path()]);
        for path in [work.as_path(), home.path()] {
            let shared = confine::give(path, user).and_then(|()| confine::allow_traversal(path));
            if let Err(error) = shared {
                confine::release(user)?;
                return Err(error);
            }
        }
        let home = home.keep();
        let mut env = spec.env.clone();
        for (name, value) in &mut env {
            if name == "BEAM_SESSION_ROOT" {
                *value = work.join(".beam").display().to_string();
            }
        }
        env.push(("HOME".into(), home.display().to_string()));
        env.push(("TMPDIR".into(), home.display().to_string()));
        Ok(Self {
            name: format!("local-{user}"),
            backend: Backend::Local {
                packages,
                work,
                home,
                user,
            },
            env,
            closed: OnceCell::new(),
        })
    }

    /// Where commands see the project: `/work` in a container, its real path locally.
    pub fn work(&self) -> String {
        match &self.backend {
            Backend::Local { work, .. } => work.display().to_string(),
            _ => WORK.into(),
        }
    }

    /// Run a pod's extra MCP server on the controller with read-only inputs.
    /// Only the provider's tool arguments reach it. Proof code stays in the pod.
    pub fn controller_tool(
        spec: &SandboxSpec,
        attempt: &str,
        root: &Path,
        program: &str,
        args: &[&str],
    ) -> Result<Option<Command>> {
        let (Some(_), Some((image, network))) = (&spec.tapis, &spec.tools) else {
            return Ok(None);
        };
        let root = std::fs::canonicalize(root)?;
        let packages = std::fs::canonicalize(&spec.packages)?;
        // The project is mounted read-only, so the mount point for the packages must
        // exist already (as it does for a Docker sandbox). Staging to the pod skips .lake.
        std::fs::create_dir_all(root.join(".lake/packages"))?;
        let meta = std::fs::metadata(&root)?;
        let mut cmd = Command::new("docker");
        cmd.args(["run", "--rm", "--pull=never", "-i", "--init"])
            .args(["--label", &format!("harness.run={}", spec.run_id)])
            .args(["--label", &format!("harness.attempt={attempt}")])
            .args(["--network", network])
            .args(["--read-only", "--tmpfs", "/tmp:rw,size=256m"])
            .args(["--cap-drop", "ALL", "--security-opt", "no-new-privileges"])
            .args(["--pids-limit", "128", "--memory", "1g", "--cpus", "1"])
            .args(["--user", &format!("{}:{}", meta.uid(), meta.gid())])
            .args(["-e", &format!("HOME={HOME}")])
            .args([
                "--mount",
                &format!("type=bind,src={},dst={WORK},readonly", root.display()),
            ])
            .args([
                "--mount",
                &format!(
                    "type=bind,src={},dst={WORK}/.lake/packages,readonly",
                    packages.display()
                ),
            ])
            .args(["-w", WORK, "--entrypoint", program, image])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        Ok(Some(cmd))
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// A command executed inside the container, in `/work`, with stdio piped.
    pub fn command(&self, program: &str, args: &[&str]) -> Command {
        if let Backend::Tapis(pod) = &self.backend {
            return pod.command(program, args);
        }
        // Only `env` is passed in, never the host environment.
        let mut cmd = if let Backend::Local {
            packages,
            work,
            home,
            user,
        } = &self.backend
        {
            let mut cmd = Command::new(confine::LAUNCHER);
            cmd.args(["--uid", &user.to_string(), "--unshare-all", "--clearenv"])
                .args(["--ro-bind", "/", "/", "--ro-bind"])
                .args([packages, packages]);
            for path in [work, home] {
                cmd.arg("--bind").args([path, path]);
            }
            for (key, value) in &self.env {
                cmd.args(["--setenv", key, value]);
            }
            cmd.arg("--chdir").arg(work).arg("--");
            cmd
        } else {
            let mut cmd = Command::new("docker");
            cmd.args(["exec", "-i", "-w", WORK]);
            for (key, value) in &self.env {
                cmd.args(["-e", &format!("{key}={value}")]);
            }
            cmd.arg(&self.name);
            cmd
        };
        cmd.arg(program).args(args);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        cmd
    }

    /// The in-container timer kills the process group, including descendants.
    /// The host watchdog also covers a wedged Docker exec and inherited pipes.
    pub async fn shell(&self, script: &str, timeout: Duration) -> Result<String> {
        self.timed_command(&["bash", "-c", script], timeout).await
    }

    /// Run argv directly, with the same limits and process cleanup as the shell tool.
    pub async fn timed_command(&self, argv: &[&str], timeout: Duration) -> Result<String> {
        let seconds = timeout.as_secs_f64().to_string();
        let mut args = vec!["--signal=KILL", "--kill-after=2s", &seconds];
        args.extend_from_slice(argv);
        let mut child = self
            .command("timeout", &args)
            .stdin(Stdio::null())
            .spawn()
            .context("spawn sandbox shell")?;
        let stdout = child.stdout.take().context("shell stdout")?;
        let stderr = child.stderr.take().context("shell stderr")?;
        let wait = async {
            // Read both pipes while waiting, or a noisy command blocks on a full pipe.
            let (status, stdout, stderr) =
                tokio::try_join!(child.wait(), bounded_read(stdout), bounded_read(stderr))?;
            Ok::<_, std::io::Error>((status, stdout, stderr))
        };
        match tokio::time::timeout(timeout + Duration::from_secs(10), wait).await {
            // A failing command is a normal result; the model sees its exit code
            // (137 after a timeout).
            Ok(Ok((status, stdout, stderr))) => Ok(format!(
                "{stdout}\n--- stderr ---\n{stderr}\n--- exit status: {} ---",
                status.code().unwrap_or(-1)
            )),
            failure => {
                // We can't tell what is still running inside, so stop the
                // container. tools::Shell then cancels the attempt.
                self.close()
                    .await
                    .context("stop sandbox after shell watchdog failure")?;
                anyhow::bail!("shell watchdog/transport failed; sandbox stopped: {failure:?}")
            }
        }
    }

    pub async fn read_file(
        &self,
        root: &Path,
        path: &worktrees::RelPath,
        limit: u64,
    ) -> Result<Vec<u8>> {
        match &self.backend {
            Backend::Tapis(pod) => pod.file(path.as_str(), limit, None).await,
            Backend::Docker { packages } | Backend::Local { packages, .. } => {
                // The bind mount shadows an empty directory in the host worktree.
                // Resolve the original mount directly, with the same bounds and
                // symlink policy as project reads.
                if let Some(file) = path.as_str().strip_prefix(".lake/packages/") {
                    let relative = worktrees::RelPath::new(file)?;
                    return Ok(worktrees::read_beneath(packages, &relative, limit)?);
                }
                Ok(worktrees::read_beneath(root, path, limit)?)
            }
        }
    }

    pub async fn write_file(
        &self,
        root: &Path,
        path: &worktrees::RelPath,
        bytes: &[u8],
    ) -> Result<()> {
        anyhow::ensure!(
            !path.as_path().starts_with(".lake/packages"),
            "packages are read-only"
        );
        if let Backend::Tapis(pod) = &self.backend {
            pod.file(path.as_str(), 0, Some(bytes)).await?;
            return Ok(());
        }
        Ok(worktrees::replace_beneath(root, path, bytes)?)
    }

    /// A pod has no host bind mount. Capture only the candidate, into the private
    /// verifier-side attempt. A failed capture must never publish its old seed.
    pub async fn collect_target(&self, root: &Path, path: &worktrees::RelPath) -> Result<()> {
        if let Backend::Tapis(pod) = &self.backend {
            let bytes = pod.file(path.as_str(), 4 * 1024 * 1024, None).await?;
            worktrees::replace_beneath(root, path, &bytes)?;
        }
        Ok(())
    }

    /// Stop and delete this attempt's sandbox.
    pub async fn close(&self) -> Result<()> {
        self.closed
            .get_or_try_init(|| async {
                if let Backend::Tapis(pod) = &self.backend {
                    return pod.close().await;
                }
                if let Backend::Local {
                    work, home, user, ..
                } = &self.backend
                {
                    // Take the project back, since a later attempt could get the same user.
                    confine::release(*user)?;
                    std::fs::remove_dir_all(home)?;
                    return confine::give(work, 0);
                }
                let mut cmd = Command::new("docker");
                cmd.args(["rm", "-f", &self.name]);
                run(cmd).await.context("docker rm")?;
                Ok(())
            })
            .await
            .copied()
    }
}

/// Remove every container of `run_id`, e.g. after a crash. Returns the count.
pub async fn prune(run_id: &str) -> Result<usize> {
    let mut list = Command::new("docker");
    list.args([
        "ps",
        "-aq",
        "--filter",
        &format!("label=harness.run={run_id}"),
    ]);
    let ids = run(list).await?;
    let ids: Vec<&str> = ids.split_whitespace().collect();
    if !ids.is_empty() {
        let mut rm = Command::new("docker");
        rm.args(["rm", "-f"]).args(&ids);
        run(rm).await?;
    }
    Ok(ids.len())
}

/// Run a docker CLI command to completion; stdout on success, stderr in the error.
async fn run(mut cmd: Command) -> Result<String> {
    // A container starts in under a second, but Docker has been seen to take 30.
    // Giving up ends the attempt, or the whole question during an audit.
    let output = tokio::time::timeout(
        Duration::from_secs(120),
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("docker command timed out")?
    .context("spawn docker")?;
    if !output.status.success() {
        bail!(
            "docker exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

// Drain the stream to EOF, keeping a bounded head and tail. Reading past the
// cap keeps the writer from blocking on a full pipe.
async fn bounded_read(mut reader: impl AsyncRead + Unpin) -> std::io::Result<String> {
    const HALF: usize = 16 * 1024;
    let mut head = Vec::new();
    let mut tail = std::collections::VecDeque::new();
    let mut total = 0;
    let mut buffer = [0; 8192];
    loop {
        let n = reader.read(&mut buffer).await?;
        if n == 0 {
            break;
        }
        total += n;
        let take = n.min(HALF - head.len());
        head.extend_from_slice(&buffer[..take]);
        for byte in &buffer[take..n] {
            if tail.len() == HALF {
                tail.pop_front();
            }
            tail.push_back(*byte);
        }
    }
    let omitted = total - head.len() - tail.len();
    if omitted > 0 {
        head.extend_from_slice(format!("\n...[{omitted} bytes omitted]...\n").as_bytes());
    }
    head.extend(tail);
    Ok(String::from_utf8_lossy(&head).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(dir: &Path, pod: bool, tools: bool) -> SandboxSpec {
        SandboxSpec {
            image: "pod-image".into(),
            tapis: pod.then(|| crate::tapis::TapisSpec {
                backend: dir.join("backend"),
                artifacts: dir.join("attempts"),
            }),
            network: "none".into(),
            packages: dir.join("packages"),
            run_id: "run".into(),
            memory_mib: 512,
            cpus: 1.0,
            pids: 64,
            env: Vec::new(),
            tools: tools.then(|| ("tools-image".into(), "agents".into())),
        }
    }

    #[test]
    fn extra_servers_run_on_the_controller_only_for_pods_with_a_tools_host() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(dir.path().join("packages")).unwrap();
        let tool = |pod, tools| {
            Sandbox::controller_tool(
                &spec(dir.path(), pod, tools),
                "attempt-1",
                &root,
                "python",
                &["server.py"],
            )
            .unwrap()
        };
        // A Docker sandbox runs its own servers, and a pod without a tools host has none.
        assert!(tool(false, true).is_none());
        assert!(tool(true, false).is_none());
        let command = tool(true, true).unwrap();
        let args: Vec<String> = command
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let has = |a: &str, b: &str| args.windows(2).any(|w| w[0] == a && w[1] == b);
        assert!(has("--network", "agents"));
        assert!(has("--entrypoint", "python"));
        assert!(has("--cap-drop", "ALL"));
        assert!(has("--security-opt", "no-new-privileges"));
        assert!(args.iter().any(|a| a == "--read-only"));
        assert!(args.iter().any(|a| a == "--rm"));
        assert!(args.iter().any(|a| a == "--pull=never"));
        // The template and the packages are read-only, and the mount point exists beforehand.
        assert!(args.iter().any(|a| a.ends_with(",dst=/work,readonly")));
        assert!(
            args.iter()
                .any(|a| a.ends_with(",dst=/work/.lake/packages,readonly"))
        );
        assert!(root.join(".lake/packages").is_dir());
        assert_eq!(&args[args.len() - 2..], ["tools-image", "server.py"]);
    }

    #[tokio::test]
    async fn package_reads_respect_the_mount_and_reject_links_and_writes() -> Result<()> {
        use std::{fs, os::unix::fs::symlink};
        use worktrees::RelPath;

        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let packages = root.join("deps");
        fs::create_dir_all(packages.join("lib"))?;
        fs::write(packages.join("lib/A.lean"), "source")?;
        fs::create_dir_all(root.join(".lake/packages/lib"))?;
        fs::write(root.join(".lake/packages/lib/A.lean"), "shadowed")?;
        fs::write(root.join(".lake/packages/lib/B.lean"), "hidden")?;
        symlink(root, packages.join("link"))?;
        symlink(packages.join("lib/A.lean"), packages.join("lib/link"))?;
        let sandbox = Sandbox {
            name: "test".into(),
            backend: Backend::Docker { packages },
            env: vec![],
            closed: OnceCell::new(),
        };
        let file = RelPath::new(".lake/packages/lib/A.lean")?;
        assert_eq!(sandbox.read_file(root, &file, 6).await?, b"source");
        assert!(sandbox.read_file(root, &file, 5).await.is_err());
        assert!(sandbox.write_file(root, &file, b"override").await.is_err());
        for name in ["lib/B.lean", "lib/link", "link/deps/lib/A.lean"] {
            let path = RelPath::new(format!(".lake/packages/{name}"))?;
            assert!(sandbox.read_file(root, &path, 100).await.is_err());
        }
        let work = RelPath::new(".lake/packages-old")?;
        sandbox.write_file(root, &work, b"local").await?;
        assert_eq!(sandbox.read_file(root, &work, 5).await?, b"local");
        Ok(())
    }

    #[tokio::test]
    async fn bounded_output_keeps_complete_utf8_and_counts_only_discarded_bytes() {
        const HALF: usize = 16 * 1024;
        // The first byte of the Lean turnstile is the last byte of the head.
        let diagnostic = format!("{}⊢{}", "x".repeat(HALF - 1), "y".repeat(HALF - 2));
        assert_eq!(diagnostic.len(), 2 * HALF);
        assert_eq!(
            bounded_read(diagnostic.as_bytes()).await.unwrap(),
            diagnostic
        );

        let head = "α".repeat(HALF / 2);
        let tail = "β".repeat(HALF / 2);
        let long = format!("{head}∀{tail}");
        assert_eq!(
            bounded_read(long.as_bytes()).await.unwrap(),
            format!("{head}\n...[3 bytes omitted]...\n{tail}")
        );
    }

    #[test]
    fn beam_server_starts_in_the_attempt_workspace_with_the_image_environment() {
        let sandbox = Sandbox {
            name: "proof-attempt".into(),
            backend: Backend::Docker {
                packages: PathBuf::from("packages"),
            },
            env: crate::runtime::env(),
            closed: OnceCell::new(),
        };
        let cmd = crate::runtime::mcp(&sandbox);
        let cmd = cmd.as_std();
        assert_eq!(cmd.get_program(), "docker");
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            [
                "exec",
                "-i",
                "-w",
                "/work",
                "-e",
                "PATH=/opt/lean/bin:/usr/local/bin:/usr/bin:/bin",
                "-e",
                "BEAM_SESSION_ROOT=/work/.beam",
                "-e",
                "ELAN_HOME=/opt/elan",
                "proof-attempt",
                "/opt/lean/bin/lean-beam-mcp",
            ]
        );
    }
}
