//! Copy just the supplied statements into a private, reproducible Git revision.
//! All later reads use the ordinary campaign Git object reader.
use anyhow::{Context, Result, ensure};
use harness::{campaign::plan, proof_files::MAX_FILE};
use std::{env, fs, path::Path, process::Command};
use worktrees::{RelPath, read_beneath};

pub(super) struct Inputs {
    pub revision: String,
    pub names: Vec<String>,
}

impl Inputs {
    pub fn capture(input: &Path, repo: &Path) -> Result<Self> {
        let meta = input.symlink_metadata()?;
        let mut paths = if meta.is_dir() {
            fs::read_dir(input)?
                .map(|entry| entry.map(|e| e.path()))
                .collect::<Result<Vec<_>, _>>()?
        } else {
            vec![input.to_owned()]
        };
        paths.retain(|p| p.extension().is_some_and(|ext| ext == "tex"));
        ensure!(!paths.is_empty(), "expected at least one .tex problem");
        paths.sort();

        let stage = tempfile::tempdir_in(repo.parent().context("missing run directory")?)?;
        let mut names = Vec::new();
        for path in paths {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .context("expected UTF-8 filename")?;
            ensure!(
                !name.chars().any(char::is_control),
                "control character in filename"
            );
            let dir = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let bytes = read_beneath(dir, &RelPath::new(name)?, MAX_FILE)?;
            let text =
                std::str::from_utf8(&bytes).with_context(|| format!("{name} is not UTF-8"))?;
            ensure!(
                !text.trim().is_empty() && !text.contains('\0'),
                "empty or binary problem {name}"
            );
            fs::write(stage.path().join(name), bytes)?;
            names.push(name.to_owned());
        }

        // Disable inherited filters, signing, hooks and index overrides. No
        // operator checkout, reference answers or credentials enter this tree.
        let git = |args: &[&str]| -> Result<()> {
            let out = Command::new("git")
                .env_clear()
                .env("PATH", env::var_os("PATH").context("missing PATH")?)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z")
                .env("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z")
                .current_dir(stage.path())
                .args([
                    "-c",
                    "user.name=Eureka",
                    "-c",
                    "user.email=inputs@localhost",
                ])
                .args(args)
                .output()?;
            ensure!(
                out.status.success(),
                "pin inputs: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            Ok(())
        };
        git(&[
            "init",
            "-q",
            "--template=",
            "--object-format=sha1",
            "-b",
            "inputs",
        ])?;
        git(&["add", "-f", "--all", "--", "."])?;
        git(&["commit", "-qm", "Pin problem statements"])?;
        let head = |dir: &Path| -> Result<String> {
            Ok(String::from_utf8(plan::git(dir, &["rev-parse", "HEAD"])?)?
                .trim()
                .to_owned())
        };
        let revision = head(stage.path())?;
        if repo.try_exists()? {
            ensure!(
                head(repo)? == revision,
                "inputs changed, use a new run directory"
            );
        } else {
            fs::rename(stage.path(), repo)?;
        }
        Ok(Self { revision, names })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_inputs_are_pinned_and_resuming_cannot_rebind_them() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let input = dir.path().join("problems");
        let repo = dir.path().join("source");
        fs::create_dir(&input)?;
        fs::write(input.join("z.tex"), "one\n")?;
        fs::write(input.join("a question.tex"), "two\n")?;
        fs::write(input.join("solution.lean"), "excluded")?;
        let pinned = Inputs::capture(&input, &repo)?;
        assert_eq!(pinned.names, ["a question.tex", "z.tex"]);
        assert_eq!(
            plan::git(&repo, &["ls-tree", "--name-only", "HEAD"])?,
            b"a question.tex\nz.tex\n"
        );
        assert_eq!(Inputs::capture(&input, &repo)?.revision, pinned.revision);
        fs::write(input.join("z.tex"), "changed")?;
        assert!(Inputs::capture(&input, &repo).is_err());
        assert_eq!(plan::git(&repo, &["show", "HEAD:z.tex"])?, b"one\n");
        Ok(())
    }

    #[test]
    fn reject_missing_empty_binary_and_linked_problems() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let repo = dir.path().join("source");
        assert!(Inputs::capture(dir.path(), &repo).is_err());
        let input = dir.path().join("one.tex");
        for body in [b"  ".as_slice(), b"a\0b", &[0xff]] {
            fs::write(&input, body)?;
            assert!(Inputs::capture(&input, &repo).is_err());
        }
        fs::write(&input, b"ok")?;
        std::os::unix::fs::symlink(&input, dir.path().join("alias.tex"))?;
        assert!(Inputs::capture(dir.path(), &repo).is_err());
        assert_eq!(Inputs::capture(&input, &repo)?.names, ["one.tex"]);
        Ok(())
    }
}
