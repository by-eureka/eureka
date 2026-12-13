use super::*;
use harness::responses;
#[allow(dead_code)]
#[path = "model_fixture.rs"]
mod model_fixture;
use model_fixture::{Model, Reply, message};

fn options(path: &Path) -> Batch {
    Batch::parse_from([
        "latex",
        "--input",
        "problems",
        "--run",
        path.to_str().unwrap(),
        "--rounds",
        "1",
    ])
}

#[test]
fn settings_and_clock_survive_resume() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut opts = options(tmp.path());
    opts.seconds = 50;
    assert_eq!(opts.remaining(&[], 100)?.as_secs(), 50);
    assert_eq!(opts.remaining(&[], 129)?.as_secs(), 21);
    assert!(opts.remaining(&[], 99).is_err());
    assert!(opts.remaining(&[], 150).is_err());
    opts.model = "other".into();
    assert!(opts.remaining(&[], 120).is_err());
    for bad in ["...tex", "..tex", ".hidden.tex"] {
        let path = tmp.path().join(bad);
        fs::write(&path, "")?;
        assert!(safe_stem(&path).is_err());
    }
    let link = tmp.path().join("link.tex");
    std::os::unix::fs::symlink(tmp.path().join("batch.json"), &link)?;
    assert!(safe_stem(&link).is_err());
    Ok(())
}

#[test]
fn local_bandit_uses_fresh_evidence() {
    use Action::*;
    let mut bandit = Bandit::default();
    bandit.record(Explore, 0.);
    assert_eq!(bandit.next(false, false, false), Explore);
    assert_eq!(bandit.next(true, true, false), Repair);
    assert_eq!(bandit.next(true, true, true), Transfer);
    bandit.record(Transfer, 0.25);
    assert_eq!(bandit.next(true, true, true), Repair);
    bandit.record(Repair, 1.);
    assert_eq!(bandit.next(true, true, true), Repair);
    for _ in 0..4 {
        bandit.record(Repair, 0.);
    }
    assert_ne!(bandit.next(true, true, true), Repair);
}

#[test]
fn fences_and_incomplete_answers_fail_closed() {
    let fence = char::from(96).to_string().repeat(3);
    assert_eq!(
        normalize(&format!("Draft\n{fence}latex\n{BLANK}{fence}")),
        BLANK.trim()
    );
    assert!(normalize(&format!("GAP\n{BLANK}")).starts_with("GAP"));
    assert!(normalize(&format!("{BLANK}Incomplete!")).ends_with("Incomplete!"));
    let mut record = Record {
        request: String::new(),
        sha256: String::new(),
        text: "ACCEPT".into(),
        usage: Usage::default(),
        seconds: 1.,
        incomplete: Some("length".into()),
    };
    assert_eq!(record.verdict(), "REJECT");
    record.incomplete = None;
    record.text = "**Final verdict:** ACCEPT".into();
    assert_eq!(record.verdict(), "ACCEPT");
    for (line, expected) in [
        ("**Verdict:** ACCEPT", "ACCEPT"),
        ("Verdict: ACCEPT.", "ACCEPT"),
        ("Verdict: **REPAIR**.", "REPAIR"),
        ("Do not ACCEPT.", "REJECT"),
        ("Verdict: ACCEPT if repaired", "REJECT"),
        ("Verdict: REJECT or ACCEPT", "REJECT"),
    ] {
        record.text = format!("Checked.\n{line}");
        assert_eq!(record.verdict(), expected);
    }
    record.text = "Do not ACCEPT".into();
    assert_eq!(record.verdict(), "REJECT");
    record.incomplete = Some("length".into());
    record.text = BLANK.trim().into();
    assert!(!record.document());
    record.incomplete = None;
    assert!(record.document());
    record.text.push_str(BLANK.trim());
    assert!(!record.document());
}

const PAPER: &str = "\\documentclass{article}\n\\begin{document}\nProof.\\end{document}";

async fn run(tmp: &Path, model: &Model, opts: &Batch, source: &str) -> Result<Value> {
    let session = Session {
        slots: Semaphore::new(1),
        client: model.client.clone(),
        fast: model.client.clone(),
    };
    let problem = Problem {
        session: &session,
        opts,
        dir: tmp.into(),
        source: source.to_string(),
        notes: String::new(),
        previous: opts.polish.as_ref().map(|_| PAPER.to_owned()),
        trace: Trace::open(&tmp.join("trace.jsonl"))?,
        signal: watch::channel(()).0,
    };
    tokio::time::timeout(Duration::from_secs(5), problem.solve()).await??;
    Ok(serde_json::from_slice(&fs::read(tmp.join("report.json"))?)?)
}

#[tokio::test]
async fn independent_authors_review_both_peers_and_replay() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let model = Model::new(
        (0..9)
            .map(|_| {
                Reply::ForRequest(|request| {
                    let review = request.to_string().contains("<submission>");
                    vec![message(if review { "Checked.\nACCEPT" } else { PAPER })]
                })
            })
            .collect(),
        false,
    )
    .await;
    let opts = options(dir);
    let report = run(dir, &model, &opts, "Input").await?;
    assert_eq!(report["status"], "peer_supported");
    assert_eq!(report["lanes"].as_array().unwrap().len(), 3);
    assert_eq!(fs::read_to_string(dir.join("candidate.tex"))?, PAPER);
    assert_eq!(run(dir, &model, &opts, "Input").await?, report);
    assert!(run(dir, &model, &opts, "Changed input").await.is_err());
    let path = dir.join("r0-draft-0-attempt.json");
    let mut entry: Value = serde_json::from_slice(&fs::read(&path)?)?;
    entry["text"] = json!("different");
    checkpoint(&path, &entry)?;
    assert!(run(dir, &model, &opts, "Input").await.is_err());
    let requests = model.finish().await;
    let (reviews, authors): (Vec<_>, Vec<_>) = requests
        .iter()
        .partition(|r| r.to_string().contains("<submission>"));
    assert_eq!((authors.len(), reviews.len()), (3, 6));
    assert!(authors.iter().all(|r| !r.to_string().contains("Proof.")));
    assert!(reviews.iter().all(|r| r.to_string().contains("Proof.")));
    Ok(())
}

