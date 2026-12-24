//! Exercise live Lean with an offline, scripted model. Run after scripts/build.sh --detector.
use anyhow::{Context, Result, ensure};
use harness::{campaign::plan::digest, responses};
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Output,
};
use tokio::process::Command;

#[allow(dead_code)]
#[path = "unit/model_fixture.rs"]
mod model_fixture;
use model_fixture::{Model, Reply, call};
#[path = "fixtures/latex.rs"]
mod latex;
use latex::batch;

const SOURCE: &str = r"Show that $1+1=2$ in the natural numbers.";
const TARGET: &str = "theorem answer : (1 : Nat) + 1 = 2 := by sorry\n";
const SOLUTION: &str = "theorem answer : (1 : Nat) + 1 = 2 := by rfl\n";

fn setup(root: &Path) -> Result<()> {
    fs::write(root.join("p.tex"), SOURCE)?;
    fs::write(root.join("target.lean"), TARGET)?;
    let git = |args: &[&str]| -> Result<String> {
        let out = std::process::Command::new("git")
            .current_dir(root)
            .args([
                "-c",
                "user.name=Eureka",
                "-c",
                "user.email=test@localhost",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()?;
        ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8(out.stdout)?.trim().into())
    };
    git(&["init", "-q", "--template="])?;
    git(&["add", "p.tex"])?;
    git(&["commit", "-qm", "test input"])?;
    let plan = json!({
        "revision":git(&["rev-parse","HEAD"])?,
        "tasks":[{"id":"question","goal":"Prove the assertion","sources":[{"path":"p.tex"}],
                  "contract":{"file":"target.lean","theorems":["answer"]}}]
    });
    fs::write(root.join("plan.json"), serde_json::to_vec(&plan)?)?;
    Ok(())
}

async fn prepare(root: &Path, contract: &str) -> Result<PathBuf> {
    setup(root)?;
    fs::write(root.join("target.lean"), contract)?;
    let packet = root.join("packet");
    let out = Command::new(env!("CARGO_BIN_EXE_harness"))
        .args(["swarm", "prepare", "--repo"])
        .arg(root)
        .arg("--plan")
        .arg(root.join("plan.json"))
        .args(["--task", "question", "--packages"])
        .arg(env::var_os("HARNESS_PACKAGES").context("set HARNESS_PACKAGES")?)
        .arg("--image")
        .arg(env::var("HARNESS_IMAGE").unwrap_or_else(|_| "eureka-lean:dev".into()))
        .arg("--output")
        .arg(&packet)
        .output()
        .await?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(packet)
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_reader_can_check_an_imported_relations_argument_order() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let packet = prepare(
        dir.path(),
        "theorem answer (xs : List Nat) : List.IsPrefix [] xs := by sorry\n",
    )
    .await?;
    let facts: Vec<Value> = serde_json::from_slice(&fs::read(packet.join("predicates.json"))?)?;
    let prefix = facts
        .iter()
        .find(|p| p["name"] == "List.IsPrefix")
        .context("missing List.IsPrefix")?;
    let body = prefix["definition"]
        .as_str()
        .context("expected predicate body")?;
    assert!(
        body.contains("l₁") && body.contains("l₂") && body.contains("Exists"),
        "{body}"
    );
    for name in ["blind.json", "compact.json"] {
        let statement: Value = serde_json::from_slice(&fs::read(packet.join(name))?)?;
        assert!(statement.get("predicates").is_none());
        assert_eq!(statement["declarations"].as_array().unwrap().len(), 1);
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn large_shared_instances_fit_the_blind_packet_without_losing_the_leaf() -> Result<()> {
    // Each level uses the previous instance twice. Expanding the two branches
    // independently would print millions of copies of the same leaf.
    let dir = tempfile::tempdir()?;
    let packet = prepare(
        dir.path(),
        "class Tree (n : Nat) where value : Nat\n\
         instance leaf : Tree 0 := ⟨0⟩\n\
         instance branch {n : Nat} [l : Tree n] [r : Tree n] : Tree (Nat.succ n) := ⟨l.value + r.value⟩\n\
         set_option synthInstance.maxSize 10000000 in\n\
         theorem answer : Tree.value 22 = 0 := by sorry\n",
    )
    .await?;
    let blind: Value = serde_json::from_slice(&fs::read(packet.join("blind.json"))?)?;
    let term = blind["declarations"][0]["type"]["kernel"]
        .as_str()
        .context("missing target expression")?;
    assert!(term.len() < 64 * 1024);
    assert!(term.contains("branch") && term.contains("leaf"));
    Ok(())
}

fn reading(request: &Value) -> Vec<Value> {
    let input = request["input"].to_string();
    let text = if input.contains("numbered_question") {
        assert!(input.contains(SOURCE) && !input.contains("answer") && !input.contains("compact"));
        "The problem asks to show 1+1=2 for natural numbers."
    } else {
        assert!(input.contains("answer") && !input.contains(SOURCE));
        assert!(input.contains("compact") && input.contains("kernel"));
        "The declaration asserts 1+1=2 in Nat."
    };
    vec![call("finish_report", "note", json!({"note":text}))]
}

fn reviews(verdict: &str) -> Vec<Reply> {
    vec![
        Reply::ForRequest(reading),
        Reply::ForRequest(reading),
        Reply::Items(vec![call(
            "finish_report",
            "review",
            json!({
                "findings":[{"lines":[1,1],"declaration":"answer","verdict":verdict,
                             "evidence":"The sum is over natural numbers."}]
            }),
        )]),
    ]
}

/// With --review-proof one more reader asks whether the approved statement answers the question.
fn reviews_and_answer(verdict: &str) -> Vec<Reply> {
    let mut replies = reviews("faithful");
    replies.extend(reviews(verdict).pop());
    replies
}

async fn run(repo: &Path, dir: &Path, url: &str) -> Result<Output> {
    run_with(repo, dir, url, &[]).await
}

async fn run_with(repo: &Path, dir: &Path, url: &str, opts: &[&str]) -> Result<Output> {
    let out = batch(dir, url)?
        .arg("--repo")
        .arg(repo)
        .arg("--plan")
        .arg(repo.join("plan.json"))
        .args(["--task", "question", "--attempts", "1"])
        .args(opts)
        .output()
        .await?;
    eprint!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(out)
}

fn result(run: &Path) -> Result<Value> {
    let mut data: Value = serde_json::from_slice(&fs::read(run.join("results.json"))?)?;
    Ok(data["question"].take())
}

fn can_challenge(request: &Value) -> bool {
    request["tools"].as_array().unwrap().iter().any(|tool| {
        tool["name"] == "flag_finding"
            && tool["parameters"]["properties"]["counterexample"].is_object()
    })
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_replacement_translation_inherits_the_draft_and_objections_privately() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("p.tex");
    fs::write(&source, SOURCE)?;
    let references = dir.path().join("notes");
    fs::create_dir(&references)?;
    let definition = "Definition from the reference manual";
    fs::write(references.join("p.md"), definition)?;
    let work = dir.path().join("work");
    let wrong = "-- Private translator memo\n\
        def step : Nat → Nat := fun i => i + 1\n\
        def expected : Nat := 3\n\
        theorem Swarm.proposal : step 1 = expected := by sorry\n";
    let right = wrong.replace("= 3", "= 2");
    let repeated = wrong.replace("Private translator memo", "Revised the commentary");
    let mut replies = Vec::new();
    for (draft, answer, verdict) in [
        (wrong, 3, "gap"),
        (repeated.as_str(), 3, "gap"),
        (right.as_str(), 2, "faithful"),
    ] {
        let mut edits = vec![call(
            "write_file",
            "write",
            json!({
                "path":"Proofs/Solution.lean", "content":draft
            }),
        )];
        if verdict == "gap" {
            edits.push(call(
                "flag_finding",
                "issue",
                json!({
                    "path":"p.tex", "line":1, "claim":"Off by one.",
                    "evidence":"The next successor is two.", "assumptions":"Ordinary addition."
                }),
            ));
        } else {
            edits.push(call(
                "flag_finding",
                "issue",
                json!({
                    "path":"p.tex", "line":1, "claim":"Check the right hand side.",
                    "evidence":"The previous draft used three.", "assumptions":"Natural numbers."
                }),
            ));
        }
        edits.push(call(
            "finish_report",
            "done",
            json!({"note":"Draft ready."}),
        ));
        replies.push(Reply::Items(edits));
        if draft == repeated {
            continue;
        }
        for n in [answer, 2] {
            replies.push(Reply::Items(vec![call(
                "finish_report",
                "note",
                json!({"note":format!("One plus one equals {n}.")}),
            )]));
        }
        let concerns = if verdict == "gap" {
            vec!["Check the definition of expected."]
        } else {
            vec![]
        };
        replies.push(Reply::Items(vec![call(
            "finish_report",
            "check_definitions",
            json!({"concerns":concerns}),
        )]));
        replies.push(Reply::Items(vec![call("finish_report", "review", json!({
            "findings":[{"lines":[1,1],"declaration":"Swarm.proposal","verdict":verdict,
                         "evidence":format!("The question asks for 2 and Lean gives {answer}.")}]
        }))]));
    }
    let model = Model::new(replies, false).await;
    let run = |url: &str| -> Result<Command> {
        let mut cmd = batch(&work, url)?;
        cmd.args(["--library", "core", "--input"])
            .arg(&source)
            .arg("--references")
            .arg(&references)
            .args(["--review-only", "--jobs", "1", "--attempts", "3"]);
        Ok(cmd)
    };
    let out = run(&model.client.config.base_url)?.output().await?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let requests = model.finish().await;
    assert_eq!(requests.len(), 11);
    assert!(!requests.iter().any(can_challenge));
    for (i, request) in requests.iter().enumerate() {
        let text = request["input"].to_string();
        // The reference check sees only the note and the independent reading.
        assert_eq!(text.contains(definition), matches!(i, 3 | 4 | 9 | 10));
        if matches!(i, 3 | 9) {
            assert!(text.contains("One plus one") && !text.contains(SOURCE));
            assert!(!text.contains("Swarm.proposal"));
        }
        assert_eq!(text.contains("Check the definition of expected."), i == 4);
        assert_eq!(
            text.contains("The next successor is two."),
            matches!(i, 5 | 6)
        );
        assert_eq!(text.contains("Lean gives 3."), matches!(i, 5 | 6));
        assert_eq!(
            text.contains("A rejection stands until"),
            matches!(i, 5 | 6)
        );
        assert!(!text.contains("Repair only outstanding obligations"));
        assert!(!text.contains("The previous draft used three."));
    }
    let duplicate = work.join("p001/translation-2");
    assert_eq!(
        fs::read_to_string(duplicate.join("locked/p001.lean"))?,
        repeated
    );
    assert_eq!(
        fs::read(duplicate.join("review/decision.json"))?,
        fs::read(work.join("p001/translation-1/review/decision.json"))?
    );
    assert!(!duplicate.join("review/comparison.json").exists());
    assert!(!duplicate.join("review/definitions.json").exists());
    assert!(!duplicate.join("proof").exists());
    let retry = work.join("p001/translation-3");
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(retry.join("review/definitions.json"))?)?,
        json!([])
    );
    let receipt: Value = serde_json::from_slice(&fs::read(retry.join("draft/tasks/p001.json"))?)?;
    let draft = retry
        .join("draft")
        .join(receipt["attempt"].as_str().unwrap());
    assert!(fs::read_to_string(draft.join("template/observations.txt"))?.contains(definition));
    let seed = retry.join("draft").join(receipt["seed"].as_str().unwrap());
    assert_eq!(fs::read_to_string(&seed)?, repeated);
    let compact = fs::read_to_string(retry.join("review/packet/compact.json"))?;
    assert!(compact.contains("i : Nat") && !compact.contains("Private translator memo"));
    assert_eq!(fs::read_to_string(retry.join("locked/p001.lean"))?, right);
    assert!(!retry.join("proof").exists());
    let findings = |work: &Path| -> Result<String> {
        let index: Value = serde_json::from_slice(&fs::read(work.join("results.json"))?)?;
        let file = index["p.tex"]["translator_findings"]
            .as_str()
            .context("missing findings")?;
        Ok(fs::read_to_string(file)?)
    };
    assert!(findings(&work)?.contains("The previous draft used three."));

    // A translator's note cannot block a proof or grant itself a refutation.
    let model = Model::new(
        vec![sketch(json!([]), ""), proof(&right.replace("sorry", "rfl"))],
        false,
    )
    .await;
    let out = batch(&work, &model.client.config.base_url)?
        .args(["--library", "core", "--input"])
        .arg(&source)
        .arg("--references")
        .arg(&references)
        .args(["--jobs", "1", "--decompose", "2"])
        .output()
        .await?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let calls = model.finish().await;
    assert_eq!(calls.len(), 2);
    assert!(calls[0]["input"].to_string().contains(definition));
    assert!(
        calls[0]["input"]
            .to_string()
            .contains("The previous draft used three.")
    );
    assert!(calls[1]["input"].to_string().contains("concern.json"));
    let proof_dir = retry.join("proof");
    let record: Value = serde_json::from_slice(&fs::read(proof_dir.join("tasks/p001.json"))?)?;
    assert_eq!(record["status"], "verified");
    let attempt = proof_dir.join(record["attempt"].as_str().unwrap());
    assert!(fs::read_to_string(attempt.join("template/observations.txt"))?.contains(definition));
    let note = fs::read_to_string(attempt.join("template/concern.json"))?;
    assert!(note.contains("The previous draft used three."));
    assert!(!note.contains("The next successor is two."));
    assert!(findings(&work)?.contains("The previous draft used three."));
    let offline = "http://127.0.0.1:1";
    assert!(run(offline)?.status().await?.success());
    fs::write(references.join("p.md"), "A different definition")?;
    let changed = run(offline)?.output().await?;
    assert!(!changed.status.success());
    assert!(String::from_utf8(changed.stderr)?.contains("inputs changed"));
    fs::write(references.join("p.md"), definition)?;
    fs::write(&seed, "modified after review")?;
    assert!(!run(offline)?.status().await?.success());
    assert_eq!(fs::read_to_string(seed)?, "modified after review");

    // An older run may have paid for a second opinion on the duplicate.
    // Even a positive judgment there cannot silently reverse the first one.
    let first = work.join("p001/translation-1/review");
    for name in ["card.json", "source-reading.json"] {
        fs::copy(first.join(name), duplicate.join("review").join(name))?;
    }
    fs::copy(
        retry.join("review/comparison.json"),
        duplicate.join("review/comparison.json"),
    )?;
    assert!(!run(offline)?.status().await?.success());
    assert!(fs::read_to_string(work.join("results.json"))?.contains("conflicting reviews"));
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn review_precedes_proof_and_the_release_survives_only_an_unchanged_replay() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let blocked = repo.join("blocked");
    // One reader exceeds its context window. Its peer can still finish and
    // checkpoint, but the reviewer and prover must not start.
    let interrupted =
        Model::new(vec![Reply::ContextLimit, Reply::ForRequest(reading)], false).await;
    let out = run(repo, &blocked, &interrupted.client.config.base_url).await?;
    assert!(!out.status.success());
    let first = interrupted.finish().await;
    assert_eq!(first.len(), 2);
    assert_eq!(result(&blocked)?["status"], "error");
    assert!(!blocked.join("review/decision.json").exists());
    assert!(!blocked.join("proof").exists());
    let mut remaining = reviews("inconclusive");
    remaining.remove(0);
    let model = Model::new(remaining, false).await;
    assert!(
        !run(repo, &blocked, &model.client.config.base_url)
            .await?
            .status
            .success()
    );
    let requests = model.finish().await;
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["input"], first[0]["input"]);
    assert_ne!(first[0]["input"], first[1]["input"]);
    for r in first.iter().chain(&requests) {
        assert_eq!(r["tools"].as_array().unwrap().len(), 1);
        assert_eq!(r["tools"][0]["name"], "finish_report");
    }
    let mut readers = 0;
    for entry in fs::read_dir(blocked.join("review"))? {
        let path = entry?.path();
        if path.join("trace.jsonl").exists() {
            readers += 1;
            assert!(path.join("routing.json").is_file());
            assert!(path.join("result.json").is_file());
            assert!(!path.join("store").exists());
            assert!(!path.join("template").exists());
        }
    }
    assert_eq!(readers, 4);
    let both = &requests[1];
    assert!(
        both["input"]
            .to_string()
            .contains("The declaration asserts")
    );
    assert!(both["input"].to_string().contains("The problem asks"));
    assert!(!blocked.join("proof").exists());
    assert_eq!(result(&blocked)?["verdict"], "inconclusive");
    let prior = blocked.join("review/decision.json");
    let mut review: Value = serde_json::from_slice(&fs::read(&prior)?)?;
    assert!(
        review["source_reading"]["statement"]
            .as_str()
            .unwrap()
            .contains("problem asks")
    );

    // A reviewed plan can be inspected without the model or its scratch directories.
    let offline = repo.join("checked");
    let opts = ["--decision", prior.to_str().unwrap(), "--review-only"];
    let url = "http://127.0.0.1:1";
    assert!(run_with(repo, &offline, url, &opts).await?.status.success());
    assert_eq!(result(&offline)?["verdict"], "inconclusive");
    assert!(!offline.join("proof").exists());
    review["card"]["statement_sha256"] = json!("wrong");
    fs::write(&prior, serde_json::to_vec(&review)?)?;
    let stale = repo.join("stale");
    assert!(!run_with(repo, &stale, url, &opts).await?.status.success());
    assert!(
        result(&stale)?["detail"]
            .as_str()
            .unwrap()
            .contains("stale statement")
    );

    let mut replies = reviews("faithful");
    replies.push(proof(SOLUTION));
    let model = Model::new(replies, false).await;
    let url = model.client.config.base_url.clone();
    let work = repo.join("work");
    assert!(
        run_with(repo, &work, &url, &["--jobs", "1"])
            .await?
            .status
            .success()
    );
    let requests = model.finish().await;
    assert_eq!(requests.len(), 4);
    assert!(requests[0]["input"].to_string().contains("answer"));
    assert!(requests[1]["input"].to_string().contains(SOURCE));
    let release = result(&work)?;
    assert_eq!(release["status"], "verified");
    assert_eq!(release["sha256"], digest(SOLUTION.as_bytes()));
    let audit: Value = serde_json::from_slice(&fs::read(release["audit"].as_str().unwrap())?)?;
    let exported = Path::new(release["project"].as_str().unwrap());
    assert_eq!(
        fs::read_to_string(exported.join("Proofs/Accepted/question.lean"))?,
        SOLUTION
    );
    for (name, sha) in audit["sources"].as_object().unwrap() {
        assert_eq!(
            digest(&fs::read(exported.join(name))?),
            sha.as_str().unwrap()
        );
    }
    assert!(exported.join("lean-toolchain").is_file());
    assert!(exported.join("lake-manifest.json").is_file());
    assert!(exported.join("lakefile.toml").is_file());
    assert!(!exported.join(".lake").exists());
    assert_eq!(audit["open_evidence"], json!([]));
    assert_eq!(audit["claim_reviews"]["question"]["answer"], "faithful");

    // The model server is gone. A fresh audit must still work.
    assert!(run(repo, &work, &url).await?.status.success());
    assert_ne!(release["audit"], result(&work)?["audit"]);
    fs::write(release["candidate"].as_str().unwrap(), TARGET)?;
    assert!(!run(repo, &work, &url).await?.status.success());
    assert_eq!(result(&work)?["status"], "error");
    fs::write(
        work.join("locked/question.lean"),
        "theorem answer : True := by sorry\n",
    )?;
    let out = run(repo, &work, &url).await?;
    assert!(!out.status.success());
    assert!(String::from_utf8(out.stderr)?.contains("changed, start a new run"));
    assert!(result(&work)?.is_null());
    assert!(exported.join("Proofs/Accepted/question.lean").is_file());
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_statement_that_would_not_answer_the_question_is_not_proved() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let work = repo.join("work");
    let mut replies = reviews_and_answer("gap");
    replies.extend(reviews("gap").pop());
    let model = Model::new(replies, false).await;
    let url = model.client.config.base_url.clone();
    let opts = ["--review-proof"];
    assert!(!run_with(repo, &work, &url, &opts).await?.status.success());
    let calls = model.finish().await;
    assert_eq!(calls.len(), 5);
    assert_eq!(calls[3]["input"], calls[4]["input"]);
    let packet: Value =
        serde_json::from_str(calls[3]["input"][0]["content"][0]["text"].as_str().unwrap())?;
    assert!(packet["question"].is_string() && packet.get("proof").is_none());
    assert_eq!(result(&work)?["verdict"], "gap");
    assert!(!work.join("proof").exists());
    // The objection holds on resume, without another call.
    assert!(!run_with(repo, &work, &url, &opts).await?.status.success());
    assert_eq!(result(&work)?["verdict"], "gap");
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn only_two_gaps_stop_a_statement_before_its_proof() -> Result<()> {
    // One reader cannot decide. Another never files a report. A gap needs a second reader.
    for (undecided, note) in [
        (
            vec![reviews("inconclusive").pop().unwrap()],
            "that one reader doubts",
        ),
        (vec![clipped(), clipped(), clipped()], "did not finish"),
        (
            [reviews("gap").pop(), reviews("faithful").pop()]
                .into_iter()
                .flatten()
                .collect(),
            "that one reader doubts",
        ),
    ] {
        let dir = tempfile::tempdir()?;
        let repo = dir.path();
        setup(repo)?;
        let work = repo.join("work");
        let mut replies = reviews("faithful");
        replies.extend(undecided);
        replies.push(proof(SOLUTION));
        replies.extend(reviews("faithful").pop());
        let calls = replies.len();
        let model = Model::new(replies, false).await;
        let url = model.client.config.base_url.clone();
        let out = run_with(repo, &work, &url, &["--review-proof"]).await?;
        assert!(out.status.success());
        assert!(String::from_utf8(out.stderr)?.contains(note));
        assert_eq!(model.finish().await.len(), calls);
        assert!(!work.join("review/objection.json").exists());
        assert_eq!(result(&work)?["status"], "verified");
        assert!(result(&work)?["proof_review"].is_string());
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn check_a_stalled_provers_source_observation_before_replanning() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let work = repo.join("work");
    let opts = ["--decompose", "2", "--review-proof"];
    let mut replies = reviews_and_answer("faithful");
    replies.push(sketch(json!([]), ""));
    let flag = json!({
        "path":"p.tex", "line":1, "claim":"Check the domain.",
        "evidence":"This theorem uses Nat.", "assumptions":"Ordinary addition."
    });
    replies.push(Reply::Items(vec![
        call("flag_finding", "issue", flag.clone()),
        call(
            "request_replan",
            "stuck",
            json!({"note":"Private draft advice."}),
        ),
    ]));
    let model = Model::new(replies, false).await;
    let url = &model.client.config.base_url;
    assert!(!run_with(repo, &work, url, &opts).await?.status.success());
    assert_eq!(model.finish().await.len(), 6);
    assert_eq!(result(&work)?["status"], "unproved");

    let model = Model::new(vec![reviews("inconclusive").pop().unwrap()], false).await;
    let url = model.client.config.base_url.clone();
    assert!(!run_with(repo, &work, &url, &opts).await?.status.success());
    let calls = model.finish().await;
    assert_eq!(calls.len(), 1);
    let text = calls[0]["input"][0]["content"][0]["text"].as_str().unwrap();
    let packet: Value = serde_json::from_str(text)?;
    assert_eq!(packet["unverified_worker_observations"], json!([flag]));
    assert!(!text.contains("Private draft advice."));
    assert!(packet.get("proof").is_none());
    assert_eq!(result(&work)?["verdict"], "inconclusive");
    assert!(!work.join("refuted.json").exists());
    assert_eq!(
        fs::read_to_string(work.join("locked/question.lean"))?,
        TARGET
    );
    assert!(!run_with(repo, &work, &url, &opts).await?.status.success());
    assert_eq!(result(&work)?["verdict"], "inconclusive");
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_source_warning_reaches_a_reader_before_the_outline_critic() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let work = repo.join("work");
    let settings = repo.join("strategy.json");
    fs::write(
        &settings,
        serde_json::to_vec(&json!({
            "provider":"worker","model":"strategist","effort":"low",
            "max_turns":2,"max_output_tokens":1024,"outline_review_turns":1
        }))?,
    )?;
    let mut replies = reviews_and_answer("faithful");
    replies.push(Reply::Items(vec![call(
        "finish_report",
        "warning",
        json!({"outline":"Check addition.","correspondence":{
            "source":"natural numbers","lean":"Nat","difference":"Check the domain."
        }}),
    )]));
    replies.push(reviews("inconclusive").pop().unwrap());
    let model = Model::new(replies, false).await;
    let url = model.client.config.base_url.clone();
    let opts = [
        "--math-planner",
        settings.to_str().unwrap(),
        "--decompose",
        "2",
        "--review-proof",
    ];
    assert!(!run_with(repo, &work, &url, &opts).await?.status.success());
    let calls = model.finish().await;
    assert_eq!(calls.len(), 6);
    let packet: Value =
        serde_json::from_str(calls[5]["input"][0]["content"][0]["text"].as_str().unwrap())?;
    assert_eq!(packet["possible_discrepancies"][0]["lean"], "Nat");
    assert!(packet.get("proof").is_none() && packet.get("idea").is_none());
    assert_eq!(result(&work)?["verdict"], "inconclusive");
    assert!(!work.join("mathematics/critique").exists());
    assert!(!work.join("proof").exists());
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn the_lean_planner_can_use_only_the_remaining_experiments() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let work = repo.join("work");
    let settings = repo.join("strategy.json");
    fs::write(
        &settings,
        serde_json::to_vec(&json!({
            "provider":"worker","model":"strategist","effort":"low",
            "max_turns":3,"max_output_tokens":1024,"lean_experiments":2,
            "peer_questions":{"max_calls":1,"max_turns":2}
        }))?,
    )?;
    let probe = |name: &str| {
        Reply::Items(vec![call(
            "lean_experiment",
            name,
            json!({"code":format!("#check Nat.{name}")}),
        )])
    };
    let mut replies = reviews("faithful");
    replies.extend([
        probe("add"),
        Reply::Items(vec![call(
            "finish_report",
            "outline",
            json!({"outline":""}),
        )]),
        probe("succ"),
        sketch(json!([]), SOLUTION),
    ]);
    let model = Model::new(replies, false).await;
    let opts = [
        "--math-planner",
        settings.to_str().unwrap(),
        "--decompose",
        "2",
    ];
    let out = run_with(repo, &work, &model.client.config.base_url, &opts).await?;
    assert!(out.status.success());
    let calls = model.finish().await;
    assert_eq!(calls.len(), 7);
    assert!(calls[3]["tools"].to_string().contains("ask_peer"));
    assert!(
        calls[4]["input"]
            .to_string()
            .contains("experiments remaining: 1")
    );
    let tools = calls[5]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[1]["name"], "lean_experiment");
    let feedback = calls[6]["input"].to_string();
    assert!(feedback.contains("experiments remaining: 0") && feedback.contains("Nat.succ"));
    assert_eq!(calls[6]["tools"].as_array().unwrap().len(), 1);
    assert_eq!(result(&work)?["status"], "verified");
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_planning_limit_leaves_room_to_prove_but_a_late_objection_blocks_release() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let work = repo.join("work");
    let mut replies = reviews_and_answer("faithful");
    // Each response in this protocol test reports seven output tokens.
    for _ in 0..2 {
        replies.push(sketch(json!([]), "import Proofs.Accepted.«retired»\n"));
    }
    replies.push(proof(SOLUTION));
    replies.push(reviews("inconclusive").pop().unwrap());
    let model = Model::new(replies, false).await;
    let url = model.client.config.base_url.clone();
    let opts = [
        "--jobs",
        "1",
        "--decompose",
        "2",
        "--proof-tokens",
        "21",
        "--review-proof",
    ];
    assert!(!run_with(repo, &work, &url, &opts).await?.status.success());
    let calls = model.finish().await;
    assert_eq!(calls.len(), 8);
    assert!(
        calls[5]["input"]
            .to_string()
            .contains("Root imports are generated")
    );
    let packet: Value =
        serde_json::from_str(calls[7]["input"][0]["content"][0]["text"].as_str().unwrap())?;
    assert_eq!(packet["proof"]["question"], SOLUTION);
    assert!(packet.get("source_reading").is_none());
    let read =
        |file: &str| -> Result<Value> { Ok(serde_json::from_slice(&fs::read(work.join(file))?)?) };
    assert_eq!(read("proof-budget.json")?["reported"], 21);
    assert_eq!(
        read("proof/report.json")?["tasks"]["question"]["status"],
        "verified"
    );
    assert_eq!(read("review/decision.json")?["verdict"], "faithful");
    assert_eq!(result(&work)?["verdict"], "inconclusive");
    assert!(result(&work)?.get("project").is_none());
    assert!(!run(repo, &work, &url).await?.status.success());
    assert!(!run_with(repo, &work, &url, &opts).await?.status.success());
    assert_eq!(result(&work)?["verdict"], "inconclusive");
    Ok(())
}

fn clipped() -> Reply {
    Reply::Terminal(
        "response.incomplete",
        vec![],
        json!({"incomplete_details":{"reason":"max_output_tokens"}}),
    )
}

fn proof(content: &str) -> Reply {
    Reply::Items(vec![
        call(
            "write_file",
            "proof",
            json!({"path":"Proofs/Solution.lean","content":content}),
        ),
        call("submit", "submit", json!({})),
    ])
}

fn sketch(lemmas: Value, solution: &str) -> Reply {
    Reply::Items(vec![call(
        "finish_report",
        "plan",
        json!({"lemmas": lemmas, "solution": solution}),
    )])
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_compiling_seed_carries_its_comparator_rejection_into_the_retry() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let work = repo.join("work");
    let wrong = "theorem answer : (1 : Nat) + 2 = 3 := by rfl\n";
    let mut replies = reviews("faithful");
    replies.push(proof(wrong));
    let model = Model::new(replies, false).await;
    let out = run(repo, &work, &model.client.config.base_url).await?;
    assert!(!out.status.success());
    assert_eq!(result(&work)?["status"], "unproved");
    let calls = model.finish().await;
    assert!(
        !calls.last().unwrap()["input"]
            .to_string()
            .contains("verifier.txt")
    );

    let read = call(
        "read_file",
        "log",
        json!({"path":"verifier.txt","start_byte":0}),
    );
    let model = Model::new(vec![Reply::Items(vec![read]), proof(SOLUTION)], false).await;
    let out = run(repo, &work, &model.client.config.base_url).await?;
    assert!(out.status.success());
    let calls = model.finish().await;
    assert_eq!(calls.len(), 2);
    assert!(calls[0]["input"].to_string().contains("verifier.txt"));
    let diagnostic = calls[1]["input"].to_string();
    assert!(diagnostic.contains("do not match") && diagnostic.contains("answer"));
    assert_eq!(result(&work)?["sha256"], digest(SOLUTION.as_bytes()));
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_second_round_in_the_same_run_resumes_the_rejected_draft() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let work = repo.join("work");
    let mut replies = reviews("faithful");
    replies.push(proof("theorem answer : (1 : Nat) + 2 = 3 := by rfl\n"));
    replies.push(proof(SOLUTION));
    let model = Model::new(replies, false).await;
    let url = model.client.config.base_url.clone();
    let out = run_with(repo, &work, &url, &["--rounds", "2"]).await?;
    assert!(out.status.success());
    assert!(String::from_utf8(out.stderr)?.contains("question: round 1 ended with"));
    let calls = model.finish().await;
    assert_eq!(calls.len(), 5);
    assert!(calls[4]["input"].to_string().contains("verifier.txt"));
    assert_eq!(result(&work)?["sha256"], digest(SOLUTION.as_bytes()));
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_leftover_partial_helper_goes_back_to_the_worker() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let work = repo.join("work");
    let helper = "private partial def search (n : Nat) : Nat := search (n + 1)";
    let mut replies = reviews("faithful");
    replies.push(proof(&format!("{helper}\n\n{SOLUTION}")));
    replies.push(Reply::Items(vec![call(
        "read_file",
        "log",
        json!({"path":"verifier.txt","start_byte":0}),
    )]));
    replies.push(proof(SOLUTION));
    let model = Model::new(replies, false).await;
    let url = model.client.config.base_url.clone();
    let out = run_with(repo, &work, &url, &["--rounds", "2"]).await?;
    assert!(out.status.success());
    let calls = model.finish().await;
    assert!(calls[5]["input"].to_string().contains(helper));
    assert_eq!(result(&work)?["sha256"], digest(SOLUTION.as_bytes()));
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_proof_error_can_be_repaired_in_beam_before_starting_the_lemmas() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let lemma = "theorem addOne : (1 : Nat) + 1 = Nat.succ 1 := by sorry\n";
    let lemmas = json!([{"id":"step","theorem":"addOne","lean":lemma}]);
    let broken = TARGET.replace("sorry", "exact addOne.noSuchField");
    let fixed = TARGET.replace("sorry", "exact addOne");
    let header = "import Proofs.Accepted.«step»\n";
    let run = |name: &str, url: &str| -> Result<Command> {
        let mut cmd = batch(&repo.join(name), url)?;
        cmd.arg("--repo")
            .arg(repo)
            .arg("--plan")
            .arg(repo.join("plan.json"))
            .args([
                "--task",
                "question",
                "--jobs",
                "1",
                "--decompose",
                "2",
                "--attempts",
                "2",
            ]);
        Ok(cmd)
    };
    for (name, solution) in [
        ("fixed", fixed.as_str()),
        ("changed", "theorem answer : True := trivial\n"),
    ] {
        let mut replies = reviews("faithful");
        replies.push(sketch(lemmas.clone(), &broken));
        replies.push(Reply::Items(vec![
            call(
                "write_file",
                "write",
                json!({"path":"Proofs/Solution.lean","content":format!("{header}{solution}")}),
            ),
            call(
                "finish_report",
                "done",
                json!({"note":"Check this repair."}),
            ),
        ]));
        // On a rejected repair spend the next proof attempt on the original question.
        replies.push(if name == "fixed" {
            proof(&lemma.replace("sorry", "rfl"))
        } else {
            proof(SOLUTION)
        });
        let model = Model::new(replies, false).await;
        let out = run(name, &model.client.config.base_url)?.output().await?;
        ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let calls = model.finish().await;
        assert_eq!(calls.len(), 6);
        assert!(
            calls[4]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == "lean_sync")
        );
        let work = repo.join(name);
        let planner = fs::read_dir(&work)?
            .flatten()
            .find(|e| e.file_name().to_string_lossy().starts_with("planner-"))
            .unwrap()
            .path();
        assert_eq!(
            fs::read_to_string(planner.join("attempt/seed.lean"))?,
            format!("{header}{broken}")
        );
        assert_eq!(
            fs::read_to_string(planner.join("repaired.lean"))?,
            format!("{header}{solution}")
        );
        assert_eq!(result(&work)?["status"], "verified");
        let saved = work.join("decomposition/sketch.json");
        assert_eq!(saved.exists(), name == "fixed");
        assert_eq!(work.join("proof/tasks/step.json").exists(), name == "fixed");
        if name == "fixed" {
            let plan: Value = serde_json::from_slice(&fs::read(saved)?)?;
            assert_eq!(plan["solution"], fixed);
            assert_eq!(plan["lemmas"][0]["lean"], lemma);
            assert!(run(name, "http://127.0.0.1:1")?.status().await?.success());
        }
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_bare_reference_invites_one_more_split_but_can_stand() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let work = repo.join("work");
    let lemma = "theorem addOne : (1 : Nat) + 1 = Nat.succ 1 := by sorry\n";
    let lemmas = json!([{"id":"step","theorem":"addOne","lean":lemma}]);
    let alias = TARGET.replace("sorry", "exact addOne");
    let mut replies = reviews("faithful");
    replies.push(sketch(lemmas.clone(), &alias));
    replies.push(sketch(lemmas, &alias));
    replies.push(proof(&lemma.replace("sorry", "rfl")));
    let model = Model::new(replies, false).await;
    let url = model.client.config.base_url.clone();
    let out = batch(&work, &url)?
        .arg("--repo")
        .arg(repo)
        .arg("--plan")
        .arg(repo.join("plan.json"))
        .args([
            "--task",
            "question",
            "--jobs",
            "1",
            "--decompose",
            "2",
            "--attempts",
            "3",
        ])
        .output()
        .await?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let calls = model.finish().await;
    assert_eq!(calls.len(), 6);
    assert!(
        calls[4]["input"]
            .to_string()
            .contains("entire term is the open lemma addOne")
    );
    let conditional: Value = serde_json::from_slice(&fs::read(
        work.join("decomposition/conditional/conditional.json"),
    )?)?;
    assert_eq!(conditional["open_alias"], "addOne");
    assert_eq!(result(&work)?["status"], "verified");
    assert!(run(repo, &work, &url).await?.status.success());
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_second_planner_can_correct_a_false_premise_but_cannot_break_the_join() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let lemma = "theorem step (n : Nat) (h : n = 1) : n + 1 = 2 := by sorry\n";
    let solution = TARGET.replace("sorry", "exact step 1 rfl");
    for (name, initial, change) in [
        ("fix", "n = n", "n = 1"),
        ("reject", "n = 1", "n = 3"),
        ("keep", "n = 1", "n = 1"),
    ] {
        let run = repo.join(name);
        let proposed = lemma.replace("n = 1", initial);
        let mut replies = reviews("faithful");
        replies.push(sketch(
            json!([{"id":"step","theorem":"step","lean":proposed}]),
            &solution,
        ));
        let edits = if name == "keep" {
            json!([])
        } else {
            json!([{"id":"step","edits":[{"old":initial,"new":change}]}])
        };
        replies.push(Reply::Items(vec![call(
            "finish_report",
            "review",
            json!({"amend":edits}),
        )]));
        replies.push(proof(&lemma.replace("sorry", "omega")));
        let model = Model::new(replies, false).await;
        let out = batch(&run, &model.client.config.base_url)?
            .arg("--repo")
            .arg(repo)
            .arg("--plan")
            .arg(repo.join("plan.json"))
            .args([
                "--task",
                "question",
                "--decompose",
                "2",
                "--attempts",
                "2",
                "--review-lemmas",
            ])
            .output()
            .await?;
        ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let calls = model.finish().await;
        assert_eq!(calls.len(), 6);
        let packet: Value =
            serde_json::from_str(calls[4]["input"][0]["content"][0]["text"].as_str().unwrap())?;
        assert_eq!(packet["open"], json!(["step"]));
        assert_eq!(packet["checked"]["lemmas"][0]["lean"], proposed);
        assert_eq!(
            fs::read_to_string(run.join("decomposition/step.lean"))?,
            lemma
        );
        assert_eq!(result(&run)?["status"], "verified");
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn only_a_checked_reduction_can_send_work_to_peers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let work = repo.join("work");
    let model = Model::new(reviews("faithful"), false).await;
    let opts = ["--review-only", "--decompose", "2"];
    assert!(
        run_with(repo, &work, &model.client.config.base_url, &opts)
            .await?
            .status
            .success()
    );
    assert_eq!(model.finish().await.len(), 3);
    assert!(!work.join("decomposition").exists());

    let left = "theorem addOne : (1 : Nat) + 1 = Nat.succ 1 := by sorry\n";
    // The second proof uses the first, so its axioms will include sorryAx
    // transitively at planning time. It needs replay, not a second worker.
    let right = "theorem succOne : Nat.succ 1 = 2 := by exact addOne.symm.trans rfl\n";
    let lemmas = json!([
        {"id":"left","theorem":"addOne","lean":left},
        {"id":"right","theorem":"succOne","lean":right,"imports":["left"]},
    ]);
    let solution = TARGET.replace("sorry", "exact addOne.trans succOne");
    let model = Model::new(
        vec![
            sketch(lemmas.clone(), &solution),
            proof(&left.replace("sorry", "rfl")),
        ],
        false,
    )
    .await;
    let url = model.client.config.base_url.clone();
    let opts = ["--jobs", "1", "--decompose", "2"];
    assert!(run_with(repo, &work, &url, &opts).await?.status.success());
    let calls = model.finish().await;
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["tools"].as_array().unwrap().len(), 1);
    let read =
        |file: &str| -> Result<Value> { Ok(serde_json::from_slice(&fs::read(work.join(file))?)?) };
    let conditional = read("decomposition/conditional/conditional.json")?;
    assert_eq!(conditional["status"], "conditional");
    assert!(conditional.get("open_alias").is_none());
    assert_eq!(conditional["assumed_tasks"], json!(["left", "right"]));
    assert_eq!(conditional["replay_imports"], json!(["right"]));
    let report = read("proof/report.json")?;
    assert_eq!(report["tasks"].as_object().unwrap().len(), 3);
    let project = work
        .join("proof")
        .join(report["tasks"]["question"]["attempt"].as_str().unwrap())
        .join("template");
    let handoffs = fs::read_to_string(project.join("handoffs.txt"))?;
    for id in ["left", "right"] {
        let path = format!("Proofs/Accepted/{id}.lean");
        assert!(handoffs.contains(&path));
        assert!(project.join(path).is_file());
        assert!(!project.join(format!("handoff-{id}.txt")).exists());
    }
    assert!(
        report["tasks"]["right"]["evidence"]["note"]
            .as_str()
            .unwrap()
            .contains("comparator replay")
    );
    assert!(
        report["tasks"]["question"]["evidence"]["note"]
            .as_str()
            .unwrap()
            .contains("comparator replay")
    );
    let release = result(&work)?;
    let audit = read(release["audit"].as_str().unwrap())?;
    assert_eq!(audit["targets"], audit["baseline_targets"]);
    assert_eq!(audit["open_evidence"], json!([]));
    assert_eq!(audit["claim_reviews"]["question"]["answer"], "faithful");
    assert_eq!(audit["plan_sha256"], conditional["plan_sha256"]);
    assert_eq!(
        fs::read_to_string(work.join("locked/question.lean"))?,
        TARGET
    );
    // Resume the saved reduction, including when the flag has been omitted.
    assert!(run(repo, &work, &url).await?.status.success());
    assert_ne!(result(&work)?["audit"], release["audit"]);
    fs::write(
        work.join("decomposition/left.lean"),
        "theorem addOne : True := by sorry",
    )?;
    assert!(!run(repo, &work, &url).await?.status.success());
    assert_eq!(result(&work)?["status"], "error");

    let decision = work.join("review/decision.json");
    let opts = ["--decision", decision.to_str().unwrap(), "--decompose", "2"];
    // This instance changes the meaning of + in the original *unchanged*
    // root file. A text comparison of that file alone would miss it.
    let instance = json!([{"id":"left","theorem":"replacement","lean":
        "instance (priority := high) : HAdd Nat Nat Nat := ⟨fun _ _ => 2⟩\ntheorem replacement : (1 : Nat) + 1 = 2 := by sorry\n"
    }]);
    // Lake can build this package as a whole. An isolated right worker
    // would have no access to the left file.
    let sibling = json!([
        {"id":"left","theorem":"addOne","lean":left},
        {"id":"right","theorem":"succOne","lean":
            "import /- also checked by the detector -/ Proofs.Accepted.«left»\ntheorem succOne : Nat.succ 1 = 2 := by sorry\n"},
    ]);
    for (name, premises, bad) in [
        ("sibling", &sibling, solution.as_str()),
        ("open", &lemmas, TARGET),
        ("changed", &lemmas, "theorem answer : True := by trivial\n"),
        (
            "instance",
            &instance,
            "theorem answer : (1 : Nat) + 1 = 2 := by exact replacement\n",
        ),
        (
            "broken",
            &lemmas,
            "theorem answer : (1 : Nat) + 1 = 2 := by exact addOne.noSuchField\n",
        ),
    ] {
        // The only permitted proof call is a direct attempt on the original
        // theorem. No task from the rejected plan should ever start.
        let other = repo.join(name);
        let model = Model::new(vec![sketch(premises.clone(), bad), proof(SOLUTION)], false).await;
        assert!(
            run_with(repo, &other, &model.client.config.base_url, &opts)
                .await?
                .status
                .success()
        );
        assert_eq!(model.finish().await.len(), 2);
        assert!(!other.join("decomposition/conditional").exists());
        assert!(!other.join("proof/tasks/left.json").exists());
        assert_eq!(result(&other)?["sha256"], digest(SOLUTION.as_bytes()));
        if name == "instance" || name == "sibling" {
            let planner = fs::read_dir(other)?
                .flatten()
                .find(|entry| entry.file_name().to_string_lossy().starts_with("planner-"))
                .unwrap()
                .path();
            let log = fs::read_to_string(planner.join("candidate.log"))?;
            let expected = if name == "instance" {
                "stale statement"
            } else {
                r#"{"right":["left"]}"#
            };
            assert!(log.contains(expected), "{log}");
        }
    }

    // A direct proof gets the same comparator replay without a second model call.
    let direct = repo.join("direct");
    let model = Model::new(vec![sketch(json!([]), SOLUTION)], false).await;
    assert!(
        run_with(repo, &direct, &model.client.config.base_url, &opts)
            .await?
            .status
            .success()
    );
    assert_eq!(model.finish().await.len(), 1);
    assert_eq!(result(&direct)?["sha256"], digest(SOLUTION.as_bytes()));
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_checked_counterexample_retires_only_the_generated_split() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let work = repo.join("work");
    let receipt = |id: &str| -> Result<Value> {
        Ok(serde_json::from_slice(&fs::read(
            work.join(format!("proof/tasks/{id}.json")),
        )?)?)
    };

    // A valid conditional proof can have an impossible premise. A worker's
    // objection alone is not evidence for or against that premise.
    let mut replies = reviews("faithful");
    replies.push(sketch(
        json!([{"id":"wrong","theorem":"wrong","lean":"theorem wrong : False := by sorry\n"}]),
        &TARGET.replace("sorry", "exact False.elim wrong"),
    ));
    replies.push(Reply::Items(vec![
        // A rejected finding cannot end the worker's turn.
        call(
            "flag_finding",
            "bad_source_line",
            json!({
                "path":"p.tex","line":2,"claim":"Wrong citation.",
                "evidence":"The file has one line.",
                "assumptions":"None.", "counterexample":true
            }),
        ),
        call(
            "flag_finding",
            "observation",
            json!({
                "path":"p.tex","line":1,"claim":"A stronger statement fails.",
                "evidence":"Adding two instead of one gives three.",
                "assumptions":"Natural numbers."
            }),
        ),
        call(
            "flag_finding",
            "objection",
            json!({
                "path":"p.tex","line":1,"claim":"The added lemma claims False.",
                "evidence":"The identity function proves its negation.",
                "assumptions":"No hypotheses are needed.", "counterexample":true
            }),
        ),
        // The valid challenge must end the attempt before this call.
        call("submit", "incomplete", json!({})),
    ]));
    let model = Model::new(replies, false).await;
    let opts = ["--jobs", "1", "--decompose", "1"];
    assert!(
        !run_with(repo, &work, &model.client.config.base_url, &opts)
            .await?
            .status
            .success()
    );
    let calls = model.finish().await;
    assert_eq!(calls.len(), 5);
    assert!(can_challenge(&calls[4]));
    let failed = receipt("wrong")?;
    assert_eq!(failed["status"], "failed");
    let worker = work.join("proof").join(failed["attempt"].as_str().unwrap());
    let workers = harness::campaign::attempts::worker_dir(&worker, "store")?.unwrap();
    let end: Value =
        serde_json::from_slice(&fs::read(workers.join("attempt-000001/result.json"))?)?;
    assert_eq!(end["termination"], "abstained");
    assert_eq!(end["status"], "not_submitted");
    assert!(!fs::read_to_string(worker.join("trace.jsonl"))?.contains("verification_start"));
    assert_eq!(receipt("question")?["status"], "blocked");
    assert!(!work.join("fallback").exists());
    let decision = fs::read(work.join("review/decision.json"))?;

    // The next attempt checks the full negation. The conditional proof
    // must stay blocked even after this separate comparator success.
    let negative = "import Proofs.Challenge\n\ntheorem EurekaRefutation.refutation : ¬ (type_of% @wrong) := by exact fun h => h\n";
    let model = Model::new(
        vec![Reply::Items(vec![
            call(
                "write_file",
                "write",
                json!({"path":"Proofs/EurekaRefutationSolution.lean","content":negative}),
            ),
            call("submit", "refutation", json!({})),
        ])],
        false,
    )
    .await;
    assert!(
        !run(repo, &work, &model.client.config.base_url)
            .await?
            .status
            .success()
    );
    let calls = model.finish().await;
    assert_eq!(calls.len(), 1);
    assert!(calls[0]["input"].to_string().contains("concern.json"));
    assert!(!can_challenge(&calls[0]));
    let evidence = receipt("wrong")?;
    assert_eq!(evidence["status"], "refuted");
    assert_eq!(evidence["evidence"]["sha256"], digest(negative.as_bytes()));
    let attempt = work
        .join("proof")
        .join(evidence["attempt"].as_str().unwrap());
    let flags: Vec<Value> =
        serde_json::from_slice(&fs::read(attempt.join("template/concern.json"))?)?;
    assert_eq!(flags.len(), 1);
    assert_eq!(flags[0]["counterexample"], true);
    assert_eq!(receipt("question")?["status"], "blocked");
    assert_eq!(result(&work)?["status"], "unproved");
    assert_eq!(result(&work)?["refuted_lemma"], "wrong");
    assert!(!work.join("fallback").exists());

    // Only the original statement is released. The checks run again on
    // resume, including the rejected plan's evidence.
    let model = Model::new(vec![proof(SOLUTION)], false).await;
    let url = model.client.config.base_url.clone();
    assert!(run(repo, &work, &url).await?.status.success());
    assert_eq!(model.finish().await.len(), 1);
    let release = result(&work)?;
    assert_eq!(release["sha256"], digest(SOLUTION.as_bytes()));
    assert_eq!(fs::read(work.join("review/decision.json"))?, decision);
    let modules = Path::new(release["project"].as_str().unwrap()).join("Proofs/Accepted");
    assert_eq!(fs::read_dir(&modules)?.count(), 1);
    assert_eq!(fs::read_to_string(modules.join("question.lean"))?, SOLUTION);
    assert!(work.join("fallback/tasks/question.json").is_file());
    assert!(run(repo, &work, &url).await?.status.success());
    let path = work
        .join("proof")
        .join(evidence["evidence"]["candidate"].as_str().unwrap());
    fs::write(path, SOLUTION)?;
    assert!(!run(repo, &work, &url).await?.status.success());
    assert_eq!(result(&work)?["status"], "error");
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_stalled_proof_can_split_on_restart_and_keep_its_solved_sibling() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let work = repo.join("work");
    let mut replies = reviews("faithful");
    replies.push(clipped());
    let model = Model::new(replies, false).await;
    let retry = ["--jobs", "1", "--max-empty-turns", "1"];
    assert!(
        !run_with(repo, &work, &model.client.config.base_url, &retry)
            .await?
            .status
            .success()
    );
    assert_eq!(model.finish().await.len(), 4);
    assert_eq!(result(&work)?["status"], "unproved");
    let original = fs::read(work.join("proof/report.json"))?;

    let base = "theorem addOne : (1 : Nat) + 1 = Nat.succ 1 := by sorry\n";
    let step = "theorem successor : Nat.succ 1 = 2 := by sorry\n";
    let opts = [
        "--jobs",
        "1",
        "--max-empty-turns",
        "1",
        "--decompose",
        "2",
        "--challenge-stalled",
    ];
    let model = Model::new(
        vec![
            sketch(json!([]), r"import Std\ntheorem answer : 1 + 1 = 2 := rfl"),
            sketch(
                json!([
                    {"id":"base","theorem":"addOne","lean":base},
                    {"id":"step","theorem":"successor","lean":step,"imports":["base"]}
                ]),
                &TARGET.replace("sorry", "exact addOne.trans successor"),
            ),
            proof(&base.replace("sorry", "rfl")),
            Reply::Items(vec![call(
                "flag_finding",
                "observation",
                json!({
                    "path":"p.tex","line":1,"claim":"The inductive argument failed.",
                    "evidence":"The goal is an equality of closed terms.",
                    "assumptions":"Natural numbers."
                }),
            )]),
            clipped(),
        ],
        false,
    )
    .await;
    assert!(
        !run_with(repo, &work, &model.client.config.base_url, &opts)
            .await?
            .status
            .success()
    );
    let feedback = |call: &Value| -> Result<Value> {
        let packet: Value =
            serde_json::from_str(call["input"][0]["content"][0]["text"].as_str().unwrap())?;
        Ok(packet["previous_split"].clone())
    };
    let calls = model.finish().await;
    assert_eq!(calls.len(), 5);
    assert!(calls[1]["input"].to_string().contains("actual line breaks"));
    assert_eq!(feedback(&calls[0])?["exhausted"], json!(["question"]));
    let failed = result(&work)?;
    assert_eq!(failed["status"], "unproved");
    assert!(failed.get("refuted_lemma").is_none());

    // A fresh worker can test a stalled premise. The earlier observation
    // was about a tactic, so it should not be forwarded as a counterexample.
    // Its report cannot settle the premise in either direction.
    let model = Model::new(
        vec![Reply::Items(vec![call(
            "finish_report",
            "inconclusive",
            json!({"note":"No witness found."}),
        )])],
        false,
    )
    .await;
    assert!(
        !run_with(repo, &work, &model.client.config.base_url, &opts)
            .await?
            .status
            .success()
    );
    let calls = model.finish().await;
    assert_eq!(calls.len(), 1);
    let input = calls[0]["input"].to_string();
    assert!(input.contains("EurekaRefutationSolution"));
    assert!(!input.contains("concern.json"));
    let receipt = || -> Result<Value> {
        Ok(serde_json::from_slice(&fs::read(
            work.join("revision-1/proof/tasks/step.json"),
        )?)?)
    };
    let challenge = receipt()?;
    assert_eq!(challenge["refuting"], true);
    assert_eq!(challenge["status"], "inconclusive");
    assert_eq!(challenge["challenge_note"], "No witness found.");
    assert!(challenge["evidence"].is_null());
    assert!(input.contains("previous-draft.txt"));
    let proof_dir = work.join("revision-1/proof");
    let saved = proof_dir.join(challenge["attempt"].as_str().unwrap());
    assert_eq!(
        fs::read(saved.join("template/previous-draft.txt"))?,
        fs::read(proof_dir.join(challenge["seed"].as_str().unwrap()))?
    );
    assert!(!work.join("revision-2").exists());

    // An inconclusive search restores the untouched positive seed. A second
    // stall should be eligible for replanning even with the option enabled.
    let model = Model::new(vec![clipped()], false).await;
    assert!(
        !run_with(repo, &work, &model.client.config.base_url, &opts)
            .await?
            .status
            .success()
    );
    let calls = model.finish().await;
    assert_eq!(calls.len(), 1);
    assert!(
        !calls[0]["input"]
            .to_string()
            .contains("EurekaRefutationSolution")
    );
    assert_eq!(receipt()?["seed"], challenge["seed"]);
    assert!(calls[0]["input"].to_string().contains("challenge.txt"));
    let attempt = receipt()?;
    let template = work
        .join("revision-1/proof")
        .join(attempt["attempt"].as_str().unwrap())
        .join("template");
    assert_eq!(
        fs::read_to_string(template.join("challenge.txt"))?,
        "No witness found."
    );

    // A rejected repair does not retire the previous reduction. The
    // step worker can ask for a different split without losing its draft.
    let draft = format!(
        "import Proofs.Accepted.«base»\n{}",
        step.replace("sorry", "have h := addOne; sorry")
    );
    let handoff = "The remaining equality follows by conversion from addOne.";
    let model = Model::new(
        vec![
            Reply::Items(vec![call(
                "finish_report",
                "try_edit",
                json!({"amend":[{"id":"step","edits":[{"old":"sorry","new":"exact unknownProof"}]}]}),
            )]),
            Reply::Items(vec![
                call(
                    "write_file",
                    "save",
                    json!({"path":"Proofs/Solution.lean","content":draft}),
                ),
                call("request_replan", "handoff", json!({"note":handoff})),
            ]),
        ],
        false,
    )
    .await;
    assert!(
        !run_with(repo, &work, &model.client.config.base_url, &opts)
            .await?
            .status
            .success()
    );
    let calls = model.finish().await;
    assert_eq!(calls.len(), 2);
    assert_eq!(feedback(&calls[0])?["exhausted"], json!(["step"]));
    assert!(calls[0]["tools"].to_string().contains("\"amend\""));
    let tools = calls[1]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["name"] == "request_replan"));
    assert!(!tools.iter().any(|t| t["name"] == "finish_report"));
    assert_eq!(
        feedback(&calls[0])?["unverified_challenges"]["step"],
        "No witness found."
    );
    assert_eq!(receipt()?["status"], "needs_plan");
    assert_eq!(result(&work)?["report"], failed["report"]);
    assert!(!work.join("revision-2/proof").exists());

    let model = Model::new(
        vec![Reply::Items(vec![call(
            "finish_report",
            "split_step",
            json!({
                "amend":[{"id":"step","imports":["base","via"],
                    "edits":[{"old":"exact unknownProof","new":"exact bridge"}]}],
                "add":[{"id":"via","theorem":"bridge","lean":
                    "theorem bridge : Nat.succ 1 = 2 := by rfl\n"}]
            }),
        )])],
        false,
    )
    .await;
    let url = model.client.config.base_url.clone();
    assert!(run_with(repo, &work, &url, &opts).await?.status.success());
    let calls = model.finish().await;
    assert_eq!(calls.len(), 1);
    let prior = feedback(&calls[0])?;
    assert!(prior.get("exhausted").is_none());
    assert_eq!(prior["unverified_challenges"]["step"], "No witness found.");
    assert_eq!(
        prior["unverified_handoffs"]["step"],
        json!({"note":handoff,"draft":draft})
    );
    assert_eq!(
        prior["conditional_proof"],
        TARGET.replace("sorry", "exact addOne.trans successor")
    );
    assert!(prior["lemmas"][1].get("proof_of_negation").is_none());
    let impact: Value =
        serde_json::from_slice(&fs::read(work.join("revision-2/proof/impact.json"))?)?;
    assert_eq!(impact["reused"], json!(["base"]));
    let new_split = work.join("revision-2/decomposition");
    assert_eq!(
        fs::read(new_split.join("conditional/candidate.lean"))?,
        fs::read(work.join("revision-1/decomposition/conditional/candidate.lean"))?
    );
    assert_eq!(
        fs::read_to_string(new_split.join("step.lean"))?,
        step.replace("sorry", "exact bridge")
    );
    assert_eq!(original, fs::read(work.join("proof/report.json"))?);
    // The final graph is replayable without the model or any planning flags.
    assert!(run(repo, &work, &url).await?.status.success());
    assert_eq!(result(&work)?["status"], "verified");
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_new_reduction_can_keep_checked_lemmas_but_never_their_refuted_siblings() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let work = repo.join("work");
    let opts = [
        "--jobs",
        "1",
        "--decompose",
        "2",
        "--challenge-stalled",
        "--max-empty-turns",
        "1",
    ];

    let good = "theorem addOne : (1 : Nat) + 1 = Nat.succ 1 := by sorry\n";
    let mut replies = reviews("faithful");
    replies.push(sketch(json!([
        {"id":"base", "theorem":"addOne", "lean":good},
        {"id":"bad", "theorem":"bad", "lean":"theorem bad : False := by sorry\n", "imports":["base"]}
    ]), &TARGET.replace("sorry", "exact False.elim bad")));
    replies.push(proof(&good.replace("sorry", "rfl")));
    replies.push(clipped());
    let model = Model::new(replies, false).await;
    assert!(
        !run_with(repo, &work, &model.client.config.base_url, &opts)
            .await?
            .status
            .success()
    );
    assert_eq!(model.finish().await.len(), 6);

    let negative = "import Proofs.Challenge\n\ntheorem EurekaRefutation.refutation : ¬ (type_of% @bad) := by exact fun h => h\n";
    let model = Model::new(
        vec![Reply::Items(vec![
            call(
                "write_file",
                "write",
                json!({"path":"Proofs/EurekaRefutationSolution.lean","content":negative}),
            ),
            call("submit", "refutation", json!({})),
        ])],
        false,
    )
    .await;
    assert!(
        !run_with(repo, &work, &model.client.config.base_url, &opts)
            .await?
            .status
            .success()
    );
    let calls = model.finish().await;
    assert_eq!(calls.len(), 1);
    assert!(!calls[0]["input"].to_string().contains("concern.json"));
    assert_eq!(result(&work)?["refuted_lemma"], "bad");
    assert!(!work.join("revision-1").exists());

    // First ask for an ineligible proof, then use the valid one without
    // asking a worker to prove it again. The root still goes through comparator.
    let keep = |id: &str| {
        Reply::Items(vec![call(
            "finish_report",
            id,
            json!({
                "reuse":[id],"lemmas":[],"solution":TARGET.replace("sorry","exact addOne")
            }),
        )])
    };
    let model = Model::new(vec![keep("bad"), keep("base")], false).await;
    let url = model.client.config.base_url.clone();
    assert!(run_with(repo, &work, &url, &opts).await?.status.success());
    let calls = model.finish().await;
    assert_eq!(calls.len(), 2);
    let packet: Value =
        serde_json::from_str(calls[0]["input"][0]["content"][0]["text"].as_str().unwrap())?;
    assert_eq!(
        packet["previous_split"]["lemmas"][1]["proof_of_negation"],
        negative
    );
    assert_eq!(packet["previous_split"]["lemmas"][0]["lean"], good);
    assert!(calls[1]["input"].to_string().contains("cannot reuse bad"));
    let impact: Value =
        serde_json::from_slice(&fs::read(work.join("revision-1/proof/impact.json"))?)?;
    assert_eq!(impact["reused"], json!(["base"]));
    assert_eq!(impact["pending"], json!(["question"]));
    let release = result(&work)?;
    let audit: Value = serde_json::from_slice(&fs::read(release["audit"].as_str().unwrap())?)?;
    assert_eq!(
        audit["targets"],
        json!({"base":["addOne"],"question":["answer"]})
    );
    assert_eq!(audit["targets"], audit["baseline_targets"]);
    assert_eq!(audit["open_evidence"], json!([]));

    // A saved replacement takes precedence over falling back to a direct search.
    assert!(run(repo, &work, &url).await?.status.success());
    assert_ne!(release["audit"], result(&work)?["audit"]);
    assert!(!work.join("fallback").exists());
    fs::write(work.join("revision-1/proof/carried/base.lean"), TARGET)?;
    assert!(!run(repo, &work, &url).await?.status.success());
    assert_eq!(result(&work)?["status"], "error");
    Ok(())
}

