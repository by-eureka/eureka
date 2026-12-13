//! Seed an editable plan from a subtree without building or checking out its code.
use super::plan::{Plan, Source, Task, git};
use anyhow::{Context, Result};
use clap::Parser;
use std::{
    io::Write,
    path::{Path, PathBuf},
};

/// Generate independent source-reading tasks from a Git subtree.
#[derive(Parser)]
pub struct Inventory {
    #[arg(long)]
    repo: PathBuf,
    /// Git revision to resolve and pin in the output.
    #[arg(long)]
    revision: String,
    /// Repository-relative subtree. Omit for the whole repository.
    #[arg(long)]
    prefix: Option<String>,
    /// File extension, without a dot. Repeat to include several languages.
    #[arg(long, required = true)]
    extension: Vec<String>,
    /// Destination for a new JSON plan.
    #[arg(long)]
    output: PathBuf,
}

impl Inventory {
    pub fn write(self) -> Result<()> {
        let rev = git(
            &self.repo,
            &[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{}^{{commit}}", self.revision),
            ],
        )?;
        let revision = String::from_utf8(rev)?.trim().to_string();
        let mut args = vec!["ls-tree", "-rlz", "--full-tree", &revision, "--"];
        if let Some(prefix) = &self.prefix {
            worktrees::RelPath::new(prefix)?;
            args.push(prefix);
        }
        let mut tasks = Vec::new();
        for entry in git(&self.repo, &args)?
            .split(|&b| b == 0)
            .filter(|x| !x.is_empty())
        {
            let (meta, path) = std::str::from_utf8(entry)?
                .split_once('\t')
                .context("malformed ls-tree entry")?;
            let fields: Vec<_> = meta.split_whitespace().collect();
            if !matches!(fields.first(), Some(&"100644" | &"100755")) {
                continue;
            }
            let extension = Path::new(path).extension().and_then(|x| x.to_str());
            if !self.extension.iter().any(|s| Some(s.as_str()) == extension) {
                continue;
            }
            let size: u64 = fields.last().context("missing blob size")?.parse()?;
            if size == 0 || size > harness::proof_files::MAX_FILE {
                eprintln!("skipping {path} ({size} bytes)");
                continue;
            }
            tasks.push(Task {
                id: format!("file-{:05}", tasks.len()+1),
                goal: format!("Formalize a consequential correctness property of {path}. Give the source lines, assumptions and any counterexample or unresolved obligation."),
                sources: vec![Source {path: path.to_owned(), lines: None}],
                statement: String::new(),
                assumptions: vec![],
                exclusions: vec![],
                related: vec![],
                observations: vec![],
                claims: vec![],
                supporting: vec![],
                statements: vec![],
                depends_on: vec![],
                imports: vec![],
                contract: None,
            });
        }
        let plan = Plan {
            revision,
            tasks,
            coverage: vec![],
            profile: Default::default(),
        };
        plan.validate()?;
        let mut file = tempfile::NamedTempFile::new_in(
            self.output
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )?;
        serde_json::to_writer_pretty(&mut file, &plan)?;
        file.write_all(b"\n")?;
        file.persist_noclobber(&self.output)?;
        println!("{} tasks in {}", plan.tasks.len(), self.output.display());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    #[tokio::test]
    async fn planning_and_source_ranges_use_the_commit_even_if_the_checkout_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();
        let git = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .arg("-C")
                    .arg(repo)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success()
            );
        };
        git(&["init", "-q"]);
        fs::create_dir(repo.join("lib")).unwrap();
        fs::write(repo.join("lib/example.c"), "old first\nold second\n").unwrap();
        fs::write(repo.join("lib/config"), "unrelated").unwrap();
        std::os::unix::fs::symlink("config", repo.join("lib/link.c")).unwrap();
        git(&["add", "lib"]);
        git(&[
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@example.org",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "fixture",
        ]);
        fs::write(repo.join("lib/example.c"), "locally edited\n").unwrap();
        let output = repo.join("plan.json");
        let make = || {
            crate::dispatch(crate::command().try_get_matches_from([
                "harness",
                "swarm",
                "plan",
                "--repo",
                repo.to_str().unwrap(),
                "--revision",
                "HEAD",
                "--prefix",
                "lib",
                "--extension",
                "c",
                "--output",
                output.to_str().unwrap(),
            ]))
        };
        assert_eq!(make().await.unwrap(), std::process::ExitCode::SUCCESS);
        assert!(make().await.is_err());
        let (mut plan, _) = Plan::load(&output, repo).unwrap();
        assert_eq!(plan.tasks.len(), 1);
        let s = &mut plan.tasks[0].sources[0];
        s.lines = Some([2, 2]);
        let (text, _) = s.excerpt(repo, &plan.revision).unwrap();
        assert!(text.contains("2  old second") && !text.contains("old first"));
        s.lines = Some([2, 3]);
        assert!(s.excerpt(repo, &plan.revision).is_err());
    }
}
