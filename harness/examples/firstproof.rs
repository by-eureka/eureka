//! Reproduce the public practice statements without pulling reference answers.
use anyhow::{Context, Result, ensure};
use clap::Parser;
use futures::{StreamExt, TryStreamExt, stream};
use harness::campaign::plan::digest;
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Parser)]
struct Args {
    /// New directory for the pinned source files, manifest and bench/*.tex.
    output: PathBuf,
    /// Read a previous snapshot instead of downloading. Hashes are still checked.
    #[arg(long)]
    offline: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Source {
    url: String,
    sha256: String,
}

#[derive(Deserialize)]
struct Batch {
    problems: Vec<Problem>,
}

#[derive(Deserialize)]
struct Problem {
    id: String,
    latex: String,
}

// Only for the exact article pinned in sources.json. Its outer list contains
// questions, but the itemized requirements inside a question belong to it.
fn first_batch(article: &str) -> Result<Vec<String>> {
    let questions = article
        .split_once(r"\section{The questions}")
        .and_then(|(_, section)| section.split_once(r"\begin{enumerate}"))
        .and_then(|(_, list)| list.split_once(r"\end{enumerate}"))
        .context("missing question list")?
        .0;
    let mut items = Vec::<String>::new();
    let mut depth = 0i32;
    for mut line in questions.split_inclusive('\n') {
        if depth == 0
            && let Some(body) = line.trim_start().strip_prefix(r"\item")
            && !body.starts_with(char::is_alphabetic)
        {
            items.push(String::new());
            line = body;
        }
        depth += line.matches(r"\begin{itemize}").count() as i32;
        depth -= line.matches(r"\end{itemize}").count() as i32;
        ensure!(depth >= 0, "unmatched itemize");
        if let Some(item) = items.last_mut() {
            item.push_str(line);
        }
    }
    ensure!(
        depth == 0 && items.len() == 10,
        "unexpected batch 1 structure"
    );
    Ok(items.iter().map(|s| format!("{}\n", s.trim())).collect())
}

fn second_batch(bytes: &[u8]) -> Result<Vec<String>> {
    let batch: Batch = serde_json::from_slice(bytes)?;
    ensure!(
        batch.problems.len() == 10,
        "expected ten batch 2 statements"
    );
    batch
        .problems
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            ensure!(
                p.id == format!("prob-{:03}", i + 1),
                "unexpected question {}",
                p.id
            );
            Ok(p.latex)
        })
        .collect()
}

async fn fetch(
    client: &reqwest::Client,
    offline: Option<&Path>,
    root: &Path,
    path: &str,
    source: &Source,
) -> Result<()> {
    let bytes = match offline {
        Some(dir) => fs::read(dir.join(path)).with_context(|| format!("read {path}"))?,
        None => client
            .get(&source.url)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?
            .to_vec(),
    };
    ensure!(
        digest(&bytes) == source.sha256,
        "source digest mismatch for {path}"
    );
    fs::write(root.join(path), bytes)?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let Args { output, offline } = Args::parse();
    ensure!(!output.try_exists()?, "{} already exists", output.display());
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let staging = tempfile::tempdir_in(parent)?;
    let root = staging.path();
    fs::create_dir(root.join("bench"))?;
    fs::create_dir(root.join("sources"))?;

    let pins: BTreeMap<String, Source> =
        serde_json::from_str(include_str!("firstproof/sources.json"))?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()?;
    stream::iter(&pins)
        .map(|(path, source)| fetch(&client, offline.as_deref(), root, path, source))
        .buffer_unordered(5)
        .try_collect::<Vec<_>>()
        .await?;

    let first = first_batch(&fs::read_to_string(root.join("sources/b1.tex"))?)?;
    let second = second_batch(&fs::read(root.join("sources/b2input.json"))?)?;
    for (batch, items) in [(1, first), (2, second)] {
        for (i, text) in items.into_iter().enumerate() {
            fs::write(root.join(format!("bench/b{batch}-{:02}.tex", i + 1)), text)?;
        }
    }
    let mut manifest = BTreeMap::new();
    for batch in 1..=3 {
        for i in 1..=10 {
            let id = format!("b{batch}-{i:02}");
            let path = format!("bench/{id}.tex");
            let (key, extraction) = match batch {
                1 => ("sources/b1.tex", "enumerate item without shared preamble"),
                2 => ("sources/b2input.json", "latex field"),
                _ => (path.as_str(), "verbatim"),
            };
            let text = fs::read_to_string(root.join(path.as_str()))?;
            ensure!(!text.trim().is_empty(), "empty question {id}");
            manifest.insert(
                id,
                json!({
                    "sha256": digest(text.as_bytes()),
                    "source": pins.get(key).context("missing source pin")?.url,
                    "license": "https://creativecommons.org/licenses/by-sa/4.0/",
                    "credit": format!("First Proof batch {batch} and the contributing authors"),
                    "extraction": extraction,
                }),
            );
        }
    }
    fs::write(
        root.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    fs::create_dir(&output)?;
    fs::rename(staging.path(), &output)?;
    println!(
        "{} questions in {}",
        manifest.len(),
        output.join("bench").display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn offline_sources_must_match_before_publication() -> Result<()> {
        let source = tempfile::tempdir()?;
        let staging = tempfile::tempdir()?;
        let client = reqwest::Client::new();
        let pin = Source {
            url: String::new(),
            sha256: digest(b"question"),
        };
        let read = || fetch(&client, Some(source.path()), staging.path(), "test", &pin);
        assert!(read().await.is_err());
        fs::write(source.path().join("test"), "altered")?;
        assert!(read().await.is_err());
        assert!(!staging.path().join("test").exists());
        fs::write(source.path().join("test"), "question")?;
        read().await?;
        assert_eq!(fs::read(staging.path().join("test"))?, b"question");
        Ok(())
    }

    #[test]
    fn second_batch_requires_all_ten_ids_in_order() -> Result<()> {
        let mut items = (1..=10)
            .map(|i| json!({"id":format!("prob-{i:03}"), "latex":format!("Q{i}")}))
            .collect::<Vec<_>>();
        let extract = |items: &[serde_json::Value]| {
            second_batch(&serde_json::to_vec(&json!({"problems":items})).unwrap())
        };
        assert_eq!(extract(&items)?[9], "Q10");
        assert!(extract(&items[..9]).is_err());
        items.swap(3, 4);
        assert!(extract(&items).is_err());
        Ok(())
    }

    #[test]
    fn nested_lists_stay_with_the_question() -> Result<()> {
        let mut article = String::from("\\section{The questions}\n\\begin{enumerate}\n");
        for _ in 0..10 {
            article.push_str("\\item Question\n\\begin{itemize}\n\\item part\n\\end{itemize}\n");
        }
        article.push_str("\\end{enumerate}\n");
        for q in first_batch(&article)? {
            assert_eq!(
                q,
                "Question\n\\begin{itemize}\n\\item part\n\\end{itemize}\n"
            );
        }
        assert!(first_batch(&article.replace(r"\end{itemize}", "")).is_err());
        Ok(())
    }
}
