use super::*;
use crate::swarm::latex::{ReviewFiles, writeup::Document};
use harness::{campaign::plan::Library, responses::Wire};
use serde_json::Value;

#[test]
fn one_flash_workflow_per_question() -> Result<()> {
    let work = tempfile::tempdir()?;
    let tokens = TokenLog::create(
        &work.path().join("tokens.jsonl"),
        work.path().join("run"),
        3,
    )?;
    let single = profile(work.path(), tokens.clone(), 1)?;
    assert_eq!(single.workers.jobs, 3);
    assert_eq!(single.slots(1).spare.available_permits(), 2);
    let batch = profile(work.path(), tokens, 10)?;
    for setup in [&single, &batch] {
        assert_eq!((setup.seeds, setup.rounds, setup.attempts), (1, 1000, 8));
        assert_eq!(setup.seconds, 23 * 3600 + 30 * 60);
    }
    assert!(batch.writeups.is_some() && batch.review_proof && !batch.review_only);
    assert!(batch.plan.is_none() && batch.references.is_none() && batch.decision.is_none());
    assert_eq!(batch.library, Library::TauCeti);
    assert_eq!(batch.slots(10).active, 10);
    let workers = &batch.workers;
    assert_eq!(workers.jobs, 12);
    assert_eq!(workers.helper_budget, 0);
    assert!(workers.proof_model.is_none() && workers.draft_model.is_none());
    assert!(workers.helper_model.is_none() && workers.retry_model.is_none());
    let client = workers.runtime.model_client()?;
    assert_eq!(client.config.wire, Wire::Chat);
    assert_eq!(client.config.model, MODEL);
    assert_eq!(client.config.base_url, PROVIDER);
    assert_eq!(client.config.effort, "high");
    assert!(client.tokens.is_some());
    assert!(
        workers
            .runtime
            .for_exploration()
            .model_client()?
            .tokens
            .is_some()
    );
    let planner = serde_json::to_value(batch.math_planner.unwrap())?;
    assert_eq!(planner["provider"], "worker");
    assert_eq!(planner["model"], MODEL);
    assert_eq!(planner["effort"], "high");
    assert_eq!(planner["outline_review_effort"], "high");
    assert!(planner["web_search"].is_null() && planner["deepseek_papers"].is_null());
    Ok(())
}

#[test]
fn invalid_ids_and_stale_results_fail_before_writing() -> Result<()> {
    let work = tempfile::tempdir()?;
    let output = tempfile::tempdir()?;
    let prepare = |id: &str| {
        let bytes = json!({"problems":[{"id":"first","latex":"A"},{"id":id,"latex":"B"}]});
        Submission::prepare(bytes.to_string().as_bytes(), work.path(), output.path())
    };
    for id in [
        "",
        "  ",
        "first",
        "/etc",
        "../other",
        ".hidden",
        r"x\y",
        "line\n",
        &"a".repeat(252),
    ] {
        assert!(prepare(id).is_err(), "{id:?}");
    }
    assert!(fs::read_dir(work.path())?.next().is_none());
    assert!(fs::read_dir(output.path())?.next().is_none());
    let stale = output.path().join("first.tex");
    fs::write(&stale, "earlier answer")?;
    assert!(prepare("new").is_err());
    assert_eq!(fs::read_to_string(stale)?, "earlier answer");
    Ok(())
}

