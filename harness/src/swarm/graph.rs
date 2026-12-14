//! Inspect the obligation graph, search declarations and start a revision.
use super::revision::{Prior, revise};
use anyhow::{Context, Result, ensure};
use clap::Parser;
use harness::campaign::{plan::Plan, snapshot};
use serde_json::json;
use std::path::PathBuf;

#[derive(Parser)]
/// Inspect obligations and their typed edges, or the recorded graph of actions.
pub struct Graph {
    #[arg(long)]
    repo: PathBuf,
    #[arg(long)]
    plan: PathBuf,
    #[arg(long)]
    run: Option<PathBuf>,
    #[arg(long, requires = "run", conflicts_with = "query")]
    actions: bool,
    /// Search the obligation and declaration catalog.
    #[arg(long)]
    query: Option<String>,
}
impl Graph {
    pub fn write(self) -> Result<()> {
        let (plan, hash) = Plan::load(&self.plan.canonicalize()?, &self.repo)?;
        let report = if let Some(run) = &self.run {
            ensure!(run.join("report.json").is_file(), "missing report");
            Some(snapshot(&run.join("report.json"), &plan, hash.clone())?)
        } else {
            None
        };
        let output = if self.actions {
            harness::coordination::Board::graph(self.run.as_ref().unwrap())?
        } else {
            let query = self.query.unwrap_or_default().to_lowercase();
            let mut nodes = Vec::new();
            let mut edges = Vec::new();
            for t in &plan.tasks {
                let targets = t.targets();
                let text = format!("{} {} {} {}", t.id, t.goal, t.statement, targets.join(" "))
                    .to_lowercase();
                if !query.split_whitespace().all(|q| text.contains(q)) {
                    continue;
                }
                let record = report.as_ref().map(|r| &r.tasks[&t.id]);
                let blockers = t
                    .depends_on
                    .iter()
                    .filter(|d| {
                        report
                            .as_ref()
                            .is_none_or(|r| !r.tasks[*d].status.complete())
                    })
                    .collect::<Vec<_>>();
                nodes.push(json!({"id":t.id,"statement":t.statement,"goal":t.goal,"targets":targets,"sources":t.sources,
                    "assumptions":t.assumptions,"exclusions":t.exclusions,"observations":t.observations,
                    "status":record.map(|r|r.status),"artifact_sha256":record.and_then(|r|r.evidence.as_ref().map(|e|&e.sha256)),"waiting_on":blockers}));
                for (kind, ids) in [
                    ("statement", &t.statements),
                    ("related", &t.related),
                    ("result", &t.depends_on),
                    ("import", &t.imports),
                ] {
                    for id in ids {
                        edges.push(json!({"from":id,"to":t.id,"kind":kind}));
                    }
                }
            }
            json!({"schema":1,"revision":plan.revision,"plan_sha256":hash,"coverage":plan.coverage,"profile":plan.profile,"nodes":nodes,"edges":edges})
        };
        serde_json::to_writer_pretty(std::io::stdout().lock(), &output)?;
        println!();
        Ok(())
    }
}

#[derive(Parser)]
/// Start a new plan revision, carrying evidence only where its inputs still match.
pub struct Revise {
    #[arg(long)]
    repo: PathBuf,
    /// Prior plan. Repeat with corresponding --from-run values in priority order.
    #[arg(long, required = true)]
    from_plan: Vec<PathBuf>,
    #[arg(long, required = true)]
    from_run: Vec<PathBuf>,
    /// Rebuild this task and all of its dependents even if their inputs match.
    #[arg(long, value_name = "TASK")]
    redo: Vec<String>,
    #[arg(long)]
    plan: PathBuf,
    #[arg(long, required_unless_present = "dry_run")]
    run: Option<PathBuf>,
    #[arg(long)]
    dry_run: bool,
}

impl Revise {
    pub fn write(self) -> Result<()> {
        ensure!(
            self.from_plan.len() == self.from_run.len(),
            "pair each --from-plan with a --from-run"
        );
        let priors = self
            .from_plan
            .iter()
            .zip(&self.from_run)
            .map(|(plan, run)| Prior::open(&self.repo, plan, run))
            .collect::<Result<Vec<_>>>()?;
        let destination = if self.dry_run {
            None
        } else {
            Some(self.run.as_deref().context("missing destination")?)
        };
        let impact = revise(&self.repo, &priors, &self.plan, &self.redo, destination)?;
        println!("{}", serde_json::to_string_pretty(&impact)?);
        Ok(())
    }
}
