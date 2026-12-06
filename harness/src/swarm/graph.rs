//! Obligation graph, searchable declaration inventory and revision-aware reuse.
use super::{
    Plan, Record, Report, Task, candidate_bytes, checkpoint, digest, snapshot, statement_context,
};
use anyhow::{Context, Result, ensure};
use clap::Parser;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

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
                let targets = t
                    .contract
                    .as_ref()
                    .map(|c| c.theorems.as_slice())
                    .unwrap_or(&[]);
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
    #[arg(long)]
    from_plan: PathBuf,
    #[arg(long)]
    from_run: PathBuf,
    #[arg(long)]
    plan: PathBuf,
    #[arg(long, required_unless_present = "dry_run")]
    run: Option<PathBuf>,
    #[arg(long)]
    dry_run: bool,
}
fn local_key(p: &Plan, t: &Task, repo: &Path) -> Result<Value> {
    if let Some(c) = &t.contract {
        return Ok(
            json!({"contract":c.text,"targets":c.theorems,"imports":t.imports,"library":p.profile.manifest()}),
        );
    }
    let mut sources = Vec::new();
    for s in t.sources.iter().chain(&t.observations) {
        let (excerpt, _) = s.excerpt(repo, &p.revision)?;
        sources.push(digest(
            excerpt
                .split_once('\n')
                .context("empty excerpt")?
                .1
                .as_bytes(),
        ));
    }
    Ok(
        json!({"assignment":t,"profile":p.profile,"sources":sources,"statements":statement_context(t,p)}),
    )
}
fn keys(plan: &Plan, repo: &Path) -> Result<BTreeMap<String, String>> {
    let mut keys = BTreeMap::<String, String>::new();
    let mut ready = super::plan::Ready::new(plan, |_| false);
    while let Some(t) = ready.pop() {
        let deps = t
            .depends_on
            .iter()
            .map(|id| (id, &keys[id]))
            .collect::<Vec<_>>();
        let material = serde_json::to_vec(&(
            local_key(plan, t, repo)?,
            deps,
            include_str!("../../../examples/core/lean-toolchain"),
        ))?;
        keys.insert(t.id.clone(), digest(&material));
        ready.complete(&t.id);
    }
    Ok(keys)
}
impl Revise {
    pub fn write(self) -> Result<()> {
        let (old, old_hash) = Plan::load(&self.from_plan.canonicalize()?, &self.repo)?;
        let (new, new_hash) = Plan::load(&self.plan.canonicalize()?, &self.repo)?;
        ensure!(
            self.from_run.join("report.json").is_file(),
            "missing prior report"
        );
        let lock = fs::File::open(self.from_run.join("swarm.lock"))?;
        lock.try_lock_shared().context("prior coordinator active")?;
        let previous = snapshot(&self.from_run.join("report.json"), &old, old_hash.clone())?;
        let old_keys = keys(&old, &self.repo)?;
        let new_keys = keys(&new, &self.repo)?;
        let reusable: BTreeSet<_> = new
            .tasks
            .iter()
            .filter(|t| {
                old_keys.get(&t.id) == new_keys.get(&t.id)
                    && previous
                        .tasks
                        .get(&t.id)
                        .is_some_and(|r| r.status.complete())
            })
            .map(|t| t.id.clone())
            .collect();
        let pending = new
            .tasks
            .iter()
            .filter(|t| !reusable.contains(&t.id))
            .map(|t| &t.id)
            .collect::<Vec<_>>();
        let impact = json!({"from":old_hash,"to":new_hash,"reused":reusable,"pending":pending});
        if !self.dry_run {
            let out = self.run.context("missing destination")?;
            ensure!(!out.try_exists()?, "destination exists");
            let root = tempfile::tempdir_in(
                out.parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new(".")),
            )?;
            for dir in ["carried", "attempts", "tasks"] {
                fs::create_dir(root.path().join(dir))?;
            }
            fs::File::create(root.path().join("swarm.lock"))?;
            let mut report = Report {
                plan_sha256: new_hash,
                revision: new.revision.clone(),
                image_id: previous.image_id.clone(),
                tasks: BTreeMap::new(),
            };
            for t in &new.tasks {
                let mut record = Record::default();
                if reusable.contains(&t.id) {
                    let old = &previous.tasks[&t.id];
                    let mut ev = old.evidence.clone().context("missing saved candidate")?;
                    let bytes = candidate_bytes(&self.from_run, &ev.candidate)?;
                    ensure!(digest(&bytes) == ev.sha256, "changed saved candidate");
                    ev.candidate = PathBuf::from("carried").join(format!("{}.lean", t.id));
                    let mut f = fs::File::create(root.path().join(&ev.candidate))?;
                    f.write_all(&bytes)?;
                    f.sync_all()?;
                    record = Record {
                        status: old.status,
                        evidence: Some(ev),
                        detail: Some(format!("carried from plan {old_hash}")),
                        model: old.model.clone(),
                        ..Record::default()
                    };
                }
                report.tasks.insert(t.id.clone(), record);
            }
            checkpoint(&root.path().join("impact.json"), &impact)?;
            checkpoint(&root.path().join("report.json"), &report)?;
            fs::create_dir(&out)?;
            fs::rename(root.path(), out)?;
        }
        println!("{}", serde_json::to_string_pretty(&impact)?);
        Ok(())
    }
}
