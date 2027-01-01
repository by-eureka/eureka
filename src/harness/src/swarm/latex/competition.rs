//! First Proof owns the container lifetime and the two mounts. Run one ordinary
//! LaTeX batch and release each finished paper while its peers are still working.
use super::{
    Batch, Outcome, Writeup,
    writeup::{ABSTENTION, Document, MAX_PAGES},
};
use anyhow::{Context, Result, ensure};
use clap::Parser;
use harness::{campaign::plan::digest, responses::TokenLog};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

const MODEL: &str = "By-Eureka/DeepSeek-V4.1-Flash-Eureka-v1-Mixed";
const PROVIDER: &str = "https://firstproof.by-eureka.org/v1";
const KEY: &str = "/run/first-proof.key";
const HEARTBEAT: Duration = Duration::from_secs(60);

mod archive;
mod articles;
#[cfg(test)]
mod tests;

/// The CLI profile is fixed inside the image. A correction works on the saved
/// draft or proof graph. Never start an independent seed or replay a question.
fn profile(work: &Path, log: TokenLog, questions: usize) -> Result<Batch> {
    let input = work.join("input");
    let run = work.join("run");
    let edition = work.join("edition");
    let planner = work.join("planner.json");
    fs::write(
        &planner,
        serde_json::to_vec_pretty(&json!({
            "provider": "worker", "model": MODEL, "effort": "high",
            "max_sessions": 8, "max_turns": 42, "max_output_tokens": 131072,
            "library_index": "/opt/eureka/catalog.db", "lean_experiments": 18,
            "peer_questions": {"max_calls": 4, "max_turns": 24},
            "outline_review_turns": 32, "outline_review_effort": "high"
        }))?,
    )?;
    fn path(p: &Path) -> Result<&str> {
        p.to_str().context("invalid competition path")
    }
    // Size the shared pool once. Small preflights need fewer slots, and the
    // full batch can lend every free slot to a question still in progress.
    let jobs = (3 * questions).min(12).to_string();
    #[rustfmt::skip]
    let mut batch = Batch::try_parse_from([
        "latex", "--input", path(&input)?, "--run", path(&run)?, "--writeups", path(&edition)?,
        "--library", "tauceti", "--packages", "/project/.lake/packages", "--image", "local",
        "--wire-api", "chat", "--base-url", PROVIDER, "--api-key-file", KEY,
        "--model", MODEL, "--effort", "high", "--logprobs=false",
        "--math-planner", path(&planner)?, "--decompose", "48", "--review-lemmas",
        "--challenge-stalled", "--review-proof", "--max-turns", "400", "--max-output-tokens", "131072",
        "--rounds", "1000", "--seeds", "1", "--attempts", "8", "--seconds", "84600",
        "--jobs", &jobs, "--helper-budget", "0", "--memory-mib", "8192",
    ])?;
    batch.workers.runtime.tokens = Some(log);
    Ok(batch)
}

#[derive(Deserialize)]
struct Input {
    problems: Vec<Problem>,
}

#[derive(Deserialize)]
struct Problem {
    id: String,
    latex: String,
}

#[derive(Serialize)]
struct ResultEntry {
    id: String,
    source_sha256: String,
    status: &'static str,
    article_status: &'static str,
    #[serde(skip)]
    stop_article: CancellationToken,
    #[serde(skip_serializing_if = "Option::is_none")]
    correspondence: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    full_pdf_pages: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    full_pdf_route: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    paper: Option<Paper>,
}

#[derive(Serialize)]
struct Paper {
    pages: u32,
    tex_sha256: String,
    pdf_sha256: String,
    #[serde(flatten)]
    evidence: Evidence,
}

#[derive(Serialize)]
#[serde(tag = "route", rename_all = "snake_case")]
enum Evidence {
    Lean {
        proof_sha256: String,
        audit_sha256: String,
    },
    Informal,
}

/// Only these files leave the private work directory. The key in the progress
/// map is the first component of each model call's relative trace path.
pub(super) struct Submission {
    output: PathBuf,
    articles: PathBuf,
    results: Mutex<BTreeMap<String, ResultEntry>>,
    tokens: TokenLog,
}

