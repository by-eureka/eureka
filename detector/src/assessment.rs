//! Separate a reader's account of the Lean statement from a source review.
use anyhow::{Context, Result, ensure};
use clap::{Parser, ValueEnum};
use harness::campaign::{
    checkpoint,
    plan::{Plan, Source, Task, digest},
    snapshot, statement_context,
};
use serde::{Deserialize, Serialize};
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
    #[arg(long)]
    run: PathBuf,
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
    #[arg(long, requires = "check")]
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
#[derive(Clone, ValueEnum, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Verdict {
    Faithful,
    Gap,
    Inconclusive,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Card {
    statement_sha256: String,
    reader: String,
    readback: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    task: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    declaration: Option<String>,
    source_sha256: String,
    source_revision: String,
    card: Card,
    reviewer: String,
    verdict: Verdict,
    rationale: String,
}
fn fingerprint(v: &Value) -> Result<String> {
    Ok(digest(&serde_json::to_vec(v)?))
}
fn field(s: &str) -> Result<()> {
    ensure!(
        !s.trim().is_empty() && s.len() <= 32768,
        "empty or oversized review field"
    );
    Ok(())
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
    async fn extract(&self, accept: bool) -> Result<(Value, Value)> {
        let (plan, hash) = Plan::load(&self.plan.canonicalize()?, &self.repo)?;
        let lock = fs::File::open(self.run.join("swarm.lock"))?;
        lock.try_lock_shared().context("coordinator active")?;
        let report = snapshot(&self.run.join("report.json"), &plan, hash)?;
        let task = plan
            .tasks
            .iter()
            .find(|t| t.id == self.task)
            .context("unknown obligation")?;
        let r = &report.tasks[&task.id];
        ensure!(r.status.complete(), "unfinished obligation");
        let mut names = task.targets();
        ensure!(
            !accept || names.len() == 1 || self.declaration.is_some(),
            "acceptance requires one named claim; select --declaration"
        );
        if let Some(name) = &self.declaration {
            ensure!(names.contains(name), "undeclared review target {name}");
            names = vec![name.clone()];
        }
        let blind = super::audit::readback(
            &plan,
            task,
            &report,
            &self.run,
            &self.packages,
            names,
            accept,
        )
        .await?;
        Ok((
            blind,
            source_context(&self.repo, &plan, task, self.declaration.as_deref())?,
        ))
    }
}
fn source_context(repo: &Path, plan: &Plan, task: &Task, name: Option<&str>) -> Result<Value> {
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
        let (blind, context) = self.target.extract(false).await?;
        let parent = self
            .output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let temp = tempfile::tempdir_in(parent)?;
        checkpoint(&temp.path().join("blind.json"), &blind)?;
        checkpoint(&temp.path().join("source.json"), &context)?;
        fs::create_dir(&self.output)?;
        fs::rename(temp.path(), &self.output)?;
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
        field(&readback)?;
        field(&self.reader)?;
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
        let (blind, context) = self.target.extract(self.accept).await?;
        let mut material = context.clone();
        // Preserve the reviewed revision as provenance. An unrelated upstream
        // commit can retain a decision when all cited material still matches.
        let revision = material
            .as_object_mut()
            .unwrap()
            .remove("revision")
            .context("missing revision")?;
        let source_sha256 = fingerprint(&material)?;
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
                source_revision: revision.as_str().context("invalid revision")?.to_owned(),
                card: serde_json::from_slice(&fs::read(self.card.unwrap())?)?,
                reviewer: self.reviewer.unwrap(),
                verdict: self.verdict.unwrap(),
                rationale: fs::read_to_string(self.rationale.unwrap())?,
            }
        };
        decision.validate(
            &self.target.task,
            self.target.declaration.as_deref(),
            &blind,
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

impl Decision {
    fn validate(
        &self,
        task: &str,
        declaration: Option<&str>,
        blind: &Value,
        source_sha256: &str,
        accept: bool,
    ) -> Result<()> {
        ensure!(
            self.source_revision.len() == 40
                && self.source_revision.bytes().all(|c| c.is_ascii_hexdigit()),
            "invalid reviewed revision"
        );
        ensure!(
            self.declaration
                .as_ref()
                .is_none_or(|n| declaration == Some(n.as_str()))
                && self.task == task
                && self.source_sha256 == source_sha256,
            "stale source assessment"
        );
        ensure!(
            self.card.statement_sha256 == fingerprint(blind)?,
            "stale statement read-back"
        );
        for s in [
            &self.card.reader,
            &self.card.readback,
            &self.reviewer,
            &self.rationale,
        ] {
            field(s)?
        }
        ensure!(
            self.card.reader.trim() != self.reviewer.trim(),
            "use a distinct reader and source reviewer"
        );
        if accept {
            ensure!(
                matches!(self.verdict, Verdict::Faithful),
                "acceptance requires a faithful source assessment"
            );
        }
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
            let mut context = source_context(repo, plan, t, Some(&name))?;
            context.as_object_mut().unwrap().remove("revision");
            result.insert(name, fingerprint(&context)?);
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
            Ok(()) => match decision.verdict {
                Verdict::Faithful => "faithful",
                Verdict::Gap => "gap",
                Verdict::Inconclusive => "inconclusive",
            },
        }
        .to_owned();
    }
    Ok(statuses)
}
