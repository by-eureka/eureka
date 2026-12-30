//! Separate a reader's account of the Lean statement from a source review.
use super::audit::{Rejection, Statement};
use anyhow::{Context, Result, ensure};
use clap::Parser;
use harness::campaign::{
    checkpoint,
    plan::{Plan, Source, Task},
    review::{Card, Decision, Verdict, fingerprint, source_fingerprint, validate_text},
    snapshot, statement_context,
};
use harness::storage::StagedDir;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(clap::Args, Clone)]
pub struct Target {
    #[arg(long)]
    repo: PathBuf,
    #[arg(long)]
    plan: PathBuf,
    /// Read a finished obligation, with its original image and evidence.
    #[arg(long, required_unless_present = "image", conflicts_with = "image")]
    run: Option<PathBuf>,
    /// Inspect a proposed contract before proof search. Cannot certify a proof.
    #[arg(long)]
    image: Option<String>,
    #[arg(long)]
    task: String,
    /// Review just this advertised theorem.
    #[arg(long)]
    declaration: Option<String>,
    #[arg(long)]
    packages: PathBuf,
}
#[derive(Parser)]
/// Extract a blind Lean statement packet and a separate source packet.
pub struct Prepare {
    #[command(flatten)]
    target: Target,
    #[arg(long)]
    output: PathBuf,
}
#[derive(Parser)]
/// Bind a mathematical read-back to the exact blind packet a reader received.
pub struct Readback {
    #[arg(long)]
    blind: PathBuf,
    #[arg(long)]
    reader: String,
    #[arg(long)]
    text: PathBuf,
    #[arg(long)]
    output: PathBuf,
}
#[derive(Parser)]
/// Compare a read-back to source evidence, or recheck an existing judgment.
pub struct Assess {
    #[command(flatten)]
    target: Target,
    #[arg(long, conflicts_with = "check", required_unless_present = "check")]
    card: Option<PathBuf>,
    /// Exact source packet supplied to the reviewer.
    #[arg(long, requires = "card", required_unless_present = "check")]
    source: Option<PathBuf>,
    /// Require a faithful current decision and independent proof evidence.
    #[arg(long, requires_all = ["check", "run"])]
    accept: bool,
    #[arg(long, requires = "card", required_unless_present = "check")]
    reviewer: Option<String>,
    #[arg(long, requires = "card", required_unless_present = "check", value_enum)]
    verdict: Option<Verdict>,
    #[arg(long, requires = "card", required_unless_present = "check")]
    rationale: Option<PathBuf>,
    /// Re-extract the current packets and check this decision.
    #[arg(long)]
    check: Option<PathBuf>,
    #[arg(long, requires = "card", required_unless_present = "check")]
    output: Option<PathBuf>,
}
fn create(path: &Path, data: &impl Serialize) -> Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut tmp, data)?;
    tmp.write_all(b"\n")?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path)?;
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}
impl Target {
    async fn extract(&self, accept: bool) -> Result<(Statement, Value)> {
        let (plan, hash) = Plan::load(&self.plan.canonicalize()?, &self.repo)?;
        let task = plan
            .tasks
            .iter()
            .find(|t| t.id == self.task)
            .context("unknown obligation")?;
        let mut names = task.targets();
        ensure!(
            !accept || names.len() == 1 || self.declaration.is_some(),
            "acceptance requires one named claim; select --declaration"
        );
        if let Some(name) = &self.declaration {
            ensure!(names.contains(name), "undeclared review target {name}");
            names = vec![name.clone()];
        }
        let statement = if let Some(run) = &self.run {
            let lock = fs::File::open(run.join("swarm.lock"))?;
            lock.try_lock_shared().context("coordinator active")?;
            let report = snapshot(&run.join("report.json"), &plan, hash)?;
            ensure!(
                report.tasks[&task.id].status.complete(),
                "unfinished obligation"
            );
            super::audit::readback(&plan, task, &report, run, &self.packages, names, accept).await?
        } else {
            ensure!(!accept, "proof acceptance requires a completed run");
            let image = self.image.as_deref().context("missing image")?;
            super::audit::proposal(&plan, task, &self.packages, image, names).await?
        };
        Ok((
            statement,
            source_context(&self.repo, &plan, task, self.declaration.as_deref())?,
        ))
    }
}

pub(crate) fn source_context(
    repo: &Path,
    plan: &Plan,
    task: &Task,
    name: Option<&str>,
) -> Result<Value> {
    let names = task.targets();
    let name = name.or_else(|| (names.len() == 1).then(|| names[0].as_str()));
    let claim = name.and_then(|n| task.claims.iter().find(|c| c.name == n));
    let passages = |sources: &[Source]| -> Result<Vec<String>> {
        sources
            .iter()
            .map(|s| {
                let (text, _) = s.excerpt(repo, &plan.revision)?;
                Ok(text
                    .split_once('\n')
                    .context("missing excerpt")?
                    .1
                    .to_owned())
            })
            .collect()
    };
    let sources = claim
        .filter(|c| !c.sources.is_empty())
        .map_or(&task.sources, |c| &c.sources);
    let mut context = json!({
        "revision":plan.revision, "task":task.id, "statement":task.statement,"goal":task.goal,
        "profile":plan.profile, "assumptions":task.assumptions, "exclusions":task.exclusions,
        "sources":sources, "passages":passages(sources)?, "observations":task.observations,
        "measurements":passages(&task.observations)?, "statement_context":statement_context(task,plan)
    });
    if let Some(claim) = claim {
        context["claim"] = json!(claim);
    }
    Ok(context)
}

