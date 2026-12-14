//! Read persisted worker attempts for retries and accounting.
use super::Record;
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

pub fn failed_to_start(run: &Path, record: &Record) -> Result<bool> {
    let Some(attempt) = &record.attempt else {
        return Ok(false);
    };
    let Some(workers) = worker_dir(&run.join(attempt), "store")? else {
        return Ok(false);
    };
    let path = workers.join("attempt-000001/result.json");
    if !path.try_exists()? {
        return Ok(false);
    }
    let result: Attempt = serde_json::from_slice(&fs::read(path)?)?;
    Ok(result.termination == "startup_error" && result.turns == 0)
}

// Swarm workers have exactly one pool and one lead. A hard interruption may
// precede pool allocation or candidate capture; fall back to the prior seed.
pub fn retry_candidate(root: &Path, record: &Record) -> Result<Option<PathBuf>> {
    if record.refuting {
        return Ok(record.seed.clone());
    }
    if let Some(previous) = &record.attempt
        && let Some(workers) = worker_dir(&root.join(previous), "store")?
    {
        let file = workers.join("attempt-000001/candidate.lean");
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