impl Submission {
    pub(super) fn prepare(input: &[u8], work: &Path, output: &Path) -> Result<Self> {
        let Input { problems } = serde_json::from_slice(input).context("read Batch 4 input")?;
        ensure!(!problems.is_empty(), "empty problem set");
        ensure!(
            fs::read_dir(output)?.next().is_none(),
            "use an empty output mount"
        );
        // SCP skips hidden files. IDs only become filenames after validation.
        // Model-visible paths and Git arguments use opaque local names.
        let mut ids = BTreeSet::new();
        for Problem { id, latex } in &problems {
            ensure!(
                !id.trim().is_empty()
                    && !id.starts_with('.')
                    && id.len() <= 251
                    && !id.contains(['/', '\\'])
                    && !id.chars().any(char::is_control),
                "invalid problem id"
            );
            ensure!(ids.insert(id), "duplicate problem id");
            ensure!(
                !latex.trim().is_empty()
                    && !latex.contains('\0')
                    && latex.len() as u64 <= harness::proof_files::MAX_FILE,
                "empty, binary or oversized problem"
            );
        }
        let sources = work.join("input");
        fs::create_dir(&sources)?;
        let articles = work.join("run/articles");
        let mut entries = BTreeMap::new();
        for (i, Problem { id, latex }) in problems.into_iter().enumerate() {
            let name = format!("p{:03}", i + 1);
            let file = format!("{name}.tex");
            fs::write(sources.join(&file), &latex)?;
            let question = articles.join(&name).join("questions");
            harness::storage::create_private_dir(&question)?;
            fs::copy(sources.join(&file), question.join(&file))?;
            entries.insert(
                name,
                ResultEntry {
                    id,
                    source_sha256: digest(latex.as_bytes()),
                    status: "pending",
                    article_status: "pending",
                    stop_article: CancellationToken::new(),
                    correspondence: None,
                    full_pdf_pages: None,
                    full_pdf_route: None,
                    paper: None,
                },
            );
        }
        let tokens = TokenLog::create(
            &output.join("tokens.jsonl"),
            work.join("run"),
            // On a dedicated host, let article calls overlap all three Lean workers.
            match entries.len() {
                1 => 8,
                n => (3 * n).min(32),
            },
        )?;
        for entry in entries.values() {
            publish(
                &output.join(format!("{}.tex", entry.id)),
                ABSTENTION.as_bytes(),
            )?;
        }
        Ok(Self {
            output: output.to_owned(),
            articles,
            tokens,
            results: Mutex::new(entries),
        })
    }

    pub(super) fn keep_full(&self, task: &str, document: &Document) -> Result<()> {
        self.supplement(task, document, "lean")
    }

    fn supplement(&self, task: &str, document: &Document, route: &'static str) -> Result<()> {
        let mut results = self.results.lock().unwrap();
        let entry = results.get_mut(task).context("unknown question")?;
        ensure!(document.pages > MAX_PAGES, "unexpected full version");
        // A later shortening attempt must never replace the original.
        if entry.full_pdf_pages.is_none() {
            let full = self.output.join("full");
            fs::create_dir_all(&full)?;
            fs::set_permissions(&full, fs::Permissions::from_mode(0o755))?;
            publish(&full.join(format!("{}.pdf", entry.id)), &document.pdf)?;
            entry.full_pdf_pages = Some(document.pages);
            entry.full_pdf_route = Some(route);
        }
        drop(results);
        self.heartbeat("running")
    }

    // The same lock covers the priority check, both atomic replacements and
    // the digests. Only complete Lean write-ups take priority over articles.
    fn deliver(
        &self,
        entry: &mut ResultEntry,
        document: &Document,
        evidence: Evidence,
    ) -> Result<()> {
        ensure!(
            (1..=MAX_PAGES).contains(&document.pages),
            "invalid page count"
        );
        let tex = document.tex.as_bytes();
        let paper = Paper {
            pages: document.pages,
            tex_sha256: digest(tex),
            pdf_sha256: digest(&document.pdf),
            evidence,
        };
        publish(
            &self.output.join(format!("{}.pdf", entry.id)),
            &document.pdf,
        )?;
        publish(&self.output.join(format!("{}.tex", entry.id)), tex)?;
        entry.paper = Some(paper);
        Ok(())
    }

    fn article(&self, id: &str, document: &Document) -> Result<()> {
        if document.pages > MAX_PAGES {
            return self.supplement(id, document, "informal");
        }
        let mut results = self.results.lock().unwrap();
        let entry = results.get_mut(id).context("unknown question")?;
        if entry.status != "submitted" {
            self.deliver(entry, document, Evidence::Informal)?;
            entry.article_status = "accepted";
        }
        drop(results);
        self.heartbeat("running")
    }