#[test]
fn publish_only_the_reviewed_bytes_and_keep_unfinished_answers_blank() -> Result<()> {
    let work = tempfile::tempdir()?;
    let output = tempfile::tempdir()?;
    let question = "  $x \\in \\mathbb{R}$\r\n";
    let input = json!({"problems":[
        {"id":"Z.2", "latex":question},
        {"id":"prob-001", "latex":"second"},
        {"id":"preflight α", "latex":"third"}
    ]});
    let batch = Submission::prepare(input.to_string().as_bytes(), work.path(), output.path())?;
    assert_eq!(
        fs::read_to_string(work.path().join("input/p001.tex"))?,
        question
    );
    let answer = output.path().join("Z.2.tex");
    assert_eq!(fs::read_to_string(&answer)?, ABSTENTION);
    let audit = work.path().join("audit.json");
    fs::write(&audit, b"{}")?;
    let text = ABSTENTION.replace("No solution claimed.", "Reviewed document");
    // Exercise the typed delivery boundary only. Comparator acceptance and
    // the real typesetter have separate container tests.
    let verdict = |reviewed: bool, pages, tex_sha256| Outcome::Verified {
        review: ReviewFiles {
            decision: PathBuf::new(),
            translator_findings: None,
            strategy_findings: vec![],
        },
        proof_review: reviewed.then_some(PathBuf::new()),
        audit: audit.clone(),
        project: PathBuf::new(),
        candidate: PathBuf::new(),
        sha256: digest(b"proof"),
        writeup: Some(Writeup::Draft {
            review: PathBuf::new(),
            claims_review: PathBuf::new(),
            tex_sha256,
            pages,
            document: Document {
                tex: text.clone(),
                pages,
                pdf: b"typeset copy".to_vec(),
            },
        }),
    };
    let hash = digest(text.as_bytes());
    batch
        .results
        .lock()
        .unwrap()
        .get_mut("p001")
        .unwrap()
        .correspondence = Some("cleared");
    assert!(
        batch
            .record("p001.tex", &verdict(true, 21, hash.clone()))
            .is_err()
    );
    assert!(
        batch
            .record("p001.tex", &verdict(true, 2, digest(b"other")))
            .is_err()
    );
    assert_eq!(fs::read_to_string(&answer)?, ABSTENTION);
    let article = Document {
        tex: "Article".into(),
        pdf: b"article bytes".to_vec(),
        pages: 3,
    };
    batch.article("p001", &article)?;
    assert_eq!(fs::read_to_string(&answer)?, article.tex);
    let first: Value = serde_json::from_slice(&fs::read(output.path().join("progress.json"))?)?;
    assert_eq!(first["informal_only"], 1);
    assert_eq!(first["lean_backed"], 0);
    assert_eq!(first["problems"]["p001"]["paper"]["route"], "informal");
    assert!(
        first["problems"]["p001"]["paper"]
            .get("proof_sha256")
            .is_none()
    );
    batch.record("p001.tex", &verdict(true, 20, hash.clone()))?;
    assert!(
        batch.results.lock().unwrap()["p001"]
            .stop_article
            .is_cancelled()
    );
    batch.article("p001", &article)?;
    batch.record("p002.tex", &verdict(false, 1, hash))?;
    let failure = Outcome::Error {
        detail: "private".into(),
    };
    assert!(batch.record("p001.tex", &failure).is_err());
    assert_eq!(fs::read_to_string(answer)?, text);
    assert_eq!(fs::read(output.path().join("Z.2.pdf"))?, b"typeset copy");
    assert!(!output.path().join("prob-001.pdf").exists());
    assert_eq!(
        fs::read_to_string(output.path().join("prob-001.tex"))?,
        ABSTENTION
    );
    assert_eq!(
        fs::read_to_string(output.path().join("preflight α.tex"))?,
        ABSTENTION
    );
    let progress: Value = serde_json::from_slice(&fs::read(output.path().join("progress.json"))?)?;
    assert_eq!(progress["submitted"], 1);
    assert_eq!(progress["informal_only"], 0);
    assert_eq!(progress["lean_backed"], 1);
    assert_eq!(progress["problems"]["p001"]["paper"]["route"], "lean");
    assert_eq!(progress["problems"]["p001"]["paper"]["pages"], 20);
    assert_eq!(progress["problems"]["p003"]["status"], "pending");
    assert!(!progress.to_string().contains("private"));
    for entry in fs::read_dir(output.path())? {
        assert_eq!(entry?.metadata()?.permissions().mode() & 0o777, 0o644);
    }
    Ok(())
}

