use super::*;
use crate::swarm::latex::decompose::{Plan, Task};
use tempfile::tempdir;

fn config() -> Value {
    json!({
        "provider":"worker", "model":"deepseek-flash", "effort":"high",
        "max_turns":10,"max_output_tokens":8192
    })
}

#[test]
fn outline_effort_is_scoped_to_the_worker_review() -> Result<()> {
    use crate::swarm::latex::Batch;
    use clap::Parser;

    let batch = Batch::try_parse_from([
        "latex",
        "--packages",
        "lib",
        "--input",
        "q",
        "--run",
        "out",
        "--wire-api",
        "chat",
        "--no-bearer-auth",
        "--effort",
        "",
        "--model",
        "worker",
    ])?;
    let dir = tempdir()?;
    let file = dir.path().join("planner.json");
    let claim = Claim {
        repo: dir.path(),
        plan: &file,
        id: "q",
        runtime: &batch.workers.runtime,
    };
    let parse = |args: &Value| {
        fs::write(&file, serde_json::to_vec(args)?)?;
        Settings::read(file.to_str().unwrap())
    };
    let mut args = config();
    args["outline_review_turns"] = json!(8);
    let original = parse(&args)?;
    assert_eq!(serde_json::to_value(&original)?, args);
    let body = |client: harness::responses::Client| client.body("", &[], &[], None);
    let worker = body(claim.runtime.model_client()?);
    assert!(worker.get("reasoning_effort").is_none());
    assert_eq!(body(original.review_client(&claim)?), worker);
    args["outline_review_effort"] = json!("high");
    let settings = parse(&args)?;
    assert_eq!(body(settings.client(&claim)?)["reasoning_effort"], "high");
    let mut expected = worker.clone();
    expected["reasoning_effort"] = json!("high");
    assert_eq!(body(settings.review_client(&claim)?), expected);
    assert_eq!(body(claim.runtime.model_client()?), worker);
    args["effort"] = json!("low");
    let mixed = parse(&args)?;
    assert_eq!(body(mixed.client(&claim)?)["reasoning_effort"], "low");
    assert_eq!(body(mixed.review_client(&claim)?), expected);
    args["outline_review_effort"] = json!(" ");
    assert!(parse(&args).is_err());
    Ok(())
}

#[test]
fn search_and_session_limits_are_explicit_per_question() -> Result<()> {
    let dir = tempdir()?;
    let file = dir.path().join("planner.json");
    let parse = |value: &Value| {
        fs::write(&file, serde_json::to_vec(value)?)?;
        Settings::read(file.to_str().unwrap())
    };
    let mut args = config();
    assert!(parse(&args)?.requested("q.tex", 0));
    assert!(!parse(&args)?.requested("q.tex", 1));
    args["max_sessions"] = json!(2);
    args["questions"] = json!(["q.tex"]);
    args["library_index"] = "db".into();
    let settings = parse(&args)?;
    assert_eq!(
        settings.library_index.as_deref(),
        Some(dir.path().join("db").as_path())
    );
    assert!(!settings.requested("other.tex", 0));
    assert!(settings.requested("q.tex", 1));
    assert!(!settings.requested("q.tex", 2));
    for (key, value) in [
        ("provider", json!("unknown")),
        ("max_turns", json!(0)),
        ("max_output_tokens", json!(0)),
        ("max_sessions", json!(0)),
        ("lean_experiments", json!(0)),
        ("outline_review_turns", json!(0)),
        ("outline_review_effort", json!("high")),
        ("peer_questions", json!({"max_calls":0,"max_turns":1})),
        ("peer_questions", json!({"max_calls":1,"max_turns":0})),
        (
            "peer_questions",
            json!({"max_calls":1,"max_turns":2,"model":"other"}),
        ),
        ("api_key", Value::Null),
        ("model", json!(" ")),
        ("effort", json!("")),
        ("web_search", json!({"max_calls":1})),
        ("deepseek_papers", json!({"max_calls":0,"before_year":2026})),
        ("deepseek_papers", json!({"max_calls":1,"before_year":1900})),
        (
            "deepseek_papers",
            json!({"max_calls":1,"before_year":2026,"url":"other"}),
        ),
    ] {
        let mut bad = args.clone();
        bad[key] = value;
        assert!(parse(&bad).is_err(), "{key}");
    }
    args["provider"] = "openai".into();
    for domain in [
        "",
        "a.",
        "https://a",
        "a-b/lean",
        "a..b",
        "-x.y",
        "a.-",
        "a.y-",
        "local:82",
    ] {
        args["web_search"] = json!({"max_calls":1,"allowed_domains":[domain]});
        assert!(parse(&args).is_err(), "{domain}");
    }
    args["web_search"] = json!({"max_calls":1,"allowed_domains":["example.org"]});
    assert!(parse(&args)?.web_search.is_some());
    Ok(())
}