impl Prepare {
    pub async fn run(self) -> Result<()> {
        let extracted = self.target.extract(false).await;
        // Lean ran and refused the draft. Its author can repair that, unlike a failed setup.
        if let Err(error) = &extracted
            && let Some(rejection) = error.downcast_ref::<Rejection>()
        {
            let temp = StagedDir::new(&self.output)?;
            checkpoint(&temp.path().join("rejection.json"), &rejection.to_string())?;
            temp.publish()?;
        }
        let (Statement { blind, mut compact }, context) = extracted?;
        // Keep the existing statement packets byte-stable on resume.
        let predicates = compact
            .as_object_mut()
            .and_then(|c| c.remove("predicates"))
            .context("missing library predicate inventory")?;
        let temp = StagedDir::new(&self.output)?;
        checkpoint(&temp.path().join("blind.json"), &blind)?;
        checkpoint(&temp.path().join("compact.json"), &compact)?;
        checkpoint(&temp.path().join("predicates.json"), &predicates)?;
        checkpoint(&temp.path().join("source.json"), &context)?;
        temp.publish()?;
        println!("blind statement {}", fingerprint(&blind)?);
        Ok(())
    }
}
impl Readback {
    pub fn write(self) -> Result<()> {
        let blind: Value = serde_json::from_slice(&fs::read(self.blind)?)?;
        ensure!(
            blind["declarations"].is_array() && blind["targets"].is_array(),
            "invalid blind packet"
        );
        let readback = fs::read_to_string(self.text)?;
        validate_text(&readback)?;
        validate_text(&self.reader)?;
        create(
            &self.output,
            &Card {
                statement_sha256: fingerprint(&blind)?,
                reader: self.reader,
                readback,
            },
        )
    }
}
impl Assess {
    pub async fn run(self) -> Result<()> {
        let (statement, context) = self.target.extract(self.accept).await?;
        let source_sha256 = source_fingerprint(&context)?;
        let decision: Decision = if let Some(check) = &self.check {
            serde_json::from_slice(&fs::read(check)?)?
        } else {
            let supplied: Value = serde_json::from_slice(&fs::read(
                self.source.context("missing reviewed source packet")?,
            )?)?;
            ensure!(
                supplied == context,
                "source packet differs from the current assignment"
            );
            Decision {
                task: self.target.task.clone(),
                declaration: self.target.declaration.clone(),
                source_sha256: source_sha256.clone(),
                source_revision: context["revision"]
                    .as_str()
                    .context("invalid revision")?
                    .to_owned(),
                card: serde_json::from_slice(&fs::read(self.card.unwrap())?)?,
                source_reading: None,
                reviewer: self.reviewer.unwrap(),
                verdict: self.verdict.unwrap(),
                rationale: fs::read_to_string(self.rationale.unwrap())?,
            }
        };
        decision.validate(
            &self.target.task,
            self.target.declaration.as_deref(),
            &statement.blind,
            &source_sha256,
            self.accept,
        )?;
        if let Some(out) = self.output {
            create(&out, &decision)?;
        }
        println!(
            "{}",
            serde_json::to_string(
                &json!({"current":true,"task":decision.task,"verdict":decision.verdict,"acceptance_checked":self.accept})
            )?
        );
        Ok(())
    }
}

pub(super) fn source_hashes(
    repo: &Path,
    plan: &Plan,
    selected: &BTreeMap<String, &Task>,
) -> Result<BTreeMap<String, String>> {
    let mut result = BTreeMap::new();
    for t in selected.values() {
        for name in t.targets() {
            let context = source_context(repo, plan, t, Some(&name))?;
            result.insert(name, source_fingerprint(&context)?);
        }
    }
    Ok(result)
}

/// A judgment on a group of names cannot approve a member in isolation.
pub(super) fn summarize(
    source_hashes: &BTreeMap<String, String>,
    blind: &BTreeMap<&str, Value>,
    selected: &BTreeMap<String, &Task>,
    decisions: &[PathBuf],
) -> Result<BTreeMap<String, BTreeMap<String, String>>> {
    let mut statuses: BTreeMap<String, BTreeMap<String, String>> = selected
        .iter()
        .map(|(id, t)| {
            (
                id.clone(),
                t.targets()
                    .into_iter()
                    .map(|name| (name, "pending".to_owned()))
                    .collect(),
            )
        })
        .collect();
    for path in decisions {
        let decision: Decision = serde_json::from_slice(&fs::read(path)?)?;
        let task = selected
            .get(&decision.task)
            .context("decision outside selected package")?;
        let names = task.targets();
        let name = decision
            .declaration
            .as_ref()
            .or_else(|| (names.len() == 1).then(|| &names[0]))
            .context("group decision cannot cover multiple advertised claims")?;
        let status = statuses
            .get_mut(&decision.task)
            .unwrap()
            .get_mut(name)
            .context("decision for unknown declaration")?;
        ensure!(status == "pending", "duplicate decision for {name}");
        *status = match decision.validate(
            &task.id,
            decision.declaration.as_deref(),
            &blind[name.as_str()],
            &source_hashes[name],
            false,
        ) {
            Err(_) => "stale",
            Ok(()) => decision.verdict.label(),
        }
        .to_owned();
    }
    Ok(statuses)
}
