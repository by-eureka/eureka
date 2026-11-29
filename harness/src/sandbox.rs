//! One hardened Docker container per attempt.
//!
//! Each container has a native Beam/Lean runtime. Networking is disabled by
//! default; an internal Docker network can connect optional retrieval services.
//! Only the attempt root is writable. Prepared dependencies are mounted read-only.
//!
//! Nothing is cleaned up on drop. Callers must `close` the sandbox before
//! freezing the workspace, and `prune` removes whatever a run left behind.

use anyhow::{Context, Result, bail};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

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
    /// For pod attempts: the image and internal Docker network in which extra MCP servers
    /// (the retrieval tools) run on the controller, since a pod has no network.
    pub tools: Option<(String, String)>,
}

pub struct Sandbox {
    name: String,
    pod: Option<crate::tapis::TapisPod>,
    env: Vec<(String, String)>,
    closed: AtomicBool,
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
                env: vec![],
                closed: AtomicBool::new(false),
            });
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
        let started = run(cmd).await.context("docker run");
        let sandbox = Self {
            name,
            pod: None,
            env: spec.env.clone(),
            closed: AtomicBool::new(false),
        };
        if let Err(error) = started {
            let _ = sandbox.close().await;
            return Err(error);
        }
        // HOME must exist for Lean and Beam; /tmp is the only scratch space.
        if let Err(error) = run(sandbox.command("mkdir", &["-p", HOME])).await {
            sandbox.close().await?;
            return Err(error);
        }
        Ok(sandbox)
    }

    /// An extra MCP server for a pod attempt, run on the controller. A pod cannot open a
    /// network connection, so its retrieval tools run here instead: in a throwaway
    /// container of the tools image on the internal retrieval network, with the attempt's
    /// trusted template and the prepared packages mounted read-only. Only tool arguments
    /// chosen by the model reach it; no code from the pod runs in it. The container ends
    /// when its input closes. None when the attempt is not a pod or no tools host is set.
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
        cmd.args(["run", "--rm", "-i", "--init"])
            .args(["--label", &format!("harness.run={}", spec.run_id)])
            .args(["--label", &format!("harness.attempt={attempt}")])
            .args(["--network", network])
            .args(["--read-only", "--tmpfs", "/tmp:rw,size=256m"])
            .args(["--cap-drop", "ALL", "--security-opt", "no-new-privileges"])
            .args(["--pids-limit", "128", "--memory", "1g", "--cpus", "1"])
            .args(["--user", &format!("{}:{}", meta.uid(), meta.gid())])
            .args(["-e", &format!("HOME={HOME}")])
            .args(["-v", &format!("{}:{WORK}:ro", root.display())])
            .args([
                "-v",
                &format!("{}:{WORK}/.lake/packages:ro", packages.display()),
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
        if let Some(pod) = &self.pod {
            return pod.command(program, args);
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
        Ok(worktrees::replace_beneath(root, path, bytes)?)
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
        if self.closed.load(Ordering::SeqCst) {
            return Ok(());
        }
        if let Some(pod) = &self.pod {
            pod.close().await?;
            self.closed.store(true, Ordering::SeqCst);
            return Ok(());
        }
        let mut cmd = Command::new("docker");
        cmd.args(["rm", "-f", &self.name]);
        run(cmd).await.context("docker rm")?;
        self.closed.store(true, Ordering::SeqCst);
        Ok(())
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
    let mut out = String::from_utf8_lossy(&head).into_owned();
    let omitted = total - head.len() - tail.len();
    if omitted > 0 {
        out.push_str(&format!("\n...[{omitted} bytes omitted]...\n"));
    }
    out.push_str(&String::from_utf8_lossy(tail.make_contiguous()));
    Ok(out)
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
        assert!(
            has("--network", "agents") && has("--entrypoint", "python") && has("--cap-drop", "ALL")
        );
        assert!(args.iter().any(|a| a == "--read-only") && args.iter().any(|a| a == "--rm"));
        // The template and the packages are read-only, and the mount point exists beforehand.
        assert!(args.iter().any(|a| a.ends_with(":/work:ro")));
        assert!(args.iter().any(|a| a.ends_with(":/work/.lake/packages:ro")));
        assert!(root.join(".lake/packages").is_dir());
        assert_eq!(&args[args.len() - 2..], ["tools-image", "server.py"]);
    }
}