#[test]
fn a_strategy_proposal_must_pass_the_same_checks_as_a_workers_plan() -> Result<()> {
    let plan = Plan {
        revision: "a".repeat(40),
        profile: Default::default(),
        coverage: vec![],
        tasks: vec![
            Task::draft("root".into(), "q.tex".into(), "Prove".into())
                .with_contract("theorem Swarm.proposal (n : Nat) : n + 0 = n := by sorry".into()),
        ],
    };
    let planner = Planner {
        root: "root",
        original: &plan,
        limit: 1,
        prior: None,
        lean: Default::default(),
        rejected: Default::default(),
    };
    assert_eq!(planner.question()?, "q.tex");
    let question = "Show that adding zero changes every natural number.";
    let form = Mathematics {
        tools: Research::default(),
        planner: &planner,
        question,
    };
    assert!(matches!(form.kind(), ReportKind::Mathematics(_)));
    assert_eq!(form.schema()["required"], json!(["outline"]));
    assert_eq!(
        form.schema()["properties"]["correspondence"]["type"],
        "object"
    );
    let mut objection = json!({"outline":"", "correspondence":{
        "source":"changes every natural number", "lean":"n + 0 = n",
        "difference":"At n = 0 the proposed equality holds and the requested inequality fails."
    }});
    form.accept(objection.clone())?;
    for field in ["source", "lean", "difference"] {
        let original = objection["correspondence"][field].take();
        objection["correspondence"][field] =
            if field == "difference" { " " } else { "absent" }.into();
        assert!(form.accept(objection.clone()).is_err());
        objection["correspondence"][field] = original;
    }
    assert_eq!(
        form.schema()["properties"]["proposal"]["required"],
        json!(["lemmas", "solution"])
    );
    assert_eq!(
        form.schema()["properties"]["proposal"]["properties"],
        planner.schema()["properties"]
    );
    let skip = json!({"outline":""});
    assert_eq!(form.accept(skip.clone())?, skip.to_string());
    let outline = json!({"outline":"Try an induction.", "proposal":{"lemmas":[]}});
    assert_eq!(
        form.accept(outline)?,
        json!({"outline":"Try an induction."}).to_string()
    );
    let lemma =
        json!({"id":"step","theorem":"aux","lean":"theorem aux (n : Nat) : n+0=n := by sorry"});
    let solution = "theorem Swarm.proposal (n : Nat) : n + 0 = n := aux n";
    let packet = json!({"outline":"Use the right identity", "proposal":{"lemmas":[lemma],"solution":solution}});
    let checked: Advice = serde_json::from_str(&form.accept(packet.clone())?)?;
    assert_eq!(checked.proposal.unwrap().lemmas.len(), 1);
    let prose = format!("Try applying the induction hypothesis.\n{packet}");
    let reply = form.accept(form.text_args(&prose).unwrap())?;
    assert_eq!(
        serde_json::from_str::<Value>(&reply)?,
        json!({"outline":prose})
    );
    for bad in [
        json!({"outline":"","correspondence":{"source":"zero"}}),
        json!({"outline":"","root":"overwrite"}),
        json!({"outline":"","proposal":{"lemmas":[lemma]}}),
        json!({"outline":"","proposal":{"lemmas":[lemma,lemma],"solution":solution}}),
        json!({"outline":"","proposal":{"lemmas":[],"reuse":["unverified"],"solution":solution}}),
    ] {
        assert!(form.accept(bad).is_err());
    }
    let only_advice = Planner {
        limit: 0,
        ..planner
    };
    let form = Mathematics {
        tools: Research::default(),
        planner: &only_advice,
        question,
    };
    assert!(form.schema()["properties"].get("proposal").is_none());
    assert!(form.accept(packet).is_err());
    Ok(())
}

