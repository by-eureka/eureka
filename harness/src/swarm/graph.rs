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
fn local_key(p: &Plan, t: &Task, repo: &Path) -> Result<Value> {
    if let Some(c) = &t.contract {
        return Ok(
            json!({"contract":c.text,"targets":c.theorems,"imports":t.imports,"library":p.profile.manifest()}),
        );
    }
    let mut sources = Vec::new();
    for s in t
        .sources
        .iter()
        .chain(&t.observations)
        .chain(t.claims.iter().flat_map(|claim| &claim.sources))
    {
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
/// Hold every input lock through publication. Two runs of the same plan can
/// contain different proof terms, including different auxiliary definitions.
struct Prior<'a> {
    _lock: fs::File,
    run: &'a Path,
    report: Report,
    keys: BTreeMap<String, String>,
}

impl<'a> Prior<'a> {
    fn open(repo: &Path, plan: &Path, run: &'a Path) -> Result<Self> {
        let (plan, hash) = Plan::load(&plan.canonicalize()?, repo)?;
        let lock = fs::File::open(run.join("swarm.lock"))?;
        lock.try_lock_shared().context("prior coordinator active")?;
        let path = run.join("report.json");
        ensure!(path.is_file(), "missing prior report");
        let report = snapshot(&path, &plan, hash)?;
        Ok(Self {
            _lock: lock,
            run,
            report,
            keys: keys(&plan, repo)?,
        })
    }

    fn artifact(&self, id: &str) -> Option<&str> {
        let record = self.report.tasks.get(id)?;
        record
            .status
            .complete()
            .then_some(record.evidence.as_ref()?.sha256.as_str())
    }
}

/// Visit parents first. A prior remains eligible for a dependent only if
/// its *whole* dependency closure agrees with the artifacts already chosen.
fn select<'a>(
    plan: &Plan,
    keys: &BTreeMap<String, String>,
    priors: &'a [Prior<'a>],
) -> BTreeMap<String, &'a Prior<'a>> {
    let mut chosen = BTreeMap::new();
    let mut compatible = BTreeMap::<String, BTreeSet<usize>>::new();
    let mut ready = super::plan::Ready::new(plan, |_| false);
    while let Some(t) = ready.pop() {
        let eligible = priors.iter().enumerate().filter(|(i, p)| {
            keys.get(&t.id)
                .is_some_and(|key| p.keys.get(&t.id) == Some(key))
                && p.artifact(&t.id).is_some()
                && t.depends_on.iter().all(|id| compatible[id].contains(i))
        });
        let mut matching = BTreeSet::new();
        for (i, p) in eligible {
            let first = chosen.entry(t.id.clone()).or_insert(p);
            if first.artifact(&t.id) == p.artifact(&t.id) {
                matching.insert(i);
            }
        }
        compatible.insert(t.id.clone(), matching);
        ready.complete(&t.id);
    }
    chosen
}

