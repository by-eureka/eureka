//! Private scratch space and single-writer publication for proof artifacts.
use anyhow::{Context, Result, ensure};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::Path,
};
use tempfile::{Builder, TempDir};

/// Restrict newly created directories without changing an existing parent.
pub fn create_private_dir(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path)
        .with_context(|| format!("create {}", path.display()))
}

fn private() -> Builder<'static, 'static> {
    let mut builder = Builder::new();
    builder.permissions(fs::Permissions::from_mode(0o700));
    builder
}

pub fn private_tempdir() -> Result<TempDir> {
    Ok(private().tempdir()?)
}

/// Publish once. A restart can reuse identical bytes but cannot change a target
/// under an existing approval, even if a previous stage was interrupted.
pub fn pin(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("missing parent")?;
    create_private_dir(parent)?;
    if path.try_exists()? {
        ensure!(
            fs::read(path)? == bytes,
            "{} changed, start a new run",
            path.display()
        );
        return Ok(());
    }
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path)?;
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

/// Build next to the destination so a completed directory can appear in one
/// rename. The temporary directory owns the permissions of the published tree.
pub struct StagedDir<'a> {
    temp: TempDir,
    dest: &'a Path,
}

impl<'a> StagedDir<'a> {
    pub fn new(dest: &'a Path) -> Result<Self> {
        ensure!(
            !dest.try_exists()?,
            "output already exists: {}",
            dest.display()
        );
        let parent = dest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        create_private_dir(parent)?;
        Ok(Self {
            temp: private().tempdir_in(parent)?,
            dest,
        })
    }

    pub fn path(&self) -> &Path {
        self.temp.path()
    }

    pub fn publish(self) -> Result<()> {
        // A second writer may have published since new(), even to an empty directory.
        renameat_with(
            CWD,
            self.temp.path(),
            CWD,
            self.dest,
            RenameFlags::NOREPLACE,
        )
        .with_context(|| format!("publish {}", self.dest.display()))?;
        // The old temporary name no longer belongs to us.
        let _ = self.temp.keep();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner_only(path: &Path) -> Result<()> {
        assert_eq!(path.metadata()?.permissions().mode() & 0o777, 0o700);
        Ok(())
    }

    #[test]
    fn a_revision_is_private_during_construction_and_after_publication() -> Result<()> {
        let run = private_tempdir()?;
        let out = run.path().join("revision/proof");
        let dir = StagedDir::new(&out)?;
        owner_only(run.path())?;
        owner_only(out.parent().unwrap())?;
        owner_only(dir.path())?;
        fs::write(dir.path().join("receipt"), b"done")?;
        assert!(!out.exists());
        dir.publish()?;
        owner_only(&out)?;
        assert_eq!(fs::read(out.join("receipt"))?, b"done");
        assert!(StagedDir::new(&out).is_err());
        Ok(())
    }

    #[test]
    fn a_late_writer_cannot_replace_even_an_empty_result() -> Result<()> {
        let run = private_tempdir()?;
        let out = run.path().join("release");
        let first = StagedDir::new(&out)?;
        let second = StagedDir::new(&out)?;
        let scratch = second.path().to_owned();
        fs::write(scratch.join("late"), b"ignored")?;
        first.publish()?;
        assert!(second.publish().is_err());
        assert!(out.read_dir()?.next().is_none());
        assert!(!scratch.exists());
        Ok(())
    }
}
