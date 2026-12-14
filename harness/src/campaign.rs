//! Shared plan and persisted run format used by the coordinator and offline tools.
pub mod attempts;
pub mod plan;
pub mod review;
use anyhow::{Context, Result, ensure};
use plan::{Plan, Task, digest};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    Running,
    Reported,
    Verified,
    /// Comparator accepted the negation. This cannot discharge a dependency.
    Refuted,
    /// A search for a counterexample returned observations but no proof.
    Inconclusive,
    /// The lead handed a partial proof to the planner. It cannot be imported.
    NeedsPlan,
    Failed,
    Blocked,
}
impl Status {
    pub fn complete(self) -> bool {
        matches!(self, Self::Reported | Self::Verified)
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Evidence {
    pub candidate: PathBuf,
    pub sha256: String,
    pub note: String,
}

impl Evidence {
    /// Check the bytes we actually hand off. A snapshot validates an earlier
    /// read and cannot protect another open of the same path.
    pub fn read(&self, run: &Path) -> Result<Vec<u8>> {
        let bytes = candidate_bytes(run, &self.candidate)?;
        ensure!(
            digest(&bytes) == self.sha256,
            "saved candidate changed: {}",
            self.candidate.display()
        );
        Ok(bytes)
    }
}

#[derive(Serialize, Deserialize)]
pub struct Record {
    pub status: Status,
    pub attempt: Option<PathBuf>,
    /// A negative attempt has a different target. Its draft can never seed
    /// another attempt to prove the positive statement.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refuting: bool,
    /// A challenge may intervene between a prover and the planner. Keep
    /// the positive draft distinct from the result of the negative attempt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior_handoff: Option<Evidence>,
    /// Unverified observations survive positive retries on this same contract.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenge_note: Option<String>,
    #[serde(default)]
    pub seed: Option<PathBuf>,
    #[serde(default)]
    pub model: Option<String>,
    pub started: Option<u64>,
    pub finished: Option<u64>,
    pub evidence: Option<Evidence>,
    pub detail: Option<String>,
}

impl Default for Record {
    fn default() -> Self {
        Self {
            status: Status::Pending,
            attempt: None,
            refuting: false,
            prior_handoff: None,
            challenge_note: None,
            seed: None,
            model: None,
            started: None,
            finished: None,
            evidence: None,
            detail: None,
        }
    }
}

impl Record {
    pub fn handoff(&self) -> Option<&Evidence> {
        match self.status {
            Status::NeedsPlan if !self.refuting => self.evidence.as_ref(),
            Status::Inconclusive | Status::Failed if self.refuting => self.prior_handoff.as_ref(),
            _ => None,
        }
    }

    /// Only evidence for the assigned task can release or seed dependents.
    pub fn committed_digest(&self) -> Option<&str> {
        self.evidence
            .as_ref()
            .filter(|_| self.status.complete() && !self.refuting)
            .map(|e| e.sha256.as_str())
    }
}

#[derive(Serialize, Deserialize)]
pub struct Report {
    pub plan_sha256: String,
    pub revision: String,
    #[serde(default)]
    pub image_id: Option<String>,
    pub tasks: BTreeMap<String, Record>,
}

impl Report {
    pub fn refuted(&self) -> Option<&str> {
        self.tasks
            .iter()
            .find(|(_, r)| r.status == Status::Refuted)
            .map(|(id, _)| id.as_str())
    }
}

pub fn checkpoint(path: &Path, report: &impl Serialize) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    serde_json::to_writer_pretty(&mut temp, report)?;
    temp.write_all(b"\n")?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    fs::File::open(path.parent().unwrap())?.sync_all()?;
    Ok(())
}

pub fn snapshot(path: &Path, plan: &Plan, hash: String) -> Result<Report> {
    if !path.try_exists()? {
        return Ok(Report {
            plan_sha256: hash,
            revision: plan.revision.clone(),
            image_id: None,
            tasks: plan
                .tasks
                .iter()
                .map(|t| (t.id.clone(), Record::default()))
                .collect(),
        });
    }
    let mut r: Report = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(
        r.plan_sha256 == hash && r.revision == plan.revision,
        "run belongs to a different plan or contract. {} records {} at {}, expected {hash} at {}",
        path.display(),
        r.plan_sha256,
        r.revision,
        plan.revision
    );
    ensure!(
        r.tasks.len() == plan.tasks.len() && plan.tasks.iter().all(|t| r.tasks.contains_key(&t.id)),
        "inconsistent saved task list"
    );
    for (id, record) in &mut r.tasks {
        let receipt = path
            .parent()
            .unwrap()
            .join("tasks")
            .join(format!("{id}.json"));
        if receipt.try_exists()? {
            *record = serde_json::from_slice(&fs::read(receipt)?)?;
        }

        ensure!(
            !record.refuting || !(record.status.complete() || record.status == Status::NeedsPlan),
            "refutation cannot supply a proof or a draft for {id}"
        );
        ensure!(
            record.status != Status::Refuted || record.refuting,
            "missing refutation attempt for {id}"
        );
        if record.status == Status::Inconclusive {
            ensure!(
                record.refuting && record.evidence.is_none() && record.challenge_note.is_some(),
                "inconsistent counterexample report for {id}"
            );
        }
        if let Some(draft) = &record.prior_handoff {
            ensure!(
                record.refuting && record.seed.as_ref() == Some(&draft.candidate),
                "challenge lost the original draft for {id}"
            );
            draft.read(path.parent().unwrap())?;
        }
        if record.status.complete() || matches!(record.status, Status::Refuted | Status::NeedsPlan)
        {
            let ev = record.evidence.as_ref().context("missing evidence")?;
            ev.read(path.parent().unwrap())
                .with_context(|| format!("task {id}"))?;
        }
    }
    Ok(r)
}

pub fn candidate_bytes(run: &Path, file: &Path) -> Result<Vec<u8>> {
    let path = worktrees::RelPath::new(file.to_str().context("invalid candidate path")?)?;
    Ok(worktrees::read_beneath(
        run,
        &path,
        crate::proof_files::MAX_FILE,
    )?)
}

pub fn statement_context(task: &Task, plan: &Plan) -> String {
    plan.tasks
        .iter()
        .filter(|p| task.statements.contains(&p.id))
        .map(|p| {
            format!(
                "{} (operator statement)\n{}\n{}\n",
                p.id,
                p.statement,
                p.contract.as_ref().expect("validated statement").text
            )
        })
        .collect()
}

pub fn import_header(ids: &[String]) -> String {
    ids.iter()
        .map(|id| format!("import Proofs.Accepted.«{id}»\n"))
        .collect()
}

/// Lean quotes task IDs in module names. The filesystem uses the ID as is.
pub fn module_file(id: &str) -> String {
    format!("Proofs/Accepted/{id}.lean")
}

pub fn closure<'a>(plan: &'a Plan, roots: &[String]) -> Result<BTreeMap<String, &'a Task>> {
    let by_id: BTreeMap<_, _> = plan.tasks.iter().map(|t| (t.id.as_str(), t)).collect();
    let mut todo = if roots.is_empty() {
        by_id.keys().map(|id| id.to_string()).collect()
    } else {
        roots.to_vec()
    };
    let mut result = BTreeMap::new();
    while let Some(id) = todo.pop() {
        let t = *by_id
            .get(id.as_str())
            .with_context(|| format!("unknown task {id}"))?;
        if result.insert(id, t).is_none() {
            todo.extend(t.imports.iter().cloned())
        }
    }
    Ok(result)
}