impl Revise {
    pub fn write(self) -> Result<()> {
        ensure!(
            self.from_plan.len() == self.from_run.len(),
            "pair each --from-plan with a --from-run"
        );
        let (new, new_hash) = Plan::load(&self.plan.canonicalize()?, &self.repo)?;
        let priors = self
            .from_plan
            .iter()
            .zip(&self.from_run)
            .map(|(plan, run)| Prior::open(&self.repo, plan, run))
            .collect::<Result<Vec<_>>>()?;
        let mut reusable = keys(&new, &self.repo)?;
        for task in &self.redo {
            ensure!(
                reusable.remove(task).is_some(),
                "unknown or repeated task {task}"
            );
        }
        let chosen = select(&new, &reusable, &priors);
        let first = priors.first().context("missing prior run")?;
        let image_id = first.report.image_id.clone();
        ensure!(
            priors.iter().all(|p| p.report.image_id == image_id),
            "prior runs use different images"
        );
        let pending = new
            .tasks
            .iter()
            .filter(|t| !chosen.contains_key(&t.id))
            .map(|t| &t.id)
            .collect::<Vec<_>>();
        let from = if priors.len() == 1 {
            json!(first.report.plan_sha256)
        } else {
            json!(
                priors
                    .iter()
                    .map(|p| &p.report.plan_sha256)
                    .collect::<Vec<_>>()
            )
        };
        let impact = json!({"from":from,"to":new_hash,"reused":chosen.keys().collect::<Vec<_>>(),"pending":pending});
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
                image_id,
                tasks: BTreeMap::new(),
            };
            for t in &new.tasks {
                let mut record = Record::default();
                if let Some(prior) = chosen.get(&t.id) {
                    let old_hash = &prior.report.plan_sha256;
                    let old = &prior.report.tasks[&t.id];
                    let mut ev = old.evidence.clone().context("missing saved candidate")?;
                    let bytes = candidate_bytes(prior.run, &ev.candidate)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use harness::campaign::{Evidence, Status};

    fn prior<'a>(plan: &Plan, files: &[(&str, &str)]) -> Result<Prior<'a>> {
        let records = files
            .iter()
            .map(|&(id, sha)| {
                (
                    id.into(),
                    Record {
                        status: Status::Verified,
                        evidence: Some(Evidence {
                            sha256: sha.into(),
                            candidate: id.into(),
                            note: String::new(),
                        }),
                        ..Record::default()
                    },
                )
            })
            .collect();
        Ok(Prior {
            _lock: tempfile::tempfile()?,
            run: Path::new("."),
            keys: keys(plan, Path::new("."))?,
            report: Report {
                plan_sha256: "plan".into(),
                revision: plan.revision.clone(),
                image_id: Some("image".into()),
                tasks: records,
            },
        })
    }

    #[test]
    fn reuse_respects_the_actual_transitive_imports_from_each_run() -> Result<()> {
        let task = |id: &str, deps: &[&str]| {
            let mut t =
                Task::draft(id.into(), "x.tex".into(), "prove".into()).with_contract(id.into());
            t.depends_on = deps.iter().map(|s| s.to_string()).collect();
            t.imports = t.depends_on.clone();
            t
        };
        let mut plan = Plan {
            revision: "a".repeat(40),
            tasks: vec![
                task("root", &["mid"]),
                task("mid", &["base"]),
                task("base", &[]),
                task("other", &[]),
            ],
            profile: Default::default(),
            coverage: vec![],
        };
        let prior_keys = keys(&plan, Path::new("."))?;
        let left = prior(&plan, &[("base", "one"), ("mid", "same")])?;
        let right = prior(
            &plan,
            &[
                ("base", "two"),
                ("mid", "same"),
                ("root", "proof"),
                ("other", "independent"),
            ],
        )?;
        let mut runs = [left, right];
        // Identical mid-level files can import different base proofs.
        let chosen = select(&plan, &prior_keys, &runs);
        assert_eq!(
            chosen.keys().map(String::as_str).collect::<Vec<_>>(),
            ["base", "mid", "other"]
        );
        assert_eq!(chosen["base"].artifact("base"), Some("one"));
        runs[1]
            .report
            .tasks
            .get_mut("base")
            .unwrap()
            .evidence
            .as_mut()
            .unwrap()
            .sha256 = "one".into();
        assert_eq!(select(&plan, &prior_keys, &runs).len(), 4);
        let mut reusable = prior_keys.clone();
        reusable.remove("mid");
        let kept = select(&plan, &reusable, &runs);
        assert_eq!(
            kept.keys().map(String::as_str).collect::<Vec<_>>(),
            ["base", "other"]
        );
        plan.tasks[2]
            .contract
            .as_mut()
            .unwrap()
            .text
            .push_str(" changed");
        let current = keys(&plan, Path::new("."))?;
        let chosen = select(&plan, &current, &runs);
        assert_eq!(
            chosen.keys().map(String::as_str).collect::<Vec<_>>(),
            ["other"]
        );
        Ok(())
    }
}
