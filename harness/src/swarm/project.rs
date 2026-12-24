//! Construct the same private Lean workspace for every swarm operation.
use crate::{Cli, WorkerOptions};
use anyhow::Result;
use harness::{
    campaign::{
        Module, import_header, module_file,
        plan::{Library, Profile, Task},
    },
    proof_files::Manifest,
    workflow::Workflow,
};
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
            for_release: true,
        })
    }
}

pub(super) fn write(
    template: &Path,
    root: &Path,
    profile: &Profile,
    task: &Task,
    modules: &[Module],
) -> Result<()> {
    fs::create_dir_all(template.join("Proofs"))?;
    for (name, data) in [
        ("lakefile.toml", profile.lakefile()),
        ("lake-manifest.json", profile.manifest()),
        (
            "lean-toolchain",
            include_str!("../../../examples/core/lean-toolchain"),
        ),
    ] {
        fs::write(template.join(name), data)?;
    }
    let code = task.contract_source().unwrap_or_else(|| {
        let draft = match profile.library {
            Library::Core => "-- Draft the assigned declarations here.\n",
            Library::Mathlib | Library::TauCeti => {
                "import Mathlib\n\n-- Draft the assigned declarations here.\n"
            }
        };
        import_header(&task.imports) + draft
    });
    for file in ["Challenge", "Solution"] {
        fs::write(template.join(format!("Proofs/{file}.lean")), &code)?;
    }
    let mut theorems = task.targets();
    let solution = if modules.is_empty() {
        fs::write(
            template.join("Proofs.lean"),
            include_str!("../../../examples/core/Proofs.lean"),
        )?;
        "Proofs.Solution"
    } else {
        // An imported proof may occur inside a locked definition (e.g. an
        // equivalence's inverse laws). Comparator checks target statements
        // and replays their proofs. For non-targets it compares bodies too.
        let manifest = write_imports(template, root, modules)?;
        theorems.extend_from_slice(manifest.imported_theorems());
        // Export every declared import even if the worker dropped an
        // unused import. Lean 4.35's exporter panics on an absent target.
        let header = import_header(&task.imports);
        fs::write(
            template.join("Proofs.lean"),
            format!("{header}import Proofs.Solution\n"),
        )?;
        "Proofs"
    };
    let config = json!({
        "challenge_module": "Proofs.Challenge",
        "solution_module": solution,
        "theorem_names": theorems,
        "permitted_axioms": ["propext", "Quot.sound", "Classical.choice"],
    });
    fs::write(
        template.join("config.json"),
        serde_json::to_vec_pretty(&config)?,
    )?;
    Ok(())
}

fn write_imports(template: &Path, root: &Path, modules: &[Module]) -> Result<Manifest> {
    fs::create_dir(template.join("Proofs/Accepted"))?;
    let mut contracts = Vec::new();
    let mut imported_theorems = Vec::new();
    for module in modules {
        let name = module_file(&module.id);
        fs::write(template.join(format!("{name}.contract")), &module.reference)?;
        fs::write(template.join(&name), module.evidence.read(root)?)?;
        contracts.push(name);
        imported_theorems.extend_from_slice(&module.theorems);
    }
    let manifest = Manifest::WithImports {
        files: vec!["Proofs/Solution.lean".into()],
        contracts,
        imported_theorems,
    };
    manifest.write(template)?;
    Ok(manifest)
}