pub struct Module {
    pub id: String,
    pub reference: String,
    pub theorems: Vec<String>,
    pub evidence: Evidence,
}

// A verified parent can itself import earlier results. Materialize the full closure.
// Use the same module names in the private challenge and in the candidate.
pub fn imported_modules(task: &Task, plan: &Plan, report: &Report) -> Result<Vec<Module>> {
    let mut modules = Vec::new();
    let mut pending = task.imports.clone();
    let mut seen = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let parent = plan
            .tasks
            .iter()
            .find(|t| t.id == id)
            .context("missing import")?;
        let record = &report.tasks[&id];
        ensure!(
            record.status == Status::Verified,
            "import {id} lacks a verified candidate"
        );
        let reference = parent
            .contract_source()
            .context("import lacks a contract")?;
        modules.push(Module {
            id,
            reference,
            theorems: parent.targets(),
            evidence: record
                .evidence
                .as_ref()
                .context("missing import evidence")?
                .clone(),
        });
        pending.extend(parent.imports.iter().cloned());
    }
    Ok(modules)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handoffs_recheck_the_contents_and_reject_symlinks() -> Result<()> {
        let run = tempfile::tempdir()?;
        let candidate = run.path().join("lemma.lean");
        let source = b"theorem result : True := by trivial";
        fs::write(&candidate, source)?;
        let evidence = Evidence {
            candidate: "lemma.lean".into(),
            sha256: digest(source),
            note: String::new(),
        };
        assert_eq!(evidence.read(run.path())?, source);
        fs::write(&candidate, b"theorem result : True := by sorry")?;
        assert!(evidence.read(run.path()).is_err());
        fs::remove_file(&candidate)?;
        fs::write(run.path().join("copy"), source)?;
        std::os::unix::fs::symlink("copy", &candidate)?;
        assert!(evidence.read(run.path()).is_err());
        Ok(())
    }
}