fn replay(
    repo: &Path,
    plan: &Path,
    work: &Path,
    id: &str,
    source: &str,
    refute: bool,
) -> Result<Output> {
    let saved = repo.join("candidate.lean");
    fs::write(&saved, source)?;
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_harness"));
    cmd.args(["swarm", "--repo"])
        .arg(repo)
        .arg("--plan")
        .arg(plan)
        .arg("--run")
        .arg(work)
        .args(["--task", id, "--verify-only"])
        .arg(&saved)
        .arg("--packages")
        .arg(env::var_os("HARNESS_PACKAGES").context("set HARNESS_PACKAGES")?)
        .arg("--image")
        .arg(env::var("HARNESS_IMAGE").unwrap_or_else(|_| "eureka-lean:dev".into()))
        .env_remove("DEEPSEEK_API_KEY")
        .env_remove("OPENAI_API_KEY");
    if refute {
        cmd.arg("--refute");
    }
    let out = cmd.output()?;
    eprint!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(out)
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_plan_with_verified_imports_can_still_ask_for_its_first_split() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let plan = repo.join("plan.json");
    let mut puzzle: Value = serde_json::from_slice(&fs::read(&plan)?)?;
    let base = "theorem addOne : (1 : Nat) + 1 = Nat.succ 1 := by sorry\n";
    fs::write(repo.join("base.lean"), base)?;
    let mut task = puzzle["tasks"][0].clone();
    task["id"] = json!("base");
    task["contract"] = json!({"file":"base.lean", "theorems":["addOne"]});
    puzzle["tasks"][0]["depends_on"] = json!(["base"]);
    puzzle["tasks"][0]["imports"] = json!(["base"]);
    puzzle["tasks"].as_array_mut().unwrap().push(task);
    fs::write(plan, serde_json::to_vec(&puzzle)?)?;

    let work = repo.join("work");
    let model = Model::new(reviews("faithful"), false).await;
    assert!(
        run_with(
            repo,
            &work,
            &model.client.config.base_url,
            &["--review-only"]
        )
        .await?
        .status
        .success()
    );
    assert_eq!(model.finish().await.len(), 3);
    let proof_run = work.join("proof");
    let solved = base.replace("sorry", "rfl");
    assert!(
        replay(
            repo,
            &work.join("locked/plan.json"),
            &proof_run,
            "base",
            &solved,
            false
        )?
        .status
        .success()
    );
    let before = fs::read(proof_run.join("report.json"))?;

    // Declining to split must reach the prover, even though the selected
    // revision again starts with a pending root and a verified import.
    let model = Model::new(vec![sketch(json!([]), ""), proof(SOLUTION)], false).await;
    let url = model.client.config.base_url.clone();
    assert!(
        run_with(repo, &work, &url, &["--decompose", "2"])
            .await?
            .status
            .success()
    );
    let calls = model.finish().await;
    assert_eq!(calls.len(), 2);
    let packet: Value =
        serde_json::from_str(calls[0]["input"][0]["content"][0]["text"].as_str().unwrap())?;
    assert_eq!(
        packet["previous_split"]["verified_imports"],
        json!(["base"])
    );
    assert!(!can_challenge(&calls[1]));
    let carried = work.join("revision-1/proof/carried/base.lean");
    assert_eq!(fs::read_to_string(carried)?, solved);
    assert_eq!(fs::read(proof_run.join("report.json"))?, before);
    assert!(run(repo, &work, &url).await?.status.success());
    assert_eq!(result(&work)?["status"], "verified");
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn offline_replay_checks_one_ready_task_without_starting_workers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let work = repo.join("work");
    let plan = repo.join("plan.json");
    let mut puzzle: Value = serde_json::from_slice(&fs::read(&plan)?)?;
    let question = puzzle["tasks"][0].clone();
    let mut tasks = vec![question.clone()];
    // The proof of answer changes from sorry to rfl. It occurs in the
    // definition used by both the new target and the later refutation.
    let witness = "def witness : {n : Nat // 1 + 1 = n} := ⟨2, answer⟩\n";
    for (id, parent, claim) in [
        ("copy", "question", "witness.val = 2"),
        ("wrong", "copy", "witness.val = 3"),
        ("child", "wrong", "False"),
    ] {
        let mut task = question.clone();
        task["id"] = json!(id);
        task["depends_on"] = json!([parent]);
        task["imports"] = json!([parent]);
        let file = format!("{id}.lean");
        task["contract"] = json!({"file":file,"theorems":[id]});
        let prelude = if id == "copy" { witness } else { "" };
        fs::write(
            repo.join(file),
            format!("{prelude}theorem {id} : {claim} := by sorry\n"),
        )?;
        tasks.push(task);
    }
    puzzle["tasks"] = json!(tasks);
    fs::write(&plan, serde_json::to_vec(&puzzle)?)?;

    let check =
        |id: &str, source: &str, refute: bool| replay(repo, &plan, &work, id, source, refute);
    let read =
        |path: &str| -> Result<Value> { Ok(serde_json::from_slice(&fs::read(work.join(path))?)?) };
    let copy = format!(
        "import Proofs.Accepted.«question»\n{witness}theorem copy : witness.val = 2 := rfl\n"
    );
    let waiting = check("copy", &copy, false)?;
    assert!(!waiting.status.success());
    assert!(String::from_utf8(waiting.stderr)?.contains("still needs question"));
    assert!(!work.join("attempts").exists());
    assert!(check("question", SOLUTION, false)?.status.success());
    assert_eq!(
        read("tasks/question.json")?["evidence"]["sha256"],
        digest(SOLUTION.as_bytes())
    );
    assert!(!check("question", SOLUTION, false)?.status.success());
    let previous = read("report.json")?;
    assert_eq!(previous["tasks"]["copy"]["status"], "pending");
    assert_eq!(previous["tasks"]["child"]["status"], "blocked");
    assert!(
        !check("copy", "theorem copy : True := trivial\n", false)?
            .status
            .success()
    );
    let altered = copy.replace("⟨2, answer⟩", "⟨1 + 1, rfl⟩");
    let rejected = check("copy", &altered, false)?;
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8(rejected.stderr)?
            .contains("does not match between challenge and target 'witness'")
    );
    assert_eq!(read("report.json")?, previous);
    assert!(!work.join("tasks/copy.json").exists());
    assert!(check("copy", &copy, false)?.status.success());
    let negative = "import Proofs.Challenge\n\ntheorem EurekaRefutation.refutation : ¬ (type_of% @wrong) := by decide\n";
    assert!(check("wrong", negative, true)?.status.success());
    let report = read("report.json")?;
    let tasks = &report["tasks"];
    assert_eq!(tasks["copy"]["status"], "verified");
    assert_eq!(tasks["wrong"]["status"], "refuted");
    assert_eq!(tasks["wrong"]["refuting"], true);
    assert_eq!(tasks["child"]["status"], "blocked");
    assert!(
        !check("child", "theorem child : False := by sorry", false)?
            .status
            .success()
    );
    for record in tasks.as_object().unwrap().values() {
        assert!(record["model"].is_null());
    }

    let index = work.join("review");
    let out = Command::new(env!("CARGO_BIN_EXE_harness"))
        .args(["swarm", "review", "--repo"])
        .arg(repo)
        .arg("--plan")
        .arg(&plan)
        .arg("--run")
        .arg(&work)
        .arg("--output")
        .arg(&index)
        .output()
        .await?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let review = read("review/index.json")?;
    let totals = &review["totals"];
    assert_eq!(totals["attempts"], 5);
    assert_eq!(totals["turns"], 0);
    assert_eq!(totals["missing_receipts"], 0);
    assert_eq!(totals["verified_contracts"], 2);
    assert!(
        review["tasks"]["copy"]["attempts"]
            .as_object()
            .unwrap()
            .values()
            .any(|a| a["recovery"] == "rejected")
    );
    Ok(())
}