#[test]
fn a_thin_writeup_yields_to_an_accepted_article_in_either_order() -> Result<()> {
    for article_first in [true, false] {
        let work = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let input = br#"{"problems":[{"id":"A","latex":"first"}]}"#;
        let batch = Submission::prepare(input, work.path(), output.path())?;
        let plain = Document {
            tex: "full".into(),
            pages: 2,
            pdf: b"full pdf".to_vec(),
        };
        let hash = digest(b"brief");
        let folder = batch.articles.join("p001/lean");
        fs::create_dir_all(&folder)?;
        fs::write(folder.join(format!("{hash}.thin")), "case analysis missing")?;
        let audit = work.path().join("audit.json");
        fs::write(&audit, "{}")?;
        batch
            .results
            .lock()
            .unwrap()
            .get_mut("p001")
            .unwrap()
            .correspondence = Some("cleared");
        if article_first {
            batch.article("p001", &plain)?;
        }
        let outcome = Outcome::Verified {
            review: ReviewFiles {
                decision: PathBuf::new(),
                translator_findings: None,
                strategy_findings: vec![],
            },
            proof_review: Some(PathBuf::new()),
            audit,
            project: PathBuf::new(),
            candidate: PathBuf::new(),
            sha256: digest(b"proof"),
            writeup: Some(Writeup::Draft {
                review: PathBuf::new(),
                claims_review: PathBuf::new(),
                tex_sha256: hash,
                pages: 1,
                document: Document {
                    tex: "brief".into(),
                    pages: 1,
                    pdf: b"brief pdf".to_vec(),
                },
            }),
        };
        batch.record("p001.tex", &outcome)?;
        assert!(
            !batch.results.lock().unwrap()["p001"]
                .stop_article
                .is_cancelled()
        );
        let progress = || -> Result<Value> {
            Ok(serde_json::from_slice(&fs::read(
                output.path().join("progress.json"),
            )?)?)
        };
        if !article_first {
            assert_eq!(fs::read(output.path().join("A.tex"))?, b"brief");
            assert_eq!(progress()?["lean_backed"], 1);
            batch.article("p001", &plain)?;
        }
        assert_eq!(fs::read(output.path().join("A.tex"))?, b"full");
        assert_eq!(fs::read(output.path().join("A.pdf"))?, b"full pdf");
        assert_eq!(progress()?["lean_backed"], 0);
        assert_eq!(progress()?["informal_only"], 1);
    }
    Ok(())
}

#[test]
fn a_proof_with_a_gap_or_no_correspondence_report_cannot_displace_an_article() -> Result<()> {
    let work = tempfile::tempdir()?;
    let output = tempfile::tempdir()?;
    let input = json!({"problems":[{"id":"A","latex":"first"},{"id":"B","latex":"second"}]});
    let batch = Submission::prepare(input.to_string().as_bytes(), work.path(), output.path())?;
    let paper = || Document {
        tex: "independent".into(),
        pages: 2,
        pdf: b"article".to_vec(),
    };
    let outcome = Outcome::Verified {
        review: ReviewFiles {
            decision: PathBuf::new(),
            translator_findings: None,
            strategy_findings: vec![],
        },
        proof_review: Some(PathBuf::new()),
        audit: PathBuf::new(),
        project: PathBuf::new(),
        candidate: PathBuf::new(),
        sha256: digest(b"proof"),
        writeup: Some(Writeup::Draft {
            review: PathBuf::new(),
            claims_review: PathBuf::new(),
            tex_sha256: digest(b"independent"),
            pages: 2,
            document: paper(),
        }),
    };
    batch
        .results
        .lock()
        .unwrap()
        .get_mut("p001")
        .unwrap()
        .correspondence = Some("gap");
    batch.article("p001", &paper())?;
    batch.record("p001.tex", &outcome)?;
    batch.record("p002.tex", &outcome)?;
    batch.article("p002", &paper())?;
    let progress: Value = serde_json::from_slice(&fs::read(output.path().join("progress.json"))?)?;
    assert_eq!(progress["problems"]["p001"]["status"], "correspondence_gap");
    assert_eq!(
        progress["problems"]["p002"]["status"],
        "correspondence_error"
    );
    assert_eq!(progress["informal_only"], 2);
    assert_eq!(progress["lean_backed"], 0);
    Ok(())
}
