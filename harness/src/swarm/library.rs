//! Build a searchable catalogue from committed Lean sources. Signatures are
//! excerpts for discovery, never imports. The indexed libraries can use
//! different toolchains and no code from them needs to run.
use anyhow::{Context, Result, ensure};
use clap::Parser;
use harness::campaign::plan::git;
use rusqlite::{Connection, Statement, params};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// Index Lean declarations at HEAD in one or more local Git subtrees.
#[derive(Parser)]
pub struct Index {
    /// Directory such as mathlib/Mathlib. Repeat for additional libraries.
    #[arg(long, required = true)]
    source: Vec<PathBuf>,
    /// Omit files mentioning a term in their path or contents. Ignores punctuation and case.
    #[arg(long)]
    exclude: Vec<String>,
    /// New SQLite file to use as library_index in the mathematical planner.
    #[arg(long)]
    output: PathBuf,
}

impl Index {
    pub fn write(self) -> Result<()> {
        let exclude: Vec<_> = self.exclude.iter().map(|s| normalized(s)).collect();
        ensure!(exclude.iter().all(|s| !s.is_empty()), "empty exclusion");
        let parent = self
            .output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let file = tempfile::NamedTempFile::new_in(parent)?;
        ensure!(!self.output.try_exists()?, "index already exists");
        let mut db = Connection::open(file.path())?;
        let tx = db.transaction()?;
        tx.execute_batch(
            "CREATE TABLE versions(name TEXT PRIMARY KEY, revision TEXT NOT NULL);
             CREATE VIRTUAL TABLE library USING fts5(topic, name, signature, location UNINDEXED,
                 tokenize='porter unicode61');",
        )?;
        for root in self.source {
            let root = root.canonicalize()?;
            let name = root
                .file_name()
                .and_then(|s| s.to_str())
                .context("invalid library name")?;
            let repo = root.parent().context("missing library parent")?;
            let rev = String::from_utf8(git(repo, &["rev-parse", "--verify", "HEAD^{commit}"])?)?;
            let rev = rev.trim();
            tx.execute("INSERT INTO versions VALUES (?,?)", params![name, rev])?;
            let mut insert = tx.prepare("INSERT INTO library VALUES (?,?,?,?)")?;
            let mut count = 0;
            blobs(repo, rev, name, |path, text| {
                if !exclude.is_empty() {
                    let path = normalized(path);
                    let body = normalized(text);
                    if exclude.iter().any(|s| path.contains(s) || body.contains(s)) {
                        return Ok(());
                    }
                }
                count += declarations(&mut insert, path, text)?;
                Ok(())
            })?;
            ensure!(count > 0, "no declarations in {name} at {rev}");
            println!("{name} {rev} {count} declarations");
        }
        tx.commit()?;
        db.close().map_err(|(_, e)| e)?;
        file.persist_noclobber(self.output)?;
        Ok(())
    }
}

