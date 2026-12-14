use super::*;
use harness::campaign::checkpoint;

fn session(run: &Path, subdir: &str, role: &str, workflow: &str) -> Result<()> {
    let dir = run.join(subdir);
    fs::create_dir_all(&dir)?;
    checkpoint(
        &dir.join("routing.json"),
        &json!({"role":role,"model":"model"}),
    )?;
    checkpoint(
        &dir.join("result.json"),
        &json!({
            "turns":3,"workflow":workflow,"termination":"turn_limit","status":"failed",
            "usage":{"input_tokens":100, "cached_input_tokens":90,
                "output_tokens":20,"reasoning_tokens":16}
        }),
    )
}

fn question(path: &Path, goal: &str) -> Result<()> {
    let review = path.join("review");
    fs::create_dir_all(review.join("packet"))?;
    fs::create_dir(path.join("locked"))?;
    fs::File::create(path.join("batch.lock"))?;
    fs::write(path.join("image"), "image")?;
    fs::write(path.join("locked/q.lean"), "theorem q : True := by sorry")?;
    checkpoint(&path.join("started.json"), &0)?;
    checkpoint(
        &path.join("results.json"),
        &json!({"q":{"status":"unproved"}}),
    )?;
    checkpoint(&path.join("proof-budget.json"), &json!({"limit":1000}))?;
    let source = json!({"goal":goal,"passages":["Prove True"],"revision":"a".repeat(40)});
    let blind = json!({"targets":["q"],"declarations":[{"name":"q","type":"True"}]});
    checkpoint(&review.join("packet/source.json"), &source)?;
    checkpoint(&review.join("packet/blind.json"), &blind)?;
    checkpoint(
        &review.join("decision.json"),
        &json!({
            "task":"q","declaration":"q","source_revision":source["revision"],
            "source_sha256":source_fingerprint(&source)?,
            "card":{"reader":"reader","statement_sha256":fingerprint(&blind)?,"readback":"True"},
            "reviewer":"checker","verdict":"faithful","rationale":"Same proposition."
        }),
    )
}

#[test]
fn compare_different_hints_only_on_the_same_stopped_reviewed_problem() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (a, c) = (tmp.path().join("a"), tmp.path().join("c"));
    question(&a, "Prove q")?;
    question(&c, "Use True.intro")?;
    let pair = || {
        compare(Args {
            runs: vec![a.clone(), c.clone()],
            rates: None,
        })
    };
    assert_eq!(pair()?["runs"].as_array().unwrap().len(), 2);
    let lock = fs::File::open(c.join("batch.lock"))?;
    lock.try_lock()?;
    assert!(pair().is_err());
    drop(lock);
    checkpoint(&c.join("proof-budget.json"), &json!({"limit":1001}))?;
    assert!(pair().is_err());
    checkpoint(&c.join("proof-budget.json"), &json!({"limit":1000}))?;
    assert!(pair().is_ok());
    fs::write(c.join("locked/q.lean"), "theorem q : False := by sorry")?;
    assert!(pair().is_err());
    checkpoint(
        &a.join("review/packet/blind.json"),
        &json!({"targets":["other"]}),
    )?;
    assert!(measure(&a, None).is_err());
    Ok(())
}

#[test]
fn count_all_model_work_including_failed_repairs_but_exclude_the_readers() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let run = tmp.path();
    session(run, "review/reader", "Reader", "review")?;
    session(run, "mathematics", "Mathematician", "outline")?;
    session(run, "mathematics/critique", "Reviewer", "check_outline")?;
    session(run, "mathematics/peers/1", "Peer", "answer_question")?;
    session(run, "planner-1", "Planner", "decompose")?;
    session(
        run,
        "planner-1/attempt/store/pool/attempts/1",
        "Lead",
        "autoformalize",
    )?;
    fs::File::create(run.join("planner-1/candidate.log"))?;
    let proof = run.join("revision-1/proof");
    let pool = "revision-1/proof/attempts/task/store/pool/attempts";
    session(run, &format!("{pool}/1"), "Lead", "autoprove")?;
    session(run, &format!("{pool}/2"), "Helper", "autoprove")?;
    fs::create_dir(run.join(pool).join("3"))?;
    fs::File::create(proof.join("swarm.lock"))?;
    checkpoint(
        &proof.join("report.json"),
        &json!({
            "plan_sha256":"hash","revision":"a","tasks":{
                "base":{"status":"verified"},"step":{"status":"refuted"}
            }
        }),
    )?;
    checkpoint(
        &proof.join("impact.json"),
        &json!({"to":"hash","reused":["base"]}),
    )?;
    let mut work = Work::default();
    work.proof_search(run, run)?;
    assert_eq!(work.sessions.total.turns, 21);
    assert_eq!(work.sessions.total.usage.output_tokens, 140);
    assert_eq!(
        work.sessions.by_model["model"]["Peer/answer_question"].turns,
        3
    );
    assert_eq!(
        work.sessions.by_model["model"]["Reviewer/check_outline"].turns,
        3
    );
    assert_eq!(work.sessions.unfinished_sessions, 1);
    assert_eq!(work.failed_checks, 1);
    let graph = &work.proof_graphs[Path::new("revision-1/proof")];
    assert_eq!(graph.tasks["step"], Status::Refuted);
    assert_eq!(graph.reused, ["base"]);
    assert!(work.sessions.estimate(&BTreeMap::new()).is_err());
    let prices = serde_json::from_value(json!({"model":{"input":1.0,"cached":0.1,"output":2.0}}))?;
    assert!((work.sessions.estimate(&prices)? - 413.0 / 1e6).abs() < 1e-12);
    Ok(())
}

#[test]
fn measure_the_last_translation_and_count_work_spent_on_earlier_answers() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let run = tmp.path();
    question(run, "Prove q")?;
    let first = run.join("p001/translation-1");
    let last = run.join("p001/translation-2");
    fs::create_dir_all(&first)?;
    fs::create_dir_all(&last)?;
    fs::rename(
        run.join("proof-budget.json"),
        run.join("p001/proof-budget.json"),
    )?;
    fs::rename(run.join("review"), last.join("review"))?;
    fs::rename(run.join("locked"), last.join("locked"))?;
    fs::rename(last.join("locked/q.lean"), last.join("locked/p001.lean"))?;
    let decision = last.join("review/decision.json");
    let mut review: Value = read(&decision)?;
    review["task"] = json!("p001");
    checkpoint(&decision, &review)?;
    let outcome = |file: &Path| {
        checkpoint(
            &run.join("results.json"),
            &json!({"q.tex":{"status":"unproved","decision":file}}),
        )
    };
    for dir in [&first, &last] {
        session(
            dir,
            "draft/attempts/run/store/pool/attempts/1",
            "Lead",
            "autoformalize",
        )?;
        fs::File::create(dir.join("draft/swarm.lock"))?;
        session(dir, "review/source-reader-1", "Reader", "review")?;
        session(dir, "mathematics", "Mathematician", "outline")?;
    }
    session(&first, "revision-1/planner-1", "Planner", "decompose")?;
    outcome(&decision)?;
    let (q, result) = measure(run, None)?;
    assert_eq!(q.output_limit, 1000);
    assert_eq!(result["preparation"]["total"]["turns"], 12);
    assert_eq!(result["work"]["total"]["turns"], 9);
    assert_eq!(result["work"]["total"]["usage"]["output_tokens"], 60);
    outcome(&first.join("review/decision.json"))?;
    assert!(measure(run, None).is_err());
    Ok(())
}