#[tokio::test]
async fn incomplete_attempts_retry_then_skip_paid_reviews() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let replies = (0..3)
        .map(|_| {
            Reply::Terminal(
                "response.incomplete",
                vec![],
                json!({"incomplete_details":{"reason":"max_output_tokens"}}),
            )
        })
        .chain((0..3).map(|_| Reply::Items(vec![message("GAP no proof")])))
        .collect();
    let model = Model::new(replies, false).await;
    let report = run(dir, &model, &options(dir), "Question").await?;
    assert_eq!(report["status"], "abstain");
    assert_eq!(fs::read_to_string(dir.join("candidate.tex"))?, BLANK);
    let requests = model.finish().await;
    assert_eq!(requests.len(), 6);
    assert!(
        requests
            .iter()
            .all(|r| !r.to_string().contains("<submission>"))
    );
    Ok(())
}

#[tokio::test]
async fn a_single_objection_blocks_an_answer_and_triggers_revision() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let mut opts = options(dir);
    opts.rounds = 2;
    let model = Model::new(
        (0..18)
            .map(|_| {
                Reply::ForRequest(|request| {
                    let text = request.to_string();
                    vec![message(if !text.contains("<submission>") {
                        PAPER
                    } else if text.contains("strongest counterexample") {
                        "Missing case.\nREPAIR"
                    } else {
                        "ACCEPT"
                    })]
                })
            })
            .collect(),
        false,
    )
    .await;
    let report = run(dir, &model, &opts, "Question").await?;
    assert_eq!(report["status"], "abstain");
    assert_eq!(report["lanes"][0][1]["action"], "Repair");
    assert_eq!(report["lanes"][1][1]["action"], "Transfer");
    assert!(
        model
            .finish()
            .await
            .iter()
            .any(|r| r.to_string().contains("<earlier>"))
    );
    Ok(())
}

#[test]
fn line_edits_apply_to_one_snapshot_or_none() {
    let old = "p\nq\nr\ns";
    assert_eq!(
        edited(old, "@@ 1 2\na\n@@ END\n@@ 4 4\nb\nc\n@@ END").unwrap(),
        "a\nr\nb\nc"
    );
    for invalid in [
        "@@ 0 1\nx\n@@ END",
        "@@ 1 5\nx\n@@ END",
        "@@ 1 2\nx",
        "@@ 1 2\na\n@@ END\n@@ 2 3\nb\n@@ END",
        "KEEP",
        "@@ 2 1\n@@ END",
    ] {
        assert!(edited(old, invalid).is_none());
    }
    assert!(edited(old, &format!("@@ 1 1\n{}\n@@ END", "a".repeat(1801))).is_none());
}

#[tokio::test]
async fn local_repair_requires_two_reviews_of_the_new_text() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let mut opts = options(dir);
    opts.polish = Some(dir.into());
    let model = Model::new(
        (0..9)
            .map(|_| {
                Reply::ForRequest(|request| {
                    let text = request.to_string();
                    vec![message(if text.contains("<submission>") {
                        assert!(text.contains("Fixed."));
                        "ACCEPT"
                    } else {
                        assert!(text.contains("3|Proof."));
                        "@@ 3 3\nFixed.\\end{document}\n@@ END"
                    })]
                })
            })
            .collect(),
        false,
    )
    .await;
    let report = run(dir, &model, &opts, "Question").await?;
    assert_eq!(report["selected"]["action"], "Repair");
    assert_eq!(
        fs::read_to_string(dir.join("candidate.tex"))?,
        PAPER.replace("Proof.", "Fixed.")
    );
    assert_eq!(model.finish().await.len(), 9);
    Ok(())
}

#[test]
fn recover_an_off_by_one_display_or_list_only_with_context() {
    let old = "Line\n\\[\npoint\n=\n+f(x)\n\\]\nAfter";
    let patch = "@@ 3 3\n\\[\npoint\n=\n-f(x)\n\\]\n@@ END";
    assert_eq!(edited(old, patch).unwrap(), old.replace("+f", "-f"));
    assert!(edited(old, &patch.replace("point", "ghost")).is_none());
    let patch = "@@ 3 7\n\\[\npoint\n=\n-f(x)\n\\]\nCorrected\n@@ END";
    assert_eq!(
        edited(old, patch).unwrap(),
        old.replace("+f", "-f").replace("After", "Corrected")
    );
    assert!(edited(old, &format!("@@ 1 2\nstart\n@@ END\n{patch}")).is_none());
    let old = "\\begin{enumerate}\n\\item a\n\\item b\n\\[\npoint\n\\]\n\\end{enumerate}";
    let patch = "@@ 1 5\n\\item A\n\\item b\n\\[\npoint\n\\]\n@@ END";
    assert_eq!(edited(old, patch).unwrap(), old.replace("item a", "item A"));
    assert!(edited(old, &patch.replace("point", "wrong")).is_none());
}
