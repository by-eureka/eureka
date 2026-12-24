//! Conditional evidence lives outside the run. Only the normal comparator can promote a seed.
use super::{
    WorkerOptions, detector,
    job::{Assignment, Job},
};
use anyhow::{Context, Result, ensure};
use clap::Parser;
use harness::{
    campaign::{
        Evidence, Module, closure,
        plan::{Plan, digest},
    },
    coordination::{Board, Peer},
    runtime,
    storage::pin,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    fs,
    path::{Path, PathBuf},
};
use tokio_util::sync::CancellationToken;
use worktrees::{RelPath, read_beneath};

#[derive(Parser)]
/// Draft against the operator's named, still-open import contracts and audit the exact assumptions.
pub struct Speculate {
    #[arg(long)]
    repo: PathBuf,
    #[arg(long)]
    plan: PathBuf,
    #[arg(long)]
    task: String,
    /// Check an existing candidate. Omit to start a private drafting worker.
    #[arg(long)]
    candidate: Option<PathBuf>,
    /// New directory for the conditional receipt and candidate.
    #[arg(long)]
    output: PathBuf,
    #[command(flatten)]
    runtime: WorkerOptions,
}

impl Speculate {
    pub async fn run(mut self, stop: CancellationToken) -> Result<()> {
        let mut check = tokio::process::Command::new(detector::executable()?);
        check
            .arg("speculate")
            .arg("--repo")
            .arg(&self.repo)
            .arg("--plan")
            .arg(&self.plan)
            .arg("--task")
            .arg(&self.task)
            .arg("--packages")
            .arg(&self.runtime.packages)
            .arg("--output")
            .arg(&self.output);
        if let Some(file) = &self.candidate {
            check
                .arg("--image")
                .arg(&self.runtime.image)
                .arg("--candidate")
                .arg(file);
            ensure!(check.status().await?.success(), "conditional check failed");
            return Ok(());
        }
        let (plan, hash) = Plan::load(&self.plan, &self.repo)?;
        let temp = harness::storage::private_tempdir()?;
        let root = temp.path();
        fs::write(
            root.join("lean-toolchain"),
            include_str!("../../../examples/core/lean-toolchain"),
        )?;
        self.runtime.image = runtime::validate_image(&self.runtime.image, root).await?;
        check
            .arg("--image")
            .arg(&self.runtime.image)
            .arg("--expect-plan-sha256")
            .arg(&hash);
        let job = draft(&self.repo, &plan, &hash, &self.task, root, self.runtime)?;
        let evidence = job.draft(stop).await?;
        let bytes = evidence.read(root)?;
        let file = root.join("candidate.lean");
        fs::write(&file, bytes)?;
        check.arg("--candidate").arg(file);
        ensure!(check.status().await?.success(), "conditional check failed");
        Ok(())
    }
}

/// Set up one isolated worker with the import contracts left open.
/// The terminal result is a draft. A caller must run its own detector check.
pub(super) fn draft(
    repo: &Path,
    plan: &Plan,
    hash: &str,
    id: &str,
    root: &Path,
    runtime: WorkerOptions,
) -> Result<Job> {
    let selected = closure(plan, &[id.to_owned()])?;
    let task = selected[id];
    ensure!(
        task.contract.is_some() && !task.imports.is_empty(),
        "conditional work requires a contract with named proof imports"
    );
    let attempt = root.join("attempt");
    fs::create_dir(&attempt)?;
    let board = Board::open(
        root,
        hash,
        std::iter::once(Peer {
            id: task.id.clone(),
            capability: "formalize",
            assignment: task.goal.clone(),
            targets: task.targets(),
        }),
    )?;
    let agent = board.activate(&task.id, "conditional", &[])?;
    let mut modules = Vec::new();
    for (id, t) in &selected {
        if id == &task.id {
            continue;
        }
        let path = PathBuf::from(format!("contracts/{id}.lean"));
        let accepted = t.contract_source().context("missing import contract")?;
        pin(&root.join(&path), accepted.as_bytes())?;
        modules.push(Module {
            id: id.clone(),
            reference: accepted.clone(),
            theorems: t.targets(),
            evidence: Evidence {
                candidate: path,
                sha256: digest(accepted.as_bytes()),
                note: "open operator statement".into(),
            },
        });
    }
    Ok(Job {
        outline: None,
        assignment: Assignment::conditional(plan, task, modules),
        can_challenge: false,
        can_replan: false,
        seed: None,
        agent,
        helper_budget: 0,
        helper_model: None,
        repo: repo.to_owned(),
        root: root.into(),
        runtime,
        attempt,
    })
}

