//! One hardened Docker container per attempt.
//!
//! Each container has a native Beam/Lean runtime. Networking is disabled by
//! default; an internal Docker network can connect optional retrieval services.
//! Only the attempt root is writable. Prepared dependencies are mounted read-only.
//!
//! Hosts that are themselves a disposable container without Docker, such as
//! First Proof's test machines, run attempts as [`Local`] processes instead. The
//! host container is then the isolation boundary: attempts share its network
//! and resource limits, and run as a separate user that cannot read the
//! harness's credentials.
//!
//! Nothing is cleaned up on drop. Callers must `close` the sandbox before
//! freezing the workspace, and `prune` removes whatever a run left behind.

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
    /// Run attempts as local processes instead of Docker containers.
    pub local: Option<Local>,
}

/// Attempts run in their workspace on this machine, with the image's runtime
/// installed here.
#[derive(Clone, Debug)]
pub struct Local {
    /// Run commands as this `uid:gid`, which owns the attempt workspace. The
    /// harness must run as root to switch, and keeps its credentials to itself.
    pub user: Option<(u32, u32)>,
}

struct LocalAttempt {
    work: PathBuf,
    home: PathBuf,
    user: Option<(u32, u32)>,
}

pub struct Sandbox {
    name: String,
    pod: Option<crate::tapis::TapisPod>,
    local: Option<LocalAttempt>,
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
                pod: Some(pod),
                local: None,
                env: vec![],
                closed: OnceCell::new(),
            });
        }
        if let Some(local) = &spec.local {
            return Self::create_local(spec, local, root);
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
            pod: None,
            local: None,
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

    /// The workspace shares the prepared packages through a link, the image's
    /// paths are replaced by the attempt's own, and a private home stands in
    /// for the container's `/tmp`.
    fn create_local(spec: &SandboxSpec, local: &Local, root: &Path) -> Result<Self> {
        let work = std::fs::canonicalize(root)?;
        let packages = std::fs::canonicalize(&spec.packages)?;
        let link = work.join(".lake/packages");
        std::fs::create_dir_all(work.join(".lake"))?;
        if !link.is_symlink() {
            // An empty mount point from the template is replaced; anything else is an error.
            if link.is_dir() {
                std::fs::remove_dir(&link).context("replace .lake/packages with a link")?;
            }
            std::os::unix::fs::symlink(&packages, &link)?;
        }
        // Removed again if the attempt cannot take it over.
        let home = tempfile::Builder::new().prefix("harness-home-").tempdir()?;
        if let Some((uid, gid)) = local.user {
            for path in [work.as_path(), home.path()] {
                chown_tree(path, uid, gid)?;
                allow_traversal(path)?;
            }
        }
        let home = home.keep();
        let mut env: Vec<_> = spec
            .env
            .iter()
            .filter(|(key, _)| key != "BEAM_SESSION_ROOT" && key != "HOME")
            .cloned()
            .collect();
        env.push((
            "BEAM_SESSION_ROOT".into(),
            work.join(".beam").display().to_string(),
        ));
        env.push(("HOME".into(), home.display().to_string()));
        Ok(Self {
            name: format!(
                "local-{}-{}",
                spec.run_id,
                NEXT.fetch_add(1, Ordering::Relaxed)
            ),
            pod: None,
            local: Some(LocalAttempt {
                work,
                home,
                user: local.user,
            }),
            env,
            closed: OnceCell::new(),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Where commands run: `/work` in a container, the attempt root locally.
    pub fn work(&self) -> PathBuf {
        self.local
            .as_ref()
            .map_or_else(|| PathBuf::from(WORK), |local| local.work.clone())
    }

    /// A command executed inside the container, in `/work`, with stdio piped.
    pub fn command(&self, program: &str, args: &[&str]) -> Command {
        if let Some(pod) = &self.pod {
            return pod.command(program, args);
        }
        if let Some(local) = &self.local {
            // Only `env` is passed in, never the harness's own environment.
            let mut cmd = Command::new(program);
            cmd.args(args)
                .current_dir(&local.work)
                .env_clear()
                .envs(self.env.iter().map(|(key, value)| (key, value)));
            if let Some((uid, gid)) = local.user {
                cmd.uid(uid).gid(gid);
            }
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            return cmd;
        }
        // Only `env` is passed in, never the host environment.
        let mut cmd = Command::new("docker");
        cmd.args(["exec", "-i", "-w", WORK]);
        for (key, value) in &self.env {
            cmd.args(["-e", &format!("{key}={value}")]);
        }
        cmd.arg(&self.name).arg(program).args(args);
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
        if let Some(pod) = &self.pod {
            return pod.file(path.as_str(), limit, None).await;
        }
        Ok(worktrees::read_beneath(root, path, limit)?)
    }

    pub async fn write_file(
        &self,
        root: &Path,
        path: &worktrees::RelPath,
        bytes: &[u8],
    ) -> Result<()> {
        if let Some(pod) = &self.pod {
            pod.file(path.as_str(), 0, Some(bytes)).await?;
            return Ok(());
        }
        worktrees::replace_beneath(root, path, bytes)?;
        // The attempt's commands must still be able to edit what a tool wrote.
        if let Some((uid, gid)) = self.local.as_ref().and_then(|local| local.user) {
            std::os::unix::fs::lchown(root.join(path.as_str()), Some(uid), Some(gid))?;
        }
        Ok(())
    }

    /// A pod has no host bind mount. Capture only the candidate, into the private
    /// verifier-side attempt. A failed capture must never publish its old seed.
    pub async fn collect_target(&self, root: &Path, path: &worktrees::RelPath) -> Result<()> {
        if let Some(pod) = &self.pod {
            let bytes = pod.file(path.as_str(), 4 * 1024 * 1024, None).await?;
            worktrees::replace_beneath(root, path, &bytes)?;
        }
        Ok(())
    }

    /// Stop and delete this attempt's sandbox.
    pub async fn close(&self) -> Result<()> {
        self.closed
            .get_or_try_init(|| async {
                if let Some(pod) = &self.pod {
                    return pod.close().await;
                }
                if let Some(local) = &self.local {
                    return match std::fs::remove_dir_all(&local.home) {
                        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                            Err(error).context("remove attempt home")
                        }
                        _ => Ok(()),
                    };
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

/// Hand a workspace to the attempt user without following links out of it.
/// Let another user reach `path` through private parents, such as the store's
/// attempt directories: add search permission for others where it is missing,
/// never read or write. Every attempt runs as the same user, so attempts are
/// separated from the controller, not from each other.
fn allow_traversal(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for dir in path.ancestors().skip(1) {
        let mode = std::fs::metadata(dir)?.permissions().mode();
        if mode & 0o001 == 0 {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode | 0o001))
                .context(format!("let attempts reach {}", dir.display()))?;
        }
    }
    Ok(())
}

fn chown_tree(path: &Path, uid: u32, gid: u32) -> Result<()> {
    std::os::unix::fs::lchown(path, Some(uid), Some(gid))
        .with_context(|| format!("chown {}", path.display()))?;
    if std::fs::symlink_metadata(path)?.is_dir() {
        for entry in std::fs::read_dir(path)? {
            chown_tree(&entry?.path(), uid, gid)?;
        }
    }
    Ok(())
}

/// Run a docker CLI command to completion; stdout on success, stderr in the error.
async fn run(mut cmd: Command) -> Result<String> {
    let output = tokio::time::timeout(
        Duration::from_secs(30),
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
            local: None,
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

    fn local_spec(dir: &Path, user: Option<(u32, u32)>) -> SandboxSpec {
        let packages = dir.join("packages");
        std::fs::create_dir_all(&packages).unwrap();
        std::fs::write(packages.join("marker"), "prepared").unwrap();
        SandboxSpec {
            image: "unused".into(),
            tapis: None,
            network: "none".into(),
            packages,
            run_id: "unit".into(),
            memory_mib: 64,
            cpus: 1.0,
            pids: 16,
            env: vec![
                ("PATH".into(), "/usr/bin:/bin".into()),
                ("BEAM_SESSION_ROOT".into(), "/work/.beam".into()),
                ("HOME".into(), "/tmp/home".into()),
                ("HARNESS_TEST_VAR".into(), "visible".into()),
            ],
            tools: None,
            local: Some(Local { user }),
        }
    }

    #[tokio::test]
    async fn local_attempts_run_in_their_workspace_with_only_the_given_environment() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir_all(root.join(".lake/packages")).unwrap();
        let meta = std::fs::metadata(dir.path()).unwrap();
        let spec = local_spec(dir.path(), Some((meta.uid(), meta.gid())));
        // A private parent, like the store's attempt directories.
        use std::os::unix::fs::PermissionsExt;
        let private = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(dir.path(), private).unwrap();
        let sandbox = Sandbox::create(&spec, "lead", &root).await.unwrap();
        let work = std::fs::canonicalize(&root).unwrap();
        assert_eq!(sandbox.work(), work);
        assert!(sandbox.name().starts_with("local-unit-"));
        // The attempt's user can now traverse it, but not list it.
        let mode = std::fs::metadata(dir.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o701);
        let home = sandbox.local.as_ref().unwrap().home.clone();
        let output = sandbox
            .shell(
                "pwd; env | sort; cat .lake/packages/marker",
                Duration::from_secs(10),
            )
            .await
            .unwrap();
        let expected = format!(
            "{work}\nBEAM_SESSION_ROOT={work}/.beam\nHARNESS_TEST_VAR=visible\nHOME={home}\nPATH=/usr/bin:/bin\n",
            work = work.display(),
            home = home.display(),
        );
        assert!(output.starts_with(&expected), "{output}");
        assert!(output.contains("prepared"), "{output}");
        assert!(output.ends_with("--- exit status: 0 ---"), "{output}");
        let path = worktrees::RelPath::new("Writeup.tex").unwrap();
        sandbox.write_file(&work, &path, b"x\n").await.unwrap();
        let output = sandbox
            .shell(
                "echo y >> Writeup.tex && cat Writeup.tex",
                Duration::from_secs(10),
            )
            .await
            .unwrap();
        assert!(output.starts_with("x\ny\n"), "{output}");
        assert_eq!(
            sandbox.read_file(&work, &path, 16).await.unwrap(),
            b"x\ny\n"
        );
        sandbox.collect_target(&work, &path).await.unwrap();
        // A second attempt on a prepared workspace keeps the link.
        let again = Sandbox::create(&local_spec(dir.path(), None), "helper", &root)
            .await
            .unwrap();
        let output = again
            .shell("cat .lake/packages/marker", Duration::from_secs(10))
            .await
            .unwrap();
        assert!(output.starts_with("prepared"), "{output}");
        again.write_file(&work, &path, b"z").await.unwrap();
        for attempt in [&sandbox, &again] {
            attempt.close().await.unwrap();
            attempt.close().await.unwrap();
        }
        assert!(!home.exists());
    }

    #[tokio::test]
    async fn local_attempts_report_workspaces_and_homes_they_cannot_take_over() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir_all(root.join(".lake/packages/stale")).unwrap();
        let error = Sandbox::create(&local_spec(dir.path(), None), "lead", &root)
            .await
            .err()
            .unwrap();
        assert!(
            format!("{error:#}").starts_with("replace .lake/packages with a link"),
            "{error:#}"
        );
        std::fs::remove_dir_all(root.join(".lake")).unwrap();
        // Only root can give the workspace to another user.
        let unprivileged = std::fs::metadata(dir.path()).unwrap().uid() != 0;
        let refused = Sandbox::create(&local_spec(dir.path(), Some((0, 0))), "lead", &root).await;
        assert_eq!(
            refused
                .err()
                .map(|error| format!("{error:#}").starts_with("chown ")),
            unprivileged.then_some(true)
        );
        let sandbox = Sandbox::create(&local_spec(dir.path(), None), "lead", &root)
            .await
            .unwrap();
        let home = sandbox.local.as_ref().unwrap().home.clone();
        std::fs::remove_dir_all(&home).unwrap();
        std::fs::write(&home, "not a directory").unwrap();
        let error = sandbox.close().await.unwrap_err();
        assert!(
            format!("{error:#}").starts_with("remove attempt home"),
            "{error:#}"
        );
        std::fs::remove_file(&home).unwrap();
        let gone = Sandbox::create(&local_spec(dir.path(), None), "lead", &root)
            .await
            .unwrap();
        std::fs::remove_dir_all(&gone.local.as_ref().unwrap().home).unwrap();
        gone.close().await.unwrap();
    }

    #[test]
    fn beam_server_starts_in_the_attempt_workspace_with_the_image_environment() {
        let sandbox = Sandbox {
            name: "proof-attempt".into(),
            pod: None,
            local: None,
            env: crate::runtime::env(),
            closed: OnceCell::new(),
        };
        assert_eq!(sandbox.work(), Path::new(WORK));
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