    pub(super) fn record(&self, name: &str, outcome: &Outcome) -> Result<()> {
        let mut results = self.results.lock().unwrap();
        let entry = results
            .get_mut(name.trim_end_matches(".tex"))
            .context("unknown question")?;
        ensure!(entry.status == "pending", "question already completed");
        entry.status = match outcome {
            Outcome::Verified { .. } if entry.correspondence == Some("gap") => "correspondence_gap",
            Outcome::Verified {
                proof_review: Some(_),
                writeup: Some(Writeup::Draft { .. }),
                ..
            } if entry.correspondence != Some("cleared") => "correspondence_error",
            Outcome::Verified {
                proof_review: Some(_),
                sha256,
                audit,
                writeup:
                    Some(Writeup::Draft {
                        document,
                        tex_sha256,
                        ..
                    }),
                ..
            } => {
                // Publish exactly the bytes that compiled and passed both readers.
                let tex = document.tex.as_bytes();
                ensure!(
                    (1..=MAX_PAGES).contains(&document.pages) && &digest(tex) == tex_sha256,
                    "invalid reviewed document"
                );
                // A missing exposition step affects publication priority, not correspondence.
                let thin = self
                    .articles
                    .join(name.trim_end_matches(".tex"))
                    .join("lean")
                    .join(format!("{tex_sha256}.thin"))
                    .try_exists()?;
                if !thin || entry.paper.is_none() {
                    self.deliver(
                        entry,
                        document,
                        Evidence::Lean {
                            proof_sha256: sha256.clone(),
                            audit_sha256: digest(&fs::read(audit)?),
                        },
                    )?;
                }
                if thin {
                    "thin_writeup"
                } else {
                    entry.stop_article.cancel();
                    "submitted"
                }
            }
            Outcome::Verified { .. } if entry.full_pdf_route == Some("lean") => "full_pdf_only",
            Outcome::Verified { .. } => "abstained_after_proof",
            Outcome::ProofLimit { .. } => "proof_limit",
            Outcome::Untranslated { .. } => "untranslated",
            Outcome::Reviewed { .. } => "statement_unresolved",
            Outcome::Refuted { .. } => "refuted",
            Outcome::Unproved { .. } => "unproved",
            Outcome::Error { .. } => "error",
        };
        drop(results);
        self.heartbeat("running")
    }

    fn heartbeat(&self, status: &str) -> Result<()> {
        let counts = self.tokens.counts()?;
        let results = self.results.lock().unwrap();
        let progress = json!({
            "timestamp_utc": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            "status": status,
            "submitted": results.values().filter(|p| p.paper.is_some()).count(),
            "lean_backed": results.values().filter(|p| matches!(&p.paper, Some(Paper { evidence: Evidence::Lean { .. }, .. }))).count(),
            "informal_only": results.values().filter(|p| matches!(&p.paper, Some(Paper { evidence: Evidence::Informal, .. }))).count(),
            "calls": counts, "problems": *results
        });
        publish(
            &self.output.join("progress.json"),
            &serde_json::to_vec_pretty(&progress)?,
        )
    }

    async fn run(self: &Arc<Self>, mut batch: Batch, stop: CancellationToken) -> Result<()> {
        let mut heartbeat = tokio::time::interval(HEARTBEAT);
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        batch.submission = Some(self.clone());
        let client = batch.workers.runtime.model_client()?;
        let seconds = batch.seconds;
        let work = async {
            let (formal, articles) =
                tokio::join!(batch.run(stop.clone()), self.run_articles(&client, &stop));
            articles?;
            formal
        };
        tokio::pin!(work);
        let deadline = tokio::time::sleep(Duration::from_secs(seconds));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                result = &mut work => return result,
                _ = &mut deadline, if !stop.is_cancelled() => stop.cancel(),
                _ = heartbeat.tick() => {
                    self.heartbeat("running")?;
                    if let Some(code) = self.tokens.counts()?.rejected {
                        anyhow::bail!("model service rejected requests with HTTP {code}");
                    }
                },
                _ = stop.cancelled() => {
                    // The operator can stop a shorter preflight. Papers are durable
                    // already. Give active requests time to record partial counts.
                    return tokio::time::timeout(Duration::from_secs(5), &mut work).await.unwrap_or(Ok(()));
                },
            }
        }
    }
}

fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().context("missing output mount")?)?;
    file.write_all(bytes)?;
    file.as_file()
        .set_permissions(fs::Permissions::from_mode(0o644))?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

pub(in crate::swarm) async fn first_proof(stop: CancellationToken) -> Result<()> {
    ensure!(
        !fs::read_to_string(KEY)?.trim().is_empty(),
        "missing API_KEY"
    );
    let work = Path::new("/var/tmp/first-proof");
    fs::DirBuilder::new().mode(0o700).create(work)?;
    let input = fs::read("/data/input/input.json")?;
    let submission = Arc::new(Submission::prepare(
        &input,
        work,
        Path::new("/data/output"),
    )?);
    submission.heartbeat("starting")?;
    let questions = submission.results.lock().unwrap().len();
    let batch = profile(work, submission.tokens.clone(), questions)?;
    let result = submission.run(batch, stop.clone()).await.and_then(|()| {
        let counts = submission.tokens.counts()?;
        ensure!(
            counts.rejected.is_none(),
            "provider rejected credentials or quota"
        );
        ensure!(
            counts.completed > 0 || stop.is_cancelled(),
            "no model request completed"
        );
        Ok(())
    });
    let status = if result.is_err() {
        "failed"
    } else if stop.is_cancelled() {
        "stopped"
    } else {
        "finished"
    };
    submission.heartbeat(status)?;
    submission.archive(work, "evidence.tar.gz");
    result
}
