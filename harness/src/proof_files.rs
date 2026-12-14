//! Trusted submission scope and the on-disk form used by restart and reverification.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use worktrees::{Frozen, RelPath, Task, read_beneath};

pub const MAX_FILE: u64 = 4 * 1024 * 1024;
pub type Sources = BTreeMap<RelPath, String>;

// Both editable files and fixed imports are existing, ordinary Lean modules.
// Pool::create rejects symlinks and oversized inputs when capturing the template.
fn lean_source(root: &Path, name: &str, challenge: &str) -> Result<RelPath> {
    let path = RelPath::new(name)?;
    ensure!(
        name.ends_with(".lean") && !path.as_path().ends_with("lakefile.lean") && name != challenge,
        "protected or invalid proof path: {path}"
    );
    ensure!(
        root.join(path.as_path()).is_file(),
        "missing proof file {path}"
    );
    Ok(path)
}

/// The worker and the comparator both import the same module names. Only
/// the private challenge build replaces an implementation with its contract.
#[derive(Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Manifest {
    Files(Vec<String>),
    WithImports {
        files: Vec<String>,
        contracts: Vec<String>,
        /// These comparator targets belong to the imports. Retain them
        /// when replacing a local conjecture by its negation.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        imported_theorems: Vec<String>,
    },
}

impl Manifest {
    fn read(root: &Path) -> Result<Option<Self>> {
        match std::fs::read(root.join("proof-files.json")) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            data => Ok(Some(
                serde_json::from_slice(&data?).context("invalid proof-files.json")?,
            )),
        }
    }

    pub fn write(&self, root: &Path) -> Result<()> {
        let path = root.join("proof-files.json");
        std::fs::write(&path, serde_json::to_vec_pretty(self)?)
            .with_context(|| format!("write {}", path.display()))
    }

    pub fn imported_theorems(&self) -> &[String] {
        match self {
            Self::Files(_) => &[],
            Self::WithImports {
                imported_theorems, ..
            } => imported_theorems,
        }
    }

    pub(crate) fn retarget(root: &Path, target: String) -> Result<Self> {
        let mut manifest = Self::read(root)?.unwrap_or_else(|| Self::Files(vec![]));
        let (Self::Files(files) | Self::WithImports { files, .. }) = &mut manifest;
        *files = vec![target];
        manifest.write(root)?;
        Ok(manifest)
    }

    /// Called on a fresh, unmodified pool snapshot before executing any
    /// candidate code. Contract files are inert data in all worker projects.
    pub(crate) fn restore_contracts(root: &Path, challenge: &str) -> Result<()> {
        let Some(Self::WithImports {
            files, contracts, ..
        }) = Self::read(root)?
        else {
            return Ok(());
        };
        for name in contracts {
            let path = lean_source(root, &name, challenge)?;
            ensure!(!files.contains(&name), "editable import: {name}");
            let dest = root.join(path.as_path());
            std::fs::rename(dest.with_extension("lean.contract"), &dest)
                .with_context(|| format!("restore contract for {name}"))?;
        }
        Ok(())
    }
}

/// Without a manifest, preserve the existing single-file CLI.
pub fn scope(
    template: &Path,
    requested_primary: Option<&str>,
    challenge: &str,
) -> Result<(RelPath, BTreeSet<RelPath>)> {
    let names = match Manifest::read(template)? {
        None => {
            return Ok((
                RelPath::new(requested_primary.unwrap_or("Proofs/Solution.lean"))?,
                BTreeSet::new(),
            ));
        }
        Some(Manifest::Files(files) | Manifest::WithImports { files, .. }) => files,
    };
    let first = names
        .first()
        .context("proof-files.json must name at least one file")?;
    let primary = RelPath::new(requested_primary.unwrap_or(first))?;
    let mut files = BTreeSet::new();
    for name in names {
        let path = lean_source(template, &name, challenge)?;
        ensure!(files.insert(path), "duplicate proof path: {name}");
    }
    ensure!(
        files.remove(&primary),
        "proof-files.json must include the primary target {primary}"
    );
    Ok((primary, files))
}

pub fn load(task: &Task, input: &Path) -> Result<Sources> {
    let limits = task.limits();
    if input.is_dir() {
        let mut remaining = limits.max_source_bytes;
        return task
            .targets()
            .map(|p| {
                let bytes = read_beneath(input, p, limits.max_file_bytes.min(remaining))
                    .with_context(|| format!("load {p} from {}", input.display()))?;
                remaining -= bytes.len() as u64;
                Ok((p.clone(), String::from_utf8(bytes)?))
            })
            .collect();
    }
    ensure!(
        task.targets().count() == 1,
        "multi-file candidates require a directory containing all declared paths"
    );
    let mut source = String::new();
    std::fs::File::open(input)?
        .take(limits.max_file_bytes + 1)
        .read_to_string(&mut source)?;
    ensure!(
        source.len() as u64 <= limits.max_file_bytes,
        "candidate exceeds size limit"
    );
    Ok([(task.target().clone(), source)].into())
}

/// Single-file runs keep candidate.lean. Multi-file runs save relative paths below candidate/.
pub fn save(frozen: &Frozen, dir: &Path) -> Result<PathBuf> {
    if frozen.files().len() == 1 {
        let path = dir.join("candidate.lean");
        crate::trace::artifact(&path, frozen.bytes())?;
        return Ok(path);
    }
    let stage = tempfile::Builder::new()
        .prefix(".candidate-")
        .tempdir_in(dir)?;
    for (path, bytes) in frozen.files() {
        let dest = stage.path().join(path.as_path());
        std::fs::create_dir_all(dest.parent().unwrap())?;
        crate::trace::artifact(&dest, bytes)?;
    }
    let path = dir.join("candidate");
    std::fs::rename(stage.path(), &path)?;
    Ok(path)
}

#[cfg(test)]
#[path = "../tests/unit/proof_files.rs"]
mod tests;