#[tokio::test]
async fn resume_counts_interrupted_consultations_and_preserves_separate_objections() -> Result<()> {
    let dir = tempdir()?;
    let root = dir.path();
    let settings: Settings = serde_json::from_value(config())?;
    let target = Target {
        id: "root".into(),
        hash: "a".repeat(64),
        plan: root.join("plan.json"),
        notes: None,
    };
    let files = ReviewFiles {
        decision: root.join("review.json"),
        translator_findings: None,
        strategy_findings: vec![],
    };
    let mut reviewed = Reviewed::new(root, &target, files, None);
    let stop = CancellationToken::new();
    let path = root.join("mathematics");
    assert!(reviewed.visit(root, &stop).await?.is_none());
    Session::reserve(&path, &target.hash, &settings, "context")?;
    assert!(Session::reserve(&path, &target.hash, &settings, "context").is_err());
    assert!(Session::restore(&path, "another").is_err());
    assert!(reviewed.visit(root, &stop).await?.is_none());
    assert_eq!(reviewed.used, 1);
    assert!(!settings.requested("q.tex", reviewed.used));
    let result = path.join("result.json");
    fs::write(&result, r#"{"status":"failed"}"#)?;
    assert!(reviewed.visit(root, &stop).await?.is_none());
    let old = json!({"outline":"Induct on n","correspondence":"None detected."});
    let receipt = json!({"status":"reported","note":old.to_string()});
    fs::write(&result, serde_json::to_vec(&receipt)?)?;
    reviewed.visit(root, &stop).await?;
    assert_eq!(reviewed.advice(), Some("Induct on n"));
    assert!(reviewed.files.strategy_findings.is_empty());
    let note = json!({"outline":"Induct on n","correspondence":{
        "source":"at most n", "lean":"i < n", "difference":"The draft drops the endpoint."
    }});
    let receipt = json!({"status":"reported","note":note.to_string()});
    fs::write(&result, serde_json::to_vec(&receipt)?)?;
    for _ in 0..2 {
        reviewed.visit(root, &stop).await?;
        assert_eq!(reviewed.used, 1);
        assert_eq!(reviewed.advice(), Some("Induct on n"));
        assert_eq!(
            reviewed.files.strategy_findings,
            std::slice::from_ref(&result)
        );
        let next = root.join("revision-1");
        if !next.exists() {
            Session::reserve(
                &next.join("mathematics"),
                &target.hash,
                &settings,
                "revised",
            )?;
        }
        reviewed.visit(&next, &stop).await?;
        assert_eq!(reviewed.used, 2);
        assert_eq!(reviewed.retire_outline().as_deref(), Some("Induct on n"));
        assert!(reviewed.advice().is_none());
        assert_eq!(
            reviewed.files.strategy_findings,
            std::slice::from_ref(&result)
        );
    }
    fs::write(path.join("packet.json"), "different")?;
    assert!(reviewed.visit(root, &stop).await.is_err());
    Ok(())
}

#[test]
fn an_outline_review_can_only_append_an_observation_to_the_same_argument() -> Result<()> {
    let form = Observation::Review(LeanTools::default());
    let instructions = form.kind();
    let ReportKind::OutlineReview(tools) = instructions else {
        panic!()
    };
    assert!(tools.library.is_none() && tools.experiments.is_none());
    assert!(form.accept(json!({"lemmas":[]})).is_err());
    assert_eq!(form.accept(json!({"note":""}))?, "");
    assert!(form.accept(json!({"note":"x".repeat(32769)})).is_err());
    let note = "The proposed lower bound fails at zero.";
    assert_eq!(form.accept(form.text_args(note).unwrap())?, note);
    let dir = tempdir()?;
    let packet = dir.path().join("critique");
    fs::create_dir(&packet)?;
    let outline = "Use induction.";
    fs::write(
        packet.join("packet.json"),
        json!({"idea":outline}).to_string(),
    )?;
    let append = || critique::annotate(dir.path(), outline);
    assert_eq!(append()?, outline);
    for receipt in [
        json!({"status":"failed"}),
        json!({"status":"reported","note":""}),
    ] {
        fs::write(packet.join("result.json"), receipt.to_string())?;
        assert_eq!(append()?, outline);
    }
    fs::write(
        packet.join("result.json"),
        json!({"status":"reported","note":note}).to_string(),
    )?;
    let advice = append()?;
    assert!(advice.starts_with(outline) && advice.ends_with(note));
    assert!(advice.contains("unverified"));
    assert!(critique::annotate(dir.path(), "Different argument").is_err());
    Ok(())
}

#[test]
fn a_review_out_of_turns_keeps_the_last_completed_lean_experiment() -> Result<()> {
    let dir = tempdir()?;
    let review = dir.path().join("critique");
    fs::create_dir(&review)?;
    fs::write(review.join("packet.json"), r#"{"idea":"Lower bound"}"#)?;
    let result = review.join("result.json");
    let exhausted = r#"{"status":"failed","termination":"turn_limit"}"#;
    fs::write(&result, exhausted)?;
    let advice = || critique::annotate(dir.path(), "Lower bound");
    assert_eq!(advice()?, "Lower bound");

    let log = review.join("trace.jsonl");
    let trace = harness::trace::Trace::open(&log)?;
    let trial = |code: &str, output: &str, error: bool| {
        trace.event(
            "review",
            "tool",
            json!({
                "name":"lean_experiment", "arguments":json!({"code":code}).to_string(),
                "output":output, "error":error
            }),
        );
    };
    trial("#eval 2", "2", false);
    trial("#eval 9 - 8", "1", false);
    trial("unavailable", "unknown tool", true);
    trace.event("review", "tool_start", json!({"name":"lean_experiment"}));
    trace.event("review", "model", json!({"text":"no verdict"}));
    trace.check()?;
    let saved = advice()?;
    assert!(saved.starts_with("Lower bound") && saved.contains("unverified"));
    assert!(saved.ends_with("#eval 9 - 8\nCompiler output\n1"));
    assert!(!saved.contains("#eval 2"));
    assert_eq!(advice()?, saved);
    assert!(critique::annotate(dir.path(), "Other argument").is_err());

    for receipt in [
        r#"{"status":"reported","note":""}"#,
        r#"{"status":"failed","termination":"cancelled"}"#,
    ] {
        fs::write(&result, receipt)?;
        assert_eq!(advice()?, "Lower bound");
    }
    fs::write(&result, exhausted)?;
    trial("#eval 0", &"0".repeat(32768), false);
    assert_eq!(advice()?, "Lower bound");
    Ok(())
}
