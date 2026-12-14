//! Read persisted worker attempts for retries and accounting.
use super::{Record, candidate_bytes, plan::Task};
use crate::responses::Usage;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Deserialize, Serialize)]
pub struct Attempt {
    pub turns: usize,
    pub usage: Usage,
    pub termination: String,
    pub status: String,
}

impl Attempt {
    fn at_limit(&self) -> bool {
        matches!(
            self.termination.as_str(),
            "turn_limit" | "empty_turn_limit" | "output_limit"
        )
    }
}

pub fn directories(path: &Path) -> Result<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        ensure!(
            entry.file_type()?.is_dir(),
            "unexpected entry {}",
            entry.path().display()
        );
        dirs.push(entry.path());
    }
    dirs.sort();
    Ok(dirs)
}

pub fn worker_dir(attempt: &Path, store: &str) -> Result<Option<PathBuf>> {
    let path = attempt.join(store);
    if !path.try_exists()? {
        return Ok(None);
    }
    let pools = directories(&path)?;
    ensure!(pools.len() <= 1, "multiple pools for one swarm attempt");
    Ok(pools
        .first()
        .map(|p| p.join("attempts"))
        .filter(|p| p.is_dir()))
}

fn lead_dir(attempt: &Path) -> Result<Option<PathBuf>> {
    Ok(worker_dir(attempt, "store")?.map(|workers| workers.join("attempt-000001")))
}

fn load_lead(attempt: &Path) -> Result<Option<(PathBuf, Attempt)>> {
    let Some(dir) = lead_dir(attempt)? else {
        return Ok(None);
    };
    let path = dir.join("result.json");
    if !path.try_exists()? {
        return Ok(None);
    }
    Ok(Some((dir, serde_json::from_slice(&fs::read(path)?)?)))
}

fn lead(run: &Path, record: &Record) -> Result<Option<(PathBuf, Attempt)>> {
    match &record.attempt {
        Some(path) => load_lead(&run.join(path)),
        None => Ok(None),
    }
}

/// Completed lead turns are evidence of effort, never evidence for a lemma.
pub fn latest(run: &Path, record: &Record) -> Result<Option<Attempt>> {
    Ok(lead(run, record)?.map(|(_, attempt)| attempt))
}

pub fn failed_to_start(run: &Path, record: &Record) -> Result<bool> {
    Ok(lead(run, record)?.is_some_and(|(_, a)| a.termination == "startup_error" && a.turns == 0))
}

/// A drafting worker may have spent its last turn on a useful edit.
/// Only a clean turn limit allows a caller to check an unreported file.
pub fn last_edit(attempt: &Path) -> Result<Option<Vec<u8>>> {
    if let Some((dir, result)) = load_lead(attempt)?
        && result.status == "not_submitted"
        && result.at_limit()
    {
        let file = dir.strip_prefix(attempt)?.join("candidate.lean");
        return Ok(Some(candidate_bytes(attempt, &file)?));
    }
    Ok(None)
}

/// A rejected, unchanged stub can justify another decomposition. A draft,
/// a negative attempt or an infrastructure failure still needs a normal retry.
pub fn exhausted_stub(run: &Path, task: &Task, record: &Record) -> Result<bool> {
    let Some(original) = task.contract_source() else {
        return Ok(false);
    };
    let Some((dir, result)) = lead(run, record)? else {
        return Ok(false);
    };
    if record.refuting || result.status != "rejected" || !result.at_limit() {
        return Ok(false);
    }
    let candidate = dir.strip_prefix(run)?.join("candidate.lean");
    if candidate_bytes(run, &candidate)? != original.as_bytes() {
        return Ok(false);
    }
    match &record.seed {
        Some(seed) => Ok(candidate_bytes(run, seed)? == original.as_bytes()),
        None => Ok(true),
    }
}

// Swarm workers have exactly one pool and one lead. A hard interruption may
// precede pool allocation or candidate capture; fall back to the prior seed.
pub fn retry_candidate(root: &Path, record: &Record) -> Result<Option<PathBuf>> {
    if let Some(draft) = record.handoff() {
        draft.read(root)?;
        return Ok(Some(draft.candidate.clone()));
    }
    if record.refuting {
        return Ok(record.seed.clone());
    }
    if let Some(path) = &record.attempt
        && let Some(lead) = lead_dir(&root.join(path))?
    {
        let file = lead.join("candidate.lean");
        if file.try_exists()? {
            return Ok(Some(file.strip_prefix(root)?.to_owned()));
        }
    }
    Ok(record.seed.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_clean_limits_allow_an_unreported_draft() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let lead = root.join("store/pool/attempts/attempt-000001");
        fs::create_dir_all(&lead)?;
        fs::write(lead.join("candidate.lean"), "final edit")?;
        assert!(last_edit(root)?.is_none());
        let check = |status: &str, termination: &str| -> Result<Option<Vec<u8>>> {
            fs::write(
                lead.join("result.json"),
                serde_json::to_vec(&Attempt {
                    turns: 1,
                    usage: Default::default(),
                    status: status.into(),
                    termination: termination.into(),
                })?,
            )?;
            last_edit(root)
        };
        assert_eq!(
            check("not_submitted", "turn_limit")?.unwrap(),
            b"final edit"
        );
        assert!(check("failed", "turn_limit")?.is_none());
        assert!(check("not_submitted", "cancelled")?.is_none());
        assert!(check("failed", "error")?.is_none());
        Ok(())
    }

    #[test]
    fn an_inconclusive_negation_never_replaces_the_proof_draft() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let saved = PathBuf::from("run/store/pool-1/attempts/attempt-000001/candidate.lean");
        fs::create_dir_all(dir.path().join(saved.parent().unwrap()))?;
        fs::write(dir.path().join(&saved), "negation")?;
        let mut previous = Record {
            attempt: Some("run".into()),
            seed: Some("original.lean".into()),
            refuting: true,
            ..Default::default()
        };
        assert_eq!(retry_candidate(dir.path(), &previous)?, previous.seed);
        previous.refuting = false;
        assert_eq!(retry_candidate(dir.path(), &previous)?, Some(saved));
        Ok(())
    }
}
