//! Conditional evidence lives outside the run. Only the normal comparator can promote a seed.
use super::{
    Evidence, Job, Module, Plan, WorkerOptions, detector, digest, import_header, statement_context,
};
use anyhow::{Context, Result, ensure};
use clap::Parser;
use harness::{
    campaign::closure,
    coordination::{Board, Peer},
    runtime,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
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
        let selected = closure(&plan, std::slice::from_ref(&self.task))?;
        let task = selected[&self.task];
        ensure!(
            task.contract.is_some() && !task.imports.is_empty(),
            "conditional work requires a contract with named proof imports"
        );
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
        let attempt = root.join("attempt");
        fs::create_dir(&attempt)?;
        let board = Board::open(
            root,
            &hash,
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
            if *id == self.task {
                continue;
            }
            let path = PathBuf::from(format!("contracts/{id}.lean"));
            let text = &t.contract.as_ref().context("missing import contract")?.text;
            let accepted = format!("{}{text}", import_header(&t.imports));
            publish(&root.join(&path), accepted.as_bytes())?;
            modules.push(Module {
                id: id.clone(),
                reference: accepted.clone(),
                evidence: Evidence {
                    candidate: path,
                    sha256: digest(accepted.as_bytes()),
                    note: "open operator statement".into(),
                },
            });
        }
        let job = Job {
            conditional: true,
            seed_as_text: false,
            seed: None,
            agent,
            helper_budget: 0,
            helper_model: None,
            modules,
            profile: plan.profile.clone(),
            statements: statement_context(task, &plan),
            catalog: String::new(),
            repo: self.repo,
            root: root.into(),
            revision: plan.revision.clone(),
            runtime: self.runtime,
            task: task.clone(),
            attempt,
            inputs: Vec::new(),
        };
        let (_, evidence) = job.execute(stop).await?;
        let bytes = evidence.read(root)?;
        let file = root.join("candidate.lean");
        fs::write(&file, bytes)?;
        check.arg("--candidate").arg(file);
        ensure!(check.status().await?.success(), "conditional check failed");
        Ok(())
    }
}

fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().context("missing parent directory")?)?;
    Ok(fs::write(path, bytes)?)
}

pub(super) fn load_seeds(
    dirs: &[PathBuf],
    run: &Path,
    hash: &str,
    plan: &Plan,
    draft: Option<(&str, &str)>,
) -> Result<BTreeMap<String, PathBuf>> {
    let mut seeds = BTreeMap::new();
    let mut save = |id: &str, bytes: &[u8], sha: String| -> Result<()> {
        ensure!(
            plan.tasks
                .iter()
                .any(|t| t.id == id && t.contract.is_some()),
            "no proof contract for {id}"
        );
        let path = PathBuf::from(format!("conditional/{id}/{sha}.lean"));
        ensure!(
            seeds.insert(id.to_string(), path.clone()).is_none(),
            "multiple candidates for {id}"
        );
        publish(&run.join(&path), bytes)
    };
    if let Some((id, text)) = draft {
        save(id, text.as_bytes(), digest(text.as_bytes()))?;
    }
    for dir in dirs {
        let v: Value = serde_json::from_slice(&read_beneath(
            dir,
            &RelPath::new("conditional.json")?,
            128 << 20,
        )?)?;
        let id = v["task"].as_str().context("missing conditional task")?;
        ensure!(
            v["status"] == "conditional" && v["plan_sha256"] == hash,
            "conditional candidate belongs to a different plan or task"
        );
        let bytes = read_beneath(
            dir,
            &RelPath::new("candidate.lean")?,
            harness::proof_files::MAX_FILE,
        )?;
        let sha = digest(&bytes);
        ensure!(
            v["candidate_sha256"] == sha,
            "conditional candidate digest mismatch"
        );
        save(id, &bytes, sha)?;
    }
    Ok(seeds)
}