fn normalized(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Batch reads keep the number of Git processes independent of the library
/// size. Only ordinary files get a blob request. Git never resolves symlinks.
fn blobs(
    repo: &Path,
    revision: &str,
    name: &str,
    mut visit: impl FnMut(&str, &str) -> Result<()>,
) -> Result<()> {
    let entries = git(repo, &["ls-tree", "-rz", revision, "--", name])?;
    let mut child = Command::new("git")
        .arg("--no-replace-objects")
        .arg("-C")
        .arg(repo)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stream = || -> Result<()> {
        let mut requests = child.stdin.take().context("missing git input")?;
        let mut reader = BufReader::new(child.stdout.take().context("missing git output")?);
        let mut header = String::new();
        let mut contents = String::new();
        for entry in entries.split(|b| *b == 0).filter(|s| s.ends_with(b".lean")) {
            let (meta, path) = std::str::from_utf8(entry)?
                .split_once('\t')
                .context("malformed git entry")?;
            if !meta.starts_with("100") || path.split('/').any(|s| s.starts_with('.')) {
                continue;
            }
            let id = meta
                .split_whitespace()
                .nth(2)
                .context("missing object ID")?;
            writeln!(requests, "{id}")?;
            header.clear();
            reader.read_line(&mut header)?;
            let size: u64 = header
                .trim()
                .strip_prefix(&format!("{id} blob "))
                .context("unexpected git object")?
                .parse()?;
            ensure!(
                size <= harness::proof_files::MAX_FILE,
                "oversized source file {path}"
            );
            contents.clear();
            let read = reader.by_ref().take(size).read_to_string(&mut contents)?;
            let mut newline = [0];
            reader.read_exact(&mut newline)?;
            ensure!(
                read == size as usize && newline == *b"\n",
                "incomplete git object {id}"
            );
            visit(path, &contents)?;
        }
        Ok(())
    };
    let result = stream();
    ensure!(child.wait()?.success(), "git cat-file failed");
    result
}

/// Index both the original identifier in the signature and its individual
/// words, so IsAcyclic and a search for "acyclic" find the same declaration.
fn words(s: &str) -> String {
    let mut text = String::new();
    let mut lower = false;
    for c in s.chars() {
        if lower && c.is_uppercase() {
            text.push(' ');
        }
        text.push(if c.is_alphanumeric() { c } else { ' ' });
        lower = c.is_lowercase();
    }
    text
}

fn identifier(mut line: &str) -> Option<&str> {
    if line.starts_with("@[") {
        line = line.split_once(']')?.1;
    }
    let mut tokens = line.split_whitespace();
    let keyword = tokens.find(|w| !matches!(*w, "noncomputable" | "protected" | "public"))?;
    if !matches!(
        keyword,
        "theorem" | "lemma" | "def" | "abbrev" | "structure" | "class"
    ) {
        return None;
    }
    tokens
        .next()?
        .split(['(', ':', '{', '['])
        .next()
        .filter(|s| !s.is_empty())
}

fn declarations(insert: &mut Statement<'_>, path: &str, text: &str) -> Result<usize> {
    let topic = words(path.trim_end_matches(".lean"));
    let mut count = 0;
    let mut lines = text.lines().enumerate();
    while let Some((n, line)) = lines.next() {
        let Some(name) = identifier(line) else {
            continue;
        };
        let mut signature = line.trim().to_owned();
        for (_, next) in lines.clone() {
            if signature.contains(":=")
                || signature.len() >= 640
                || next.trim().is_empty()
                || !next.starts_with(char::is_whitespace)
            {
                break;
            }
            signature.push(' ');
            signature.push_str(next.trim());
        }
        let signature: String = signature
            .split(":=")
            .next()
            .unwrap()
            .trim()
            .chars()
            .take(640)
            .collect();
        insert.execute(params![
            topic,
            words(name),
            signature,
            format!("{path}:{}", n + 1)
        ])?;
        count += 1;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use harness::agent::research::Library;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn only_committed_declaration_excerpts_from_the_selected_subtree_are_searchable() -> Result<()>
    {
        let dir = tempfile::tempdir()?;
        let repo = dir.path();
        let src = repo.join("Example");
        fs::create_dir_all(src.join(".cache"))?;
        let path = src.join("A.lean");
        fs::write(
            &path,
            "namespace A\n@[simp] theorem isAcyclic (x : Nat)\n    : x = x := by rfl\n\
             private lemma hidden : True := trivial\n\
             noncomputable def count : Nat := 7\nend A\n",
        )?;
        for name in ["First_Proof.lean", ".cache/Ghost.lean", "notes.md"] {
            fs::write(src.join(name), "theorem skip : True := trivial\n")?;
        }
        fs::write(src.join("Other.lean"), "-- 1st proof\ndef excluded := 0\n")?;
        fs::write(repo.join("Extra.lean"), "def outside := 1\n")?;
        symlink("../Extra.lean", src.join("link.lean"))?;
        git(repo, &["init", "-q", "--template="])?;
        git(repo, &["add", "-f", "."])?;
        git(
            repo,
            &[
                "-c",
                "user.name=library",
                "-c",
                "user.email=test@localhost",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                "library",
            ],
        )?;
        fs::write(path, "theorem edited : False := by sorry\n")?;
        let index = repo.join("search.db");
        let build = || {
            Index {
                source: vec![src.clone()],
                exclude: vec!["FirstProof".into(), "1st-proof".into()],
                output: index.clone(),
            }
            .write()
        };
        build()?;
        let db = Connection::open(&index)?;
        assert_eq!(
            db.query_row("SELECT count(*) FROM library", [], |row| row
                .get::<_, usize>(0))?,
            2
        );
        let (location, signature): (String, String) = db.query_row(
            "SELECT location,signature FROM library WHERE library MATCH 'acyclic'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!(location, "Example/A.lean:2");
        assert_eq!(signature, "@[simp] theorem isAcyclic (x : Nat) : x = x");
        let catalog = Library::open(index.clone())?;
        let revision = String::from_utf8(git(repo, &["rev-parse", "HEAD"])?)?;
        assert_eq!(catalog.versions()["Example"], revision.trim());
        assert!(build().is_err());
        Ok(())
    }
}
