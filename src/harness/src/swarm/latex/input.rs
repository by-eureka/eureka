//! Pin each question and its optional reference note in a private Git revision.
//! All later reads use the ordinary campaign Git object reader.
use anyhow::{Context, Result, ensure};
use harness::{campaign::plan, proof_files::MAX_FILE};
use std::{collections::BTreeMap, env, fs, path::Path, process::Command};
use worktrees::{RelPath, read_beneath};

pub(super) struct Inputs {
    pub revision: String,
    /// Filename order fixes the task IDs. Notes stay separate from the question.
    pub questions: Questions,
}

fn copy_text(dir: &Path, name: &str, dest: &Path) -> Result<()> {
    let bytes = read_beneath(dir, &RelPath::new(name)?, MAX_FILE)?;
    let text = std::str::from_utf8(&bytes).with_context(|| format!("{name} is not UTF-8"))?;
    ensure!(
        !text.trim().is_empty() && !text.contains('\0'),
        "empty or binary input {name}"
    );
    fs::write(dest, bytes)?;
    Ok(())
}

type Questions = BTreeMap<String, Vec<plan::Source>>;

fn copy_questions(input: &Path, stage: &Path) -> Result<Questions> {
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

    let mut questions = BTreeMap::new();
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
        copy_text(dir, name, &stage.join(name))?;
        questions.insert(name.to_owned(), Vec::new());
    }
    Ok(questions)
}

fn copy_notes(dir: &Path, stage: &Path, questions: &mut Questions) -> Result<()> {
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "expected a reference directory"
    );
    let dest = stage.join("references");
    fs::create_dir(&dest)?;
    for entry in fs::read_dir(dir)? {
        let file = entry?.file_name();
        let Some(name) = file.to_str() else { continue };
        let Some(stem) = name.strip_suffix(".md") else {
            continue;
        };
        if let Some(notes) = questions.get_mut(&format!("{stem}.tex")) {
            copy_text(dir, name, &dest.join(name))?;
            notes.push(plan::Source {
                path: format!("references/{name}"),
                lines: None,
            });
        }
    }
    ensure!(
        questions.values().any(|notes| !notes.is_empty()),
        "no matching reference notes. For problem.tex provide problem.md"
    );
    Ok(())
}

fn commit(stage: &Path) -> Result<()> {
    // Disable inherited filters, signing, hooks and index overrides.
    let git = |args: &[&str]| -> Result<()> {
        let out = Command::new("git")
            .env_clear()
            .env("PATH", env::var_os("PATH").context("missing PATH")?)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z")
            .current_dir(stage)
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
    git(&["commit", "-qm", "Pin problem statements"])
}

impl Inputs {
    pub fn capture(input: &Path, references: Option<&Path>, repo: &Path) -> Result<Self> {
        let stage = tempfile::tempdir_in(repo.parent().context("missing run directory")?)?;
        let mut questions = copy_questions(input, stage.path())?;
        if let Some(dir) = references {
            copy_notes(dir, stage.path(), &mut questions)?;
        }
        commit(stage.path())?;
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
        Ok(Self {
            revision,
            questions,
        })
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
        let pinned = Inputs::capture(&input, None, &repo)?;
        assert_eq!(
            pinned
                .questions
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["a question.tex", "z.tex"]
        );
        assert_eq!(
            plan::git(&repo, &["ls-tree", "--name-only", "HEAD"])?,
            b"a question.tex\nz.tex\n"
        );
        assert_eq!(
            Inputs::capture(&input, None, &repo)?.revision,
            pinned.revision
        );
        fs::write(input.join("z.tex"), "changed")?;
        assert!(Inputs::capture(&input, None, &repo).is_err());
        assert_eq!(plan::git(&repo, &["show", "HEAD:z.tex"])?, b"one\n");
        Ok(())
    }

    #[test]
    fn reject_missing_empty_binary_and_linked_problems() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let repo = dir.path().join("source");
        assert!(Inputs::capture(dir.path(), None, &repo).is_err());
        let input = dir.path().join("one.tex");
        for body in [b"  ".as_slice(), b"a\0b", &[0xff]] {
            fs::write(&input, body)?;
            assert!(Inputs::capture(&input, None, &repo).is_err());
        }
        fs::write(&input, b"ok")?;
        std::os::unix::fs::symlink(&input, dir.path().join("alias.tex"))?;
        assert!(Inputs::capture(dir.path(), None, &repo).is_err());
        assert_eq!(
            Inputs::capture(&input, None, &repo)?
                .questions
                .into_keys()
                .collect::<Vec<_>>(),
            ["one.tex"]
        );
        Ok(())
    }

    #[test]
    fn only_explicit_matching_notes_enter_the_snapshot() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let input = tmp.path();
        let repo = input.join("source");
        let notes = input.join("notes");
        fs::create_dir(&notes)?;
        fs::write(input.join("a.tex"), "first question")?;
        fs::write(input.join("b.tex"), "second question")?;
        fs::write(notes.join("other.md"), "irrelevant")?;
        let capture = || Inputs::capture(input, Some(&notes), &repo);
        assert!(capture().is_err());
        let note = notes.join("b.md");
        std::os::unix::fs::symlink(notes.join("other.md"), &note)?;
        assert!(capture().is_err());
        fs::remove_file(&note)?;
        fs::write(&note, "definition")?;
        let pinned = capture()?;
        assert!(pinned.questions["a.tex"].is_empty());
        let reference = &pinned.questions["b.tex"][0];
        assert_eq!(reference.path, "references/b.md");
        assert!(
            reference
                .excerpt(&repo, &pinned.revision)?
                .0
                .contains("definition")
        );
        fs::write(notes.join("other.md"), "still irrelevant")?;
        assert_eq!(capture()?.revision, pinned.revision);
        assert!(Inputs::capture(input, None, &repo).is_err());
        fs::write(&note, "different definition")?;
        assert!(capture().is_err());
        Ok(())
    }
}
