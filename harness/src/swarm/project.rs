//! Construct the same private Lean workspace for every swarm operation.
use super::{Cli, WorkerOptions, Workflow, import_header, plan::Profile};
use anyhow::Result;
use serde_json::json;
use std::{fs, path::Path};

impl Cli {
    /// A private worker has no shell, network, credentials in its project or
    /// shared mutable files. The caller explicitly grants board and helper access.
    pub(super) fn isolated(
        attempt: &Path,
        runtime: WorkerOptions,
        workflow: Workflow,
    ) -> Result<Self> {
        let store = attempt.join("store");
        fs::create_dir(&store)?;
        Ok(Self {
            runtime,
            workflow,
            template: attempt.join("template"),
            store,
            trace: attempt.join("trace.jsonl"),
            board_agent: None,
            helper_budget: 0,
            helper_model: None,
            prompt: None,
            target: None,
            agents: 1,
            tapis_backend: None,
            network: "none".into(),
            verify_shorter_at_limit: false,
            no_shell: true,
            cache_dir: None,
            capture_requests: false,
            mcp: vec![],
            tools_image: None,
            tools_network: None,
            seed: None,
            verify_only: None,
            refute: None,
            dont_give_up: true,
        })
    }
}

pub(super) fn write(
    template: &Path,
    profile: &Profile,
    challenge: &str,
    theorems: &[String],
    imports: &[String],
) -> Result<()> {
    fs::create_dir_all(template.join("Proofs"))?;
    for (name, data) in [
        ("lakefile.toml", profile.lakefile()),
        ("lake-manifest.json", profile.manifest()),
        (
            "lean-toolchain",
            include_str!("../../../examples/core/lean-toolchain"),
        ),
        (
            "Proofs.lean",
            include_str!("../../../examples/core/Proofs.lean"),
        ),
    ] {
        fs::write(template.join(name), data)?;
    }
    for (file, tree) in [("Challenge", "Reference"), ("Solution", "Accepted")] {
        let code = format!("{}{challenge}", import_header(tree, imports));
        fs::write(template.join(format!("Proofs/{file}.lean")), code)?;
    }
    let config = json!({
        "challenge_module": "Proofs.Challenge",
        "solution_module": "Proofs.Solution",
        "theorem_names": theorems,
        "permitted_axioms": ["propext", "Quot.sound", "Classical.choice"],
    });
    fs::write(
        template.join("config.json"),
        serde_json::to_vec_pretty(&config)?,
    )?;
    Ok(())
}