#[derive(Deserialize)]
pub(super) struct Receipt {
    task: String,
    status: String,
    plan_sha256: String,
    candidate_sha256: String,
    #[serde(default)]
    pub(super) replay_imports: Vec<String>,
    #[serde(default)]
    pub(super) unused_premises: BTreeSet<String>,
    pub(super) open_alias: Option<String>,
}

impl Receipt {
    pub(super) fn read(dir: &Path) -> Result<Self> {
        Ok(serde_json::from_slice(&read_beneath(
            dir,
            &RelPath::new("conditional.json")?,
            128 << 20,
        )?)?)
    }
}

pub(super) fn load_seeds(
    dirs: &[PathBuf],
    run: &Path,
    hash: &str,
    plan: &Plan,
    draft: Option<(&str, &str)>,
) -> Result<BTreeMap<String, PathBuf>> {
    let mut seeds = BTreeMap::new();
    let mut imports = BTreeMap::new();
    let save = |id: &str, bytes: &[u8], sha: String| -> Result<PathBuf> {
        let path = PathBuf::from(format!("seeds/{id}/{sha}.lean"));
        pin(&run.join(&path), bytes)?;
        Ok(path)
    };
    if let Some((id, text)) = draft {
        ensure!(
            plan.tasks.iter().any(|t| t.id == id),
            "unknown seed task {id}"
        );
        seeds.insert(
            id.to_owned(),
            save(id, text.as_bytes(), digest(text.as_bytes()))?,
        );
    }
    for dir in dirs {
        let receipt = Receipt::read(dir)?;
        let id = receipt.task;
        ensure!(
            receipt.status == "conditional" && receipt.plan_sha256 == hash,
            "conditional candidate belongs to a different plan or task"
        );
        let selected = closure(plan, std::slice::from_ref(&id))?;
        ensure!(
            selected[&id].contract.is_some(),
            "no proof contract for {id}"
        );
        ensure!(!seeds.contains_key(&id), "multiple candidates for {id}");
        let bytes = read_beneath(
            dir,
            &RelPath::new("candidate.lean")?,
            harness::proof_files::MAX_FILE,
        )?;
        let sha = digest(&bytes);
        ensure!(
            receipt.candidate_sha256 == sha,
            "conditional candidate digest mismatch"
        );
        let path = save(&id, &bytes, sha)?;
        seeds.insert(id, path);
        for name in receipt.replay_imports {
            let task = selected.get(&name).context("missing conditional import")?;
            imports.insert(name, *task);
        }
    }
    // Use the locked bytes unless an explicit draft takes precedence.
    // Each seed still goes through comparator when its imports are ready.
    for (id, task) in imports {
        if let Entry::Vacant(entry) = seeds.entry(id) {
            let source = task.contract_source().context("missing import contract")?;
            let bytes = source.as_bytes();
            let path = save(entry.key(), bytes, digest(bytes))?;
            entry.insert(path);
        }
    }
    Ok(seeds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use harness::campaign::{checkpoint, plan::Task};
    use serde_json::json;

    #[test]
    fn shared_replays_use_locked_files_and_yield_to_explicit_drafts() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let run = tmp.path();
        let mut plan = Plan {
            revision: "a".repeat(40),
            profile: Default::default(),
            coverage: vec![],
            tasks: vec![],
        };
        let mut dirs = vec![];
        for id in ["base", "left", "right"] {
            let mut task = Task::draft(id.into(), "q.tex".into(), "Prove".into()).with_targets(
                format!("theorem {id} : True := by trivial"),
                vec![id.into()],
            );
            if id != "base" {
                task.imports.push("base".into());
                let dir = run.join(id);
                fs::create_dir(&dir)?;
                let source = format!("theorem {id} : True := base");
                fs::write(dir.join("candidate.lean"), &source)?;
                checkpoint(
                    &dir.join("conditional.json"),
                    &json!({
                        "task":id,"plan_sha256":"hash","status":"conditional",
                        "candidate_sha256":digest(source.as_bytes()),"replay_imports":["base"]
                    }),
                )?;
                dirs.push(dir);
            }
            plan.tasks.push(task);
        }
        let seeds = load_seeds(&dirs, run, "hash", &plan, None)?;
        assert_eq!(seeds.len(), 3);
        assert_eq!(
            fs::read_to_string(run.join(&seeds["base"]))?,
            plan.tasks[0].contract_source().unwrap()
        );
        let draft = "theorem base : True := True.intro";
        let seeds = load_seeds(&dirs, run, "hash", &plan, Some(("base", draft)))?;
        assert_eq!(fs::read_to_string(run.join(&seeds["base"]))?, draft);
        assert!(load_seeds(&dirs, run, "hash", &plan, Some(("left", draft))).is_err());
        plan.tasks[1].imports.clear();
        assert!(load_seeds(&dirs, run, "hash", &plan, None).is_err());
        Ok(())
    }
}
