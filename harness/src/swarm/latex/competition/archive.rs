//! Only the output mount survives Docker's --rm. Publish each audited project
//! before review and typesetting, then collect the run records at shutdown.
use super::Submission;
use anyhow::{Result, ensure};
use std::{
    fs,
    io::{Seek, Write},
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    path::Path,
    process::Command,
};

impl Submission {
    pub(in crate::swarm::latex) fn keep_proof(&self, id: &str, audit: &Path) {
        self.archive(audit, &format!("{id}-lean.tar.gz"));
    }

    pub(super) fn archive(&self, root: &Path, name: &str) {
        // A failed auxiliary export must not discard a paper or stop its peers.
        if let Err(error) = pack(root, &self.output.join(name)) {
            eprintln!("Could not export {name}: {error:#}");
        }
    }
}

fn pack(root: &Path, dest: &Path) -> Result<()> {
    let mut files = tempfile::tempfile()?;
    list(root, root, &mut files)?;
    files.rewind()?;
    let archive = tempfile::NamedTempFile::new_in(dest.parent().unwrap())?;
    let status = Command::new("/usr/bin/tar")
        .env_clear()
        .current_dir(root)
        .args(["-czf", "-", "--no-recursion", "--null", "-T", "-"])
        .stdin(files)
        .stdout(archive.as_file().try_clone()?)
        .status()?;
    ensure!(status.success(), "tar exited with {status}");
    archive
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o644))?;
    archive.as_file().sync_all()?;
    archive.persist(dest)?;
    Ok(())
}

// Never follow worker links, include .lake or ship compiler caches and
// Comparator's large intermediate declaration exports. NUL separates names,
// so even a leading dash or a newline cannot be interpreted as a tar option.
fn list(root: &Path, dir: &Path, files: &mut fs::File) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name().as_bytes().starts_with(b".") {
            continue;
        }
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            list(root, &path, files)?;
        } else if kind.is_file()
            && (entry.file_name() == "lean-toolchain"
                || matches!(
                    path.extension().and_then(|ext| ext.to_str()),
                    Some(
                        "lean"
                            | "toml"
                            | "json"
                            | "jsonl"
                            | "contract"
                            | "md"
                            | "tex"
                            | "txt"
                            | "log"
                            | "gap"
                            | "ok"
                            | "thin"
                    )
                ))
        {
            files.write_all(path.strip_prefix(root)?.as_os_str().as_bytes())?;
            files.write_all(&[0])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn preserve_lean_and_traces_without_following_links() -> Result<()> {
        let work = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let submission = Submission::prepare(
            br#"{"problems":[{"id":"Q1","latex":"question"}]}"#,
            work.path(),
            output.path(),
        )?;
        let audit = work
            .path()
            .join("run/p001/translation-1/release-test/audit");
        let project = audit.join("project");
        fs::create_dir_all(project.join("Proofs/Accepted"))?;
        fs::create_dir(project.join(".lake"))?;
        fs::write(project.join(".lake/cache.json"), "cache")?;
        fs::write(audit.join("audit.json"), "{}")?;
        fs::write(audit.join("challenge.ndjson"), "intermediate")?;
        symlink("/etc/passwd", project.join("link.lean"))?;
        symlink(work.path(), project.join("loop"))?;
        for name in [
            "Proofs/Accepted/p001.lean",
            "Proofs.lean",
            "lean-toolchain",
            "lakefile.toml",
            "lake-manifest.json",
        ] {
            fs::write(project.join(name), name)?;
        }
        submission.keep_proof("p001", &audit);
        let proof = output.path().join("p001-lean.tar.gz");
        assert!(proof.is_file());
        fs::write(work.path().join("run/trace.jsonl"), "{}\n")?;
        submission.archive(work.path(), "evidence.tar.gz");
        drop(submission);
        drop(work);

        let unpack = |path: &Path| -> Result<tempfile::TempDir> {
            assert_eq!(path.metadata()?.permissions().mode() & 0o777, 0o644);
            let dest = tempfile::tempdir()?;
            assert!(
                Command::new("tar")
                    .arg("-xzf")
                    .arg(path)
                    .current_dir(dest.path())
                    .status()?
                    .success()
            );
            Ok(dest)
        };
        let lean = unpack(&proof)?;
        assert!(lean.path().join("audit.json").is_file());
        assert!(!lean.path().join("challenge.ndjson").exists());
        let saved = lean.path().join("project");
        assert_eq!(
            fs::read_to_string(saved.join("Proofs/Accepted/p001.lean"))?,
            "Proofs/Accepted/p001.lean"
        );
        assert_eq!(fs::read_dir(&saved)?.count(), 5);
        let evidence = unpack(&output.path().join("evidence.tar.gz"))?;
        assert_eq!(
            fs::read_to_string(evidence.path().join("run/trace.jsonl"))?,
            "{}\n"
        );
        assert!(evidence.path().join("input/p001.tex").is_file());
        Ok(())
    }
}
