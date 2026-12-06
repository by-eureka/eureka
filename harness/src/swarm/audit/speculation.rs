//! Conditional evidence lives outside the run. Only the normal comparator can promote a seed.
use super::*;
use crate::swarm::{Evidence, Job, Module, WorkerOptions};
use harness::coordination::{Board, Peer};
use tokio_util::sync::CancellationToken;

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
    pub async fn run(self, stop: CancellationToken) -> Result<()> {
        let (plan, hash) = Plan::load(&self.plan, &self.repo)?;
        let selected = closure(&plan, std::slice::from_ref(&self.task))?;
        let task = selected[&self.task];
        ensure!(
            task.contract.is_some() && !task.imports.is_empty(),
            "conditional work requires a contract with named proof imports"
        );
        let mut package = Package::contracts(&selected);
        let open: BTreeSet<_> = selected
            .keys()
            .filter(|id| **id != self.task)
            .cloned()
            .collect();
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        publish(&root.join("lean-toolchain"), TOOLCHAIN.as_bytes())?;
        let image = runtime::validate_image(&self.runtime.image, root).await?;
        let spec = spec(self.runtime.packages.canonicalize()?, &image, root);
        let candidate = if let Some(file) = self.candidate {
            let parent = file
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            read_beneath(
                parent,
                &RelPath::new(
                    file.file_name()
                        .and_then(|n| n.to_str())
                        .context("invalid candidate path")?,
                )?,
                harness::proof_files::MAX_FILE,
            )?
        } else {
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
            for id in &open {
                let path = PathBuf::from(format!("contracts/{id}.lean"));
                let bytes = &package.sources[id];
                publish(&root.join(&path), bytes)?;
                let t = selected[id];
                let reference = format!(
                    "{}{}",
                    crate::swarm::import_header("Reference", &t.imports),
                    t.contract.as_ref().unwrap().text
                );
                modules.push(Module {
                    id: id.clone(),
                    reference,
                    evidence: Evidence {
                        candidate: path,
                        sha256: digest(bytes),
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
                statements: crate::swarm::statement_context(task, &plan),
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
            candidate_bytes(root, &evidence.candidate)?
        };
        let parent = self
            .output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        ensure!(!self.output.try_exists()?, "output already exists");
        let result = tempfile::tempdir_in(parent)?;
        let baseline_dir = tempfile::tempdir()?;
        let baseline_table = package.open_rows(&plan, &selected.keys().cloned().collect());
        let (baseline, _) = package
            .check(
                &plan,
                &spec,
                baseline_dir.path(),
                Policy::Open(&baseline_table),
                &[],
            )
            .await?;
        package.sources.insert(self.task.clone(), candidate.clone());
        let table = package.open_rows(&plan, &open);
        let (observed, mut evidence) = package
            .check(&plan, &spec, result.path(), Policy::Open(&table), &[])
            .await?;
        observed.assert_statements(&baseline, &task.targets())?;
        publish(&result.path().join("candidate.lean"), &candidate)?;
        evidence["status"] = json!("conditional");
        evidence["task"] = json!(self.task);
        evidence["plan_sha256"] = json!(hash);
        evidence["candidate_sha256"] = json!(digest(&candidate));
        evidence["assumed_tasks"] = json!(open);
        checkpoint(&result.path().join("conditional.json"), &evidence)?;
        fs::create_dir(&self.output)?;
        fs::rename(result.path(), &self.output)?;
        println!(
            "conditional draft {} at {}",
            self.task,
            self.output.display()
        );
        Ok(())
    }
}

pub(in crate::swarm) fn load_seeds(
    dirs: &[PathBuf],
    run: &Path,
    hash: &str,
    plan: &Plan,
) -> Result<BTreeMap<String, PathBuf>> {
    let mut seeds = BTreeMap::new();
    for dir in dirs {
        let v: Value = serde_json::from_slice(&read_beneath(
            dir,
            &RelPath::new("conditional.json")?,
            MAX_OBJECT,
        )?)?;
        let id = v["task"].as_str().context("missing conditional task")?;
        ensure!(
            v["status"] == "conditional"
                && v["plan_sha256"] == hash
                && plan
                    .tasks
                    .iter()
                    .any(|t| t.id == id && t.contract.is_some()),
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
        let path = PathBuf::from(format!("conditional/{id}/{sha}.lean"));
        ensure!(
            seeds.insert(id.to_string(), path.clone()).is_none(),
            "multiple conditional candidates for {id}"
        );
        publish(&run.join(&path), &bytes)?;
    }
    Ok(seeds)
}
