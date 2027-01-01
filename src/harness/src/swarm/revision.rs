//! Reuse verified evidence across plans with matching contracts and dependencies.
//! Both `swarm revise` and the LaTeX proof planner go through this path.
use anyhow::{Context, Result, ensure};
use harness::campaign::{
    Record, Report, checkpoint,
    plan::{Plan, Ready, Task, digest},
    snapshot, statement_context,
};
use harness::storage::StagedDir;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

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
    let mut ready = Ready::new(plan, |_| false);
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
pub(super) struct Prior {
    _lock: fs::File,
    pub run: PathBuf,
    pub plan: Plan,
    pub report: Report,
    keys: BTreeMap<String, String>,
}

impl Prior {
    pub fn open(repo: &Path, plan: &Path, run: &Path) -> Result<Self> {
        let (plan, hash) = Plan::load(&plan.canonicalize()?, repo)?;
        let lock = fs::File::open(run.join("swarm.lock"))?;
        lock.try_lock_shared().context("prior coordinator active")?;
        let path = run.join("report.json");
        ensure!(path.is_file(), "missing prior report");
        let report = snapshot(&path, &plan, hash)?;
        Ok(Self {
            _lock: lock,
            run: run.into(),
            report,
            keys: keys(&plan, repo)?,
            plan,
        })
    }

    fn artifact(&self, id: &str) -> Option<&str> {
        self.report.tasks.get(id)?.committed_digest()
    }

    /// Use the same dependency check for planning as for publishing the
    /// revision. A planner can keep a familiar ID while changing its claim.
    pub fn reusable(&self, plan: &Plan, repo: &Path) -> Result<BTreeSet<String>> {
        Ok(select(plan, &keys(plan, repo)?, std::slice::from_ref(self))
            .into_keys()
            .collect())
    }
}

/// Visit parents first. A prior remains eligible for a dependent only if
/// its *whole* dependency closure agrees with the artifacts already chosen.
fn select<'a>(
    plan: &Plan,
    keys: &BTreeMap<String, String>,
    priors: &'a [Prior],
) -> BTreeMap<String, &'a Prior> {
    let mut chosen = BTreeMap::new();
    let mut compatible = BTreeMap::<String, BTreeSet<usize>>::new();
    let mut ready = Ready::new(plan, |_| false);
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

/// With no destination, compute only the impact of the revision.
pub(super) fn revise(
    repo: &Path,
    priors: &[Prior],
    plan: &Path,
    redo: &[String],
    destination: Option<&Path>,
) -> Result<Value> {
    let (new, new_hash) = Plan::load(&plan.canonicalize()?, repo)?;
    let mut reusable = keys(&new, repo)?;
    for task in redo {
        ensure!(
            reusable.remove(task).is_some(),
            "unknown or repeated task {task}"
        );
    }
    let chosen = select(&new, &reusable, priors);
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
    if let Some(out) = destination {
        let root = StagedDir::new(out)?;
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
                let bytes = ev.read(&prior.run)?;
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
        root.publish()?;
    }
    Ok(impact)
}

#[cfg(test)]
mod tests {
    use super::*;
    use harness::campaign::{Evidence, Status};

    fn prior(plan: &Plan, files: &[(&str, &str)]) -> Result<Prior> {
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
            run: PathBuf::from("."),
            plan: plan.clone(),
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
        let other = runs[1].report.tasks.get_mut("other").unwrap();
        other.status = Status::Refuted;
        other.refuting = true;
        assert!(!select(&plan, &prior_keys, &runs).contains_key("other"));
        let other = runs[1].report.tasks.get_mut("other").unwrap();
        other.status = Status::Verified;
        other.refuting = false;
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
