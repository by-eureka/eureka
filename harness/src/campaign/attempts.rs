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

fn lead_dir(run: &Path, record: &Record) -> Result<Option<PathBuf>> {
    let Some(attempt) = &record.attempt else {
        return Ok(None);
    };
    Ok(worker_dir(&run.join(attempt), "store")?.map(|workers| workers.join("attempt-000001")))
}

fn lead(run: &Path, record: &Record) -> Result<Option<(PathBuf, Attempt)>> {
    let Some(dir) = lead_dir(run, record)? else {
        return Ok(None);
    };
    let path = dir.join("result.json");
    if !path.try_exists()? {
        return Ok(None);
    }
    Ok(Some((dir, serde_json::from_slice(&fs::read(path)?)?)))
}

pub fn failed_to_start(run: &Path, record: &Record) -> Result<bool> {
    Ok(lead(run, record)?.is_some_and(|(_, a)| a.termination == "startup_error" && a.turns == 0))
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
    if record.refuting
        || result.status != "rejected"
        || !matches!(
            result.termination.as_str(),
            "turn_limit" | "empty_turn_limit"
        )
    {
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
    if record.refuting {
        return Ok(record.seed.clone());
    }
    if let Some(lead) = lead_dir(root, record)? {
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