fn reviewed(
    statement: &str,
    source: &str,
    account: &str,
    verdict: &str,
    evidence: &str,
) -> [Reply; 4] {
    let read = |s: &str| Reply::Items(vec![call("finish_report", "read", json!({"note":s}))]);
    [
        Reply::Items(vec![
            call(
                "write_file",
                "draft",
                json!({"path":"Proofs/Solution.lean","content":statement}),
            ),
            call(
                "finish_report",
                "done",
                json!({"note":"Translation ready."}),
            ),
        ]),
        read(account),
        read(source),
        Reply::Items(vec![call(
            "finish_report",
            "check",
            json!({
                "findings":[{"lines":[1,1],"declaration":"Swarm.proposal","verdict":verdict,
                    "evidence":evidence}]
            }),
        )]),
    ]
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn an_ambiguity_reaches_the_new_translator_and_comparison_but_neither_reader() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("q.tex");
    let question = "Is every natural number at least one?";
    fs::write(&source, question)?;
    let work = dir.path().join("run");
    let run = |url: &str| -> Result<Command> {
        let mut cmd = batch(&work, url)?;
        cmd.args(["--library", "core", "--input"])
            .arg(&source)
            .args(["--jobs", "1", "--review-only", "--attempts", "3"]);
        Ok(cmd)
    };
    let objection = "Does the domain include zero?";
    let first = "theorem Swarm.proposal : ∀ n : Nat, 1 ≤ n := by sorry\n";
    let next = "theorem Swarm.proposal : ∀ n : Nat, 0 < n → 1 ≤ n := by sorry\n";
    let mut replies = Vec::from(reviewed(
        first,
        question,
        "All naturals are positive.",
        "inconclusive",
        objection,
    ));
    replies.extend(reviewed(
        next,
        question,
        "Positive naturals are at least one.",
        "inconclusive",
        "Still uncertain.",
    ));
    let model = Model::new(replies, false).await;
    let out = run(&model.client.config.base_url)?.output().await?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let requests = model.finish().await;
    assert_eq!(requests.len(), 8);
    for (i, request) in requests.iter().enumerate() {
        assert_eq!(
            request["input"].to_string().contains(objection),
            matches!(i, 4 | 7)
        );
    }
    let decision = work.join("p001/translation-1/review/decision.json");
    let original = fs::read(&decision)?;
    let outcome = fs::read(work.join("results.json"))?;
    let results: Value = serde_json::from_slice(&outcome)?;
    assert_eq!(results["q.tex"]["verdict"], "inconclusive");
    assert!(!work.join("p001/translation-2/proof").exists());
    assert!(!work.join("p001/translation-3").exists());
    assert!(run("http://127.0.0.1:1")?.status().await?.success());
    assert_eq!(fs::read(decision)?, original);
    assert_eq!(fs::read(work.join("results.json"))?, outcome);
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_draft_the_checker_refuses_goes_back_to_translation() -> Result<()> {
    let right = "theorem Swarm.proposal : (0 : Nat) ≠ 1 := by sorry\n";
    for (draft, reason) in [
        (
            format!("namespace Swarm\n{right}end Swarm\n"),
            "Swarm.proposal [p001] is not a declaration",
        ),
        (
            "def Swarm.proposal : Prop := (0 : Nat) ≠ 1\n".to_string(),
            "missing theorem Swarm.proposal",
        ),
    ] {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("q.tex");
        fs::write(&source, "Is zero equal to one in the natural numbers?")?;
        let work = dir.path().join("work");
        let run = |url: &str, attempts: &str| -> Result<Command> {
            let mut cmd = batch(&work, url)?;
            cmd.args(["--library", "core", "--input"])
                .arg(&source)
                .args(["--jobs", "1", "--review-only", "--attempts", attempts]);
            Ok(cmd)
        };
        let assess = |statement: &str| {
            reviewed(
                statement,
                "Is zero equal to one?",
                "Zero differs from one.",
                "faithful",
                "The answer is negative.",
            )
        };
        let result = || -> Result<Value> {
            Ok(
                serde_json::from_slice::<Value>(&fs::read(work.join("results.json"))?)?["q.tex"]
                    .clone(),
            )
        };
        let model = Model::new(assess(&draft).into_iter().take(1).collect(), false).await;
        let out = run(&model.client.config.base_url, "1")?.output().await?;
        ensure!(!out.status.success());
        assert_eq!(model.finish().await.len(), 1);
        assert_eq!(result()?["status"], "untranslated");
        let old = work.join("p001/translation-1");
        let refusal = fs::read_to_string(old.join("review/refusal.txt"))?;
        assert!(refusal.contains(reason), "{refusal}");

        // The saved refusal needs no second check and reaches the next translator.
        let model = Model::new(assess(right).into(), false).await;
        let out = run(&model.client.config.base_url, "1")?.output().await?;
        ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let calls = model.finish().await;
        assert_eq!(calls.len(), 4);
        for (i, call) in calls.iter().enumerate() {
            let text = call["input"].to_string();
            assert_eq!(text.contains("the final checker refused it"), i == 0);
            assert_eq!(text.contains(reason), i == 0);
        }
        let new = work.join("p001/translation-2/locked/p001.lean");
        assert_eq!(fs::read_to_string(new)?, right);
        assert_eq!(result()?["status"], "reviewed");
        assert!(run("http://127.0.0.1:1", "1")?.status().await?.success());
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn another_seed_can_answer_and_then_no_further_one_starts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("q.tex");
    fs::write(&source, "Is zero equal to one in the natural numbers?")?;
    let work = dir.path().join("work");
    let statement = "theorem Swarm.proposal : (0 : Nat) ≠ 1 := by sorry\n";
    let answer = statement.replace("sorry", "decide");
    let mut replies = vec![];
    for text in [&answer.replace("≠ 1", "≠ 2"), &answer] {
        replies.extend(reviewed(
            statement,
            "Is zero equal to one?",
            "Zero differs from one.",
            "faithful",
            "The answer is negative.",
        ));
        replies.push(proof(text));
    }
    let model = Model::new(replies, false).await;
    let out = batch(&work, &model.client.config.base_url)?
        .args(["--library", "core", "--input"])
        .arg(&source)
        .args(["--jobs", "1", "--attempts", "1", "--seeds", "3"])
        .output()
        .await?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let calls = model.finish().await;
    assert_eq!(calls.len(), 10);
    // The second try has its own name and sees nothing of the first.
    let second = calls[5]["input"].to_string().replace("p001s2", "p001");
    assert_eq!(calls[0]["input"].to_string(), second);
    let results: Value = serde_json::from_slice(&fs::read(work.join("results.json"))?)?;
    assert_eq!(results["q.tex"]["status"], "verified");
    assert_eq!(results["q.tex"]["sha256"], digest(answer.as_bytes()));
    assert!(work.join("p001/translation-1/proof").is_dir());
    assert!(work.join("p001s2/translation-1/proof").is_dir());
    assert!(!work.join("p001s3").exists());
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn a_counterexample_to_an_answer_goes_back_to_translation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("q.tex");
    fs::write(&source, "Is zero equal to one in the natural numbers?")?;
    let work = dir.path().join("work");
    let run = |url: &str| -> Result<Command> {
        let mut cmd = batch(&work, url)?;
        cmd.args(["--library", "core", "--input"])
            .arg(&source)
            .args(["--jobs", "1"]);
        Ok(cmd)
    };
    let wrong = "theorem Swarm.proposal : (0 : Nat) = 1 := by sorry\n";
    let right = "theorem Swarm.proposal : (0 : Nat) ≠ 1 := by sorry\n";
    let assess = |statement: &str, account: &str| {
        reviewed(
            statement,
            "Is zero equal to one?",
            account,
            "faithful",
            "A proof would decide this equality.",
        )
    };
    let mut replies = Vec::from(assess(wrong, "Zero equals one."));
    replies.push(Reply::Items(vec![call(
        "flag_finding",
        "flag",
        json!({
            "path":"q.tex","line":1,"claim":"The proposed answer is false.",
            "evidence":"Zero differs from every successor.","assumptions":"Natural numbers.",
            "counterexample":true
        }),
    )]));
    let negation = "import Proofs.Challenge\n\n-- Private refutation memo\ntheorem EurekaRefutation.refutation : ¬ (type_of% @Swarm.proposal) := by decide\n";
    replies.push(Reply::Items(vec![
        call(
            "write_file",
            "negate",
            json!({"path":"Proofs/EurekaRefutationSolution.lean","content":negation}),
        ),
        call("submit", "negative", json!({})),
    ]));
    replies.extend(assess(right, "Zero differs from one."));
    replies.push(proof(&right.replace("sorry", "decide")));
    let model = Model::new(replies, false).await;
    let out = run(&model.client.config.base_url)?.output().await?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let calls = model.finish().await;
    assert_eq!(calls.len(), 11);
    assert!(can_challenge(&calls[4]));
    assert!(!can_challenge(&calls[5]));
    for (i, request) in calls.iter().enumerate() {
        let text = request["input"].to_string();
        assert_eq!(text.contains("counterexample.txt"), i == 6);
        assert!(!text.contains("Private refutation memo"));
    }
    let read =
        |file: &str| -> Result<Value> { Ok(serde_json::from_slice(&fs::read(work.join(file))?)?) };
    let old = work.join("p001/translation-1");
    let new = work.join("p001/translation-2");
    let first = read("p001/translation-1/proof/tasks/p001.json")?;
    assert_eq!(first["status"], "refuted");
    assert_eq!(
        read("p001/translation-1/refuted.json")?,
        json!({"run":"proof", "sha256": digest(negation.as_bytes())})
    );
    let second = read("p001/translation-2/draft/tasks/p001.json")?;
    let attempt = new.join("draft").join(second["attempt"].as_str().unwrap());
    assert_eq!(
        fs::read_to_string(attempt.join("template/counterexample.txt"))?,
        negation
    );
    assert_eq!(fs::read_to_string(old.join("locked/p001.lean"))?, wrong);
    assert_eq!(fs::read_to_string(new.join("locked/p001.lean"))?, right);
    let result = read("results.json")?["q.tex"].clone();
    assert_eq!(result["status"], "verified");
    assert_eq!(
        result["sha256"],
        digest(right.replace("sorry", "decide").as_bytes())
    );
    assert_eq!(
        Path::new(result["decision"].as_str().unwrap()),
        new.join("review/decision.json")
    );
    let offline = "http://127.0.0.1:1";
    assert!(
        run(offline)?
            .args(["--review-only", "--attempts", "1"])
            .status()
            .await?
            .success()
    );
    assert_eq!(
        read("results.json")?["q.tex"]["decision"],
        result["decision"]
    );
    fs::write(
        old.join("proof")
            .join(first["evidence"]["candidate"].as_str().unwrap()),
        right,
    )?;
    assert!(!run(offline)?.status().await?.success());
    assert_eq!(read("results.json")?["q.tex"]["status"], "error");
    Ok(())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn bedrock_routes_preserve_statement_review_and_the_lean_release_check() -> Result<()> {
    use responses::Wire;
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("p.tex");
    fs::write(&source, SOURCE)?;
    let statement = TARGET.replace("answer", "Swarm.proposal");
    let solution = SOLUTION.replace("answer", "Swarm.proposal");

    for (wire, flag) in [(Wire::Chat, "chat"), (Wire::Converse, "converse")] {
        let work = dir.path().join(flag);
        let turns = reviewed(
            &statement,
            SOURCE,
            "One plus one is two in Nat.",
            "faithful",
            "The sum is over natural numbers.",
        );
        let replies = turns
            .into_iter()
            .chain([proof(&solution)])
            .map(|turn| {
                let Reply::Items(calls) = turn else {
                    panic!("expected tool calls")
                };
                model_fixture::tool_turn(wire, calls)
            })
            .collect();
        let model = Model::on_wire(wire, replies, false).await;
        let out = batch(&work, &model.client.config.base_url)?
            .args(["--wire-api", flag, "--model", "proof-model"])
            .args([
                "--library",
                "core",
                "--jobs",
                "1",
                "--proof-tokens",
                "10",
                "--input",
            ])
            .arg(&source)
            .output()
            .await?;
        ensure!(
            out.status.success(),
            "{flag}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let requests = model.finish().await;
        assert_eq!(requests.len(), 5);
        assert!(!requests[1]["messages"].to_string().contains(SOURCE));
        assert!(requests[2]["messages"].to_string().contains(SOURCE));
        let release: Value = serde_json::from_slice(&fs::read(work.join("results.json"))?)?;
        let proof = &release["p.tex"];
        assert_eq!(proof["status"], "verified");
        assert_eq!(proof["sha256"], digest(solution.as_bytes()));
        let audit: Value = serde_json::from_slice(&fs::read(proof["audit"].as_str().unwrap())?)?;
        assert_eq!(audit["open_evidence"], json!([]));
    }
    Ok(())
}
