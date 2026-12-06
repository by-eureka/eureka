//! Separate a reader's account of the Lean statement from a source review.
use super::{Plan, Status, checkpoint, digest, review, snapshot};
use anyhow::{Context, Result, ensure};
use clap::{Parser, ValueEnum};
use harness::{
    runtime,
    sandbox::{Sandbox, SandboxSpec},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use worktrees::RelPath;

#[derive(clap::Args)]
pub struct Target {
    #[arg(long)]
    repo: PathBuf,
    #[arg(long)]
    plan: PathBuf,
    #[arg(long)]
    run: PathBuf,
    #[arg(long)]
    task: String,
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
        let tmp = tempfile::tempdir()?;
        let ev = r.evidence.as_ref().context("missing evidence")?;
        review::packet(
            tmp.path(),
            &self.run,
            &self.repo,
            &plan,
            task,
            &report,
            &ev.candidate,
        )?;
        let project = tmp.path().join(&task.id);
        let (module, names) = match &task.contract {
            Some(c) => {
                ensure!(r.status == Status::Verified, "unverified contract");
                ("Proofs.Challenge", c.theorems.clone())
            }
            None => ("Proofs.Solution", vec!["Swarm.proposal".to_owned()]),
        };
        fs::write(
            project.join("Inspect.lean"),
            format!(
                "import Lean\nimport {module}\n{}",
                include_str!("Statement.lean")
            ),
        )?;
        fs::write(project.join("targets.json"), serde_json::to_vec(&names)?)?;
        let packages = self.packages.canonicalize()?;
        runtime::validate_packages(&project, &packages)?;
        if accept && task.contract.is_none() {
            let checks =
                review::check_projects(std::slice::from_ref(&project), 1, Some(&packages))?;
            ensure!(
                checks[&task.id].accepted,
                "draft failed independent kernel replay"
            );
        }
        let image = report
            .image_id
            .as_ref()
            .context("missing pinned runtime image")?;
        let spec = SandboxSpec {
            image: image.clone(),
            tapis: None,
            network: "none".into(),
            packages,
            run_id: format!(
                "swarm-review-{}",
                tmp.path().file_name().unwrap().to_string_lossy()
            ),
            memory_mib: 4096,
            cpus: 1.,
            pids: 256,
            env: runtime::env(),
        };
        let sandbox = Sandbox::create(&spec, "readback", &project).await?;
        let output = inspect(&sandbox, &project, module, &names).await;
        sandbox.close().await?;
        let mut statement = output?;
        statement["lean_toolchain"] =
            json!(include_str!("../../../examples/core/lean-toolchain").trim());
        statement["library_manifest_sha256"] = json!(digest(plan.profile.manifest().as_bytes()));
        let passages = |sources: &[super::plan::Source]| -> Result<Vec<String>> {
            sources
                .iter()
                .map(|s| {
                    let (text, _) = s.excerpt(&self.repo, &plan.revision)?;
                    Ok(text
                        .split_once('\n')
                        .context("missing excerpt")?
                        .1
                        .to_owned())
                })
                .collect()
        };
        let context = json!({
            "revision":plan.revision, "task":task.id, "statement":task.statement,"goal":task.goal,
            "profile":plan.profile, "assumptions":task.assumptions, "exclusions":task.exclusions,
            "sources":task.sources, "passages":passages(&task.sources)?, "observations":task.observations,
            "measurements":passages(&task.observations)?, "statement_context":super::statement_context(task,&plan)
        });
        Ok((statement, context))
    }
}

async fn inspect(
    sandbox: &Sandbox,
    project: &Path,
    module: &str,
    names: &[String],
) -> Result<Value> {
    let target = format!("+{module}");
    for cmd in [
        vec!["lake", "build", &target],
        vec!["lake", "env", "lean", "Inspect.lean"],
    ] {
        let log = sandbox
            .timed_command(&cmd, Duration::from_secs(180))
            .await?;
        ensure!(
            log.ends_with("--- exit status: 0 ---"),
            "statement extraction failed: {log}"
        );
    }
    let bytes = sandbox
        .read_file(
            project,
            &RelPath::new("statement.json")?,
            harness::proof_files::MAX_FILE,
        )
        .await?;
    let statement: Value = serde_json::from_slice(&bytes)?;
    ensure!(
        statement["targets"] == json!(names)
            && statement["declarations"]
                .as_array()
                .is_some_and(|v| !v.is_empty()),
        "incomplete extraction"
    );
    Ok(statement)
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
                source_sha256: source_sha256.clone(),
                source_revision: revision.as_str().context("invalid revision")?.to_owned(),
                card: serde_json::from_slice(&fs::read(self.card.unwrap())?)?,
                reviewer: self.reviewer.unwrap(),
                verdict: self.verdict.unwrap(),
                rationale: fs::read_to_string(self.rationale.unwrap())?,
            }
        };
        ensure!(
            decision.source_revision.len() == 40
                && decision
                    .source_revision
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit()),
            "invalid reviewed revision"
        );
        ensure!(
            decision.task == self.target.task && decision.source_sha256 == source_sha256,
            "stale source assessment"
        );
        ensure!(
            decision.card.statement_sha256 == fingerprint(&blind)?,
            "stale statement read-back"
        );
        for s in [
            &decision.card.reader,
            &decision.card.readback,
            &decision.reviewer,
            &decision.rationale,
        ] {
            field(s)?
        }
        ensure!(
            decision.card.reader.trim() != decision.reviewer.trim(),
            "use a distinct reader and source reviewer"
        );
        if self.accept {
            ensure!(
                matches!(decision.verdict, Verdict::Faithful),
                "acceptance requires a faithful source assessment"
            );
        }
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
