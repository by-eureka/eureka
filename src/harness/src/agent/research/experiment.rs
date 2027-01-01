//! A planner can try a calculation or inspect a fully elaborated signature.
//! Each file gets a fresh, offline Lean workspace. Only the bounded transcript
//! returns to the conversation. No output files enter a proof project.
use crate::{
    beam::ToolSpec,
    campaign::plan::Profile,
    runtime,
    sandbox::{Sandbox, SandboxSpec, StartupCleanupFailed},
    storage::private_tempdir,
};
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    num::NonZeroU32,
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

const COMMAND_LIMIT: Duration = Duration::from_secs(240);

pub struct Experiments {
    profile: Profile,
    image: String,
    packages: PathBuf,
    memory_mib: u64,
    cpus: f32,
    remaining: AtomicU32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    code: String,
}

impl Experiments {
    pub fn new(
        profile: Profile,
        image: String,
        packages: PathBuf,
        memory_mib: u64,
        cpus: f32,
        limit: NonZeroU32,
    ) -> Self {
        Self {
            profile,
            image,
            packages,
            memory_mib,
            cpus,
            remaining: AtomicU32::new(limit.get()),
        }
    }

    pub(super) fn spec(&self) -> Option<ToolSpec> {
        if self.remaining.load(Ordering::Relaxed) == 0 {
            return None;
        }
        Some(ToolSpec {
            name: "lean_experiment".into(),
            description: format!(
                "Run a self-contained Lean file in a fresh project with the question's library. \
                 Include imports. Try #eval on small cases, #check for exact hypotheses, or \
                 example for a reduction. No other project files are loaded. Output is untrusted \
                 and cannot certify a proof. Each call has {} seconds. Exit 137 means the run \
                 was killed and any output is partial. Try a smaller calculation.",
                COMMAND_LIMIT.as_secs()
            ),
            input_schema: json!({"type":"object","required":["code"],"additionalProperties":false,
                "properties":{"code":{"type":"string","minLength":1}}}),
            read_only: true,
        })
    }

    pub async fn run(&self, args: Value, stop: &CancellationToken) -> Result<String> {
        let Input { code } = serde_json::from_value(args)?;
        ensure!(!code.trim().is_empty(), "supply a Lean file");
        #[allow(deprecated)] // Keep the Rust 1.91 minimum.
        let before = self
            .remaining
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .map_err(|_| anyhow::anyhow!("no Lean experiments left in this session"))?;
        // Setup and cleanup diagnostics belong to the operator, not the model.
        let log = self.compile(&code, stop).await.map_err(|e| {
            eprintln!("Lean experiment failed: {e:#}");
            anyhow::anyhow!("Lean experiment unavailable")
        })?;
        Ok(format!("Lean experiments remaining: {}\n{log}", before - 1))
    }

    async fn compile(&self, code: &str, stop: &CancellationToken) -> Result<String> {
        let dir = private_tempdir()?;
        let root = dir.path();
        fs::write(root.join("lakefile.toml"), self.profile.lakefile())?;
        fs::write(root.join("lake-manifest.json"), self.profile.manifest())?;
        fs::write(root.join("Experiment.lean"), code)?;
        let spec = SandboxSpec {
            image: self.image.clone(),
            packages: self.packages.clone(),
            network: "none".into(),
            env: runtime::env(),
            tools: None,
            tapis: None,
            memory_mib: self.memory_mib,
            cpus: self.cpus,
            pids: 256,
            run_id: format!("swarm-math-{}", root.file_name().unwrap().to_string_lossy()),
        };
        let sandbox = match Sandbox::create(&spec, "experiment", root).await {
            Ok(sandbox) => sandbox,
            Err(e) => {
                if e.is::<StartupCleanupFailed>() {
                    stop.cancel();
                    let _ = dir.keep();
                }
                return Err(e);
            }
        };
        // Flush each diagnostic before a later #eval can hit the time or memory limit.
        let result = tokio::select! {
            _ = stop.cancelled() => Ok("cancelled".to_owned()),
            log = sandbox.timed_command(
                &["lake", "env", "stdbuf", "-oL", "-eL", "lean", "Experiment.lean"], COMMAND_LIMIT
            ) => log,
        };
        if let Err(e) = sandbox.close().await {
            stop.cancel();
            let _ = dir.keep();
            return Err(e);
        }
        result
    }
}
