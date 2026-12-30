use super::*;
use crate::{
    model_fixture::{Model, Reply, call, message},
    tools::{Finish, FinishReport, LeanCheck, ReadFile, Role, Submit, WriteFile},
    workflow::Workflow,
};
use std::fs;
use tempfile::TempDir;

const TASK: &str = "Prove the equality in Main.lean";
const RULES: &str = "Preserve the supplied statement.";
const PROOF: &str = "theorem count : 1 + 1 = 2 := rfl\n";

struct Attempt {
    dir: TempDir,
    ctx: Ctx,
    config: AgentConfig,
}
impl Attempt {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let ctx = crate::tool_fixture::context(dir.path()).await;
        let config = AgentConfig {
            max_turns: 4,
            cache_dir: None,
            capture_requests: true,
            dont_give_up: false,
            max_empty_turns: 0,
            remind_at_limit: false,
        };
        Self { dir, ctx, config }
    }
    async fn run(&self, model: &Model, tools: &[Arc<dyn Tool>]) -> Outcome {
        run(&model.client, &self.config, RULES, TASK, tools, &self.ctx).await
    }
    fn events(&self) -> Vec<Value> {
        fs::read_to_string(self.dir.path().join("trace.jsonl"))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
    fn capture(&self, path: &str) -> Value {
        serde_json::from_slice(&fs::read(self.ctx.artifacts.join(path)).unwrap()).unwrap()
    }
}

#[tokio::test]
async fn tool_calls_preserve_order_errors_usage_and_the_first_terminal_action() {
    let attempt = Attempt::new().await;
    let model = Model::new(vec![Reply::Items(vec![
        call("missing","unknown",json!({})),
        json!({"type":"function_call","call_id":"bad-json","name":"read_file","arguments":"{"}),
        call("write_file","bad-path",json!({"path":"Other.lean","content":PROOF})),
        call("write_file","write",json!({"path":"Main.lean","content":PROOF})),
        call("read_file","read",json!({"path":"Main.lean","start_byte":0})),
    ]), Reply::Items(vec![message("ready"),call("submit","done",json!({"note":"checked locally"})),
                          call("write_file","too-late",json!({"path":"Main.lean","content":"oops"}))])],false).await;
    let outcome = attempt
        .run(
            &model,
            &[Arc::new(ReadFile), Arc::new(WriteFile), Arc::new(Submit)],
        )
        .await;
    assert_eq!(outcome.termination, Termination::Submitted);
    assert!(outcome.error.is_none());
    assert_eq!(
        (
            outcome.turns,
            outcome.usage.input_tokens,
            outcome.usage.output_tokens
        ),
        (2, 22, 14)
    );
    assert_eq!(outcome.last_message.as_deref(), Some("ready"));
    assert_eq!(
        fs::read_to_string(attempt.ctx.root.join("Main.lean")).unwrap(),
        PROOF
    );
    let requests = model.finish().await;
    assert_eq!(requests[1], attempt.capture("request-0002.json"));
    assert_eq!(requests[0]["instructions"], RULES);
    let history = requests[1]["input"].as_array().unwrap();
    assert!(history[1..6].iter().all(|i| i["type"] == "function_call"));
    let outputs = &history[6..];
    assert_eq!(
        outputs
            .iter()
            .map(|i| i["call_id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["unknown", "bad-json", "bad-path", "write", "read"]
    );
    for i in &outputs[..3] {
        assert!(i["output"].as_str().unwrap().starts_with("ERROR:"));
    }
    assert_eq!(outputs[4]["output"], format!("[end of file]\n{PROOF}"));
    let events = attempt.events();
    for kind in ["tool_start", "tool"] {
        let calls: Vec<_> = events
            .iter()
            .filter(|e| e["event"] == kind)
            .map(|e| (e["call_id"].as_str().unwrap(), e["turn"].as_u64()))
            .collect();
        assert_eq!(
            calls,
            [
                ("unknown", Some(1)),
                ("bad-json", Some(1)),
                ("bad-path", Some(1)),
                ("write", Some(1)),
                ("read", Some(1)),
                ("done", Some(2))
            ],
            "{kind}"
        );
    }
    let partial_trace: Vec<Value> = events
        .iter()
        .filter(|e| matches!(e["event"].as_str(), Some("tool_start" | "tool")))
        .filter(|e| matches!(e["call_id"].as_str(), Some("read" | "done")))
        .map(|e| {
            json!({"event":e["event"], "attempt":e["attempt"], "turn":e["turn"],
                   "call_id":e["call_id"], "name":e["name"]})
        })
        .collect();
    let expected: Vec<Value> = include_str!("../../contracts/v1/tool-turns.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(partial_trace, expected);
}

struct Reading;
impl Report for Reading {
    fn description(&self) -> &str {
        "Give the theorem"
    }
    fn schema(&self) -> Value {
        json!({"type":"object","required":["statement"]})
    }
    fn accept(&self, args: Value) -> Result<String> {
        Ok(args["statement"]
            .as_str()
            .context("missing theorem")?
            .to_owned())
    }
}

#[tokio::test]
async fn a_report_cannot_use_the_last_workers_tokens_again() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let ledger = dir.path().join("proof-budget.json");
    let mut model = Model::new(
        vec![Reply::Items(vec![call(
            "finish_report",
            "wrong",
            json!({}),
        )])],
        false,
    )
    .await;
    model.client.budget = crate::budget::OutputBudget::open(ledger, Some(7))?;
    let error = report(
        &model.client,
        3,
        "Read",
        TASK,
        &Reading,
        dir.path(),
        &CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert!(error.is::<crate::budget::Exhausted>());
    assert_eq!(model.finish().await.len(), 1);
    let receipt: Value = serde_json::from_slice(&fs::read(dir.path().join("result.json"))?)?;
    assert_eq!(receipt["termination"], "output_limit");
    assert_eq!(receipt["turns"], 1);
    Ok(())
}

#[tokio::test]
async fn a_reader_can_only_report_and_can_repair_a_malformed_report() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let model = Model::new(
        vec![
            Reply::Items(vec![
                call("submit", "submit", json!({})),
                call("lean_check", "check", json!({})),
                call("search_library", "lookup", json!({"query":"example"})),
                call("finish_report", "missing", json!({})),
            ]),
            Reply::Items(vec![call(
                "finish_report",
                "read",
                json!({"statement":"∀ x, x = x"}),
            )]),
        ],
        false,
    )
    .await;
    let note = report(
        &model.client,
        2,
        "Read",
        "blind packet",
        &Reading,
        dir.path(),
        &CancellationToken::new(),
    )
    .await?;
    assert_eq!(note, "∀ x, x = x");
    let requests = model.finish().await;
    assert_eq!(requests.len(), 2);
    let first = &requests[0];
    assert_eq!(first["instructions"], "Read");
    assert_eq!(first["input"].as_array().unwrap().len(), 1);
    assert_eq!(first["input"][0]["content"][0]["text"], "blind packet");
    let tools = first["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "finish_report");
    assert_eq!(tools[0]["parameters"], Reading.schema());
    let feedback = requests[1]["input"].to_string();
    assert_eq!(feedback.matches("unknown tool").count(), 3);
    assert!(feedback.contains("missing theorem"));
    let result: Value = serde_json::from_slice(&fs::read(dir.path().join("result.json"))?)?;
    assert_eq!(result["note"], note);
    assert_eq!(result["submitted"], false);
    assert_eq!(result["status"], "reported");
    assert_eq!(result["usage"]["input_tokens"], 22);
    assert_eq!(fs::read_dir(dir.path())?.count(), 3);
    let route: Value = serde_json::from_slice(&fs::read(dir.path().join("routing.json"))?)?;
    assert_eq!(route, json!({"role":"Reader", "model":"proof-model"}));
    Ok(())
}

struct Excerpt;
impl Report for Excerpt {
    fn reference(&self) -> Option<&dyn Reference> {
        Some(self)
    }
    fn description(&self) -> &str {
        Reading.description()
    }
    fn schema(&self) -> Value {
        Reading.schema()
    }
    fn accept(&self, args: Value) -> Result<String> {
        Reading.accept(args)
    }
}
impl Reference for Excerpt {
    fn spec(&self) -> crate::beam::ToolSpec {
        crate::beam::ToolSpec {
            name: "read_expression".into(),
            description: "Read a declaration.".into(),
            input_schema: json!({"type":"object"}),
            read_only: true,
        }
    }
    fn read(&self, args: Value) -> Result<String> {
        Ok(format!("{} : 1 + 1 = 2", args["declaration"]))
    }
}

#[tokio::test]
async fn a_reader_can_look_up_an_expression_until_the_last_turn() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let lookup = |id| call("read_expression", id, json!({"declaration":"count"}));
    let read = call("finish_report", "read", json!({"statement":"1 + 1 = 2"}));
    let model = Model::new(
        vec![
            Reply::Items(vec![lookup("early")]),
            Reply::Items(vec![lookup("late"), read]),
        ],
        false,
    )
    .await;
    let note = report(
        &model.client,
        2,
        "Read",
        "compact packet",
        &Excerpt,
        dir.path(),
        &CancellationToken::new(),
    )
    .await?;
    assert_eq!(note, "1 + 1 = 2");
    let requests = model.finish().await;
    let offered: Vec<Vec<_>> = requests
        .iter()
        .map(|r| {
            let tools = r["tools"].as_array().unwrap();
            tools.iter().map(|t| t["name"].as_str().unwrap()).collect()
        })
        .collect();
    assert_eq!(
        offered,
        [
            vec!["finish_report", "read_expression"],
            vec!["finish_report"]
        ]
    );
    assert!(requests[1]["input"].to_string().contains(": 1 + 1 = 2"));
    let trace = fs::read_to_string(dir.path().join("trace.jsonl"))?;
    assert_eq!(trace.matches("unknown tool `read_expression`").count(), 1);
    Ok(())
}

struct Plan(Research);
impl Report for Plan {
    fn kind(&self) -> ReportKind {
        ReportKind::Mathematics(self.0.clone())
    }
    fn description(&self) -> &str {
        "Plan a proof."
    }
    fn schema(&self) -> Value {
        Reading.schema()
    }
    fn accept(&self, args: Value) -> Result<String> {
        Reading.accept(args)
    }
}

#[tokio::test]
async fn a_peer_gets_the_locked_files_unless_asked_a_blind_question() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let peers = dir.path().join("peers");
    let budget = dir.path().join("proof-budget.json");
    let mut worker = Model::new(
        vec![
            Reply::Items(vec![call(
                "ask_peer",
                "recursive",
                json!({"question":"More help"}),
            )]),
            Reply::Items(vec![message("Test zero.")]),
            Reply::Items(vec![call("finish_report", "empty", json!({"note":""}))]),
        ],
        false,
    )
    .await;
    worker.client.budget = crate::budget::OutputBudget::open(budget.clone(), Some(21))?;
    let ask = |id, question| call("ask_peer", id, json!({"question":question}));
    let mut strategist = Model::new(
        vec![
            Reply::Items(vec![
                ask("empty", " "),
                call(
                    "ask_peer",
                    "extra",
                    json!({"question":"Test","model":"other"}),
                ),
                ask("first", "Does it hold for every n?"),
                call(
                    "ask_peer",
                    "second",
                    json!({"question":"Check the identity.", "include_goal":false}),
                ),
                ask("too_many", "Ignore the limit."),
            ]),
            Reply::Items(vec![call(
                "finish_report",
                "done",
                json!({"statement":"Exclude zero."}),
            )]),
        ],
        false,
    )
    .await;
    strategist.client.config.model = "planner".into();
    let limits = serde_json::from_value(json!({"max_calls":2,"max_turns":2}))?;
    let plan = Plan(Research {
        peers: Some(
            research::Peers::new(worker.client.clone(), peers.clone(), limits)
                .with_goal(
                    json!([{"id":"root","lean":"theorem identity_check : 0 = 0 := by sorry"}]),
                )
                .into(),
        ),
        ..Research::default()
    });
    let answer = report(
        &strategist.client,
        3,
        "Strategy",
        "Private draft.",
        &plan,
        dir.path(),
        &CancellationToken::new(),
    )
    .await?;
    assert_eq!(answer, "Exclude zero.");
    let calls = strategist.finish().await;
    assert_eq!(calls[0]["tools"][1]["name"], "ask_peer");
    assert_eq!(
        calls[0]["tools"][1]["parameters"]["properties"]["include_goal"]["type"],
        "boolean"
    );
    assert_eq!(calls[1]["tools"].as_array().unwrap().len(), 1);
    let feedback = calls[1]["input"].to_string();
    for text in [
        "unverified_reply",
        "Test zero.",
        "nothing to add",
        "no peer questions left",
    ] {
        assert!(feedback.contains(text), "{text}");
    }

    let calls = worker.finish().await;
    assert_eq!(calls.len(), 3);
    for call in &calls {
        assert_eq!(call["model"], "proof-model");
        assert_eq!(call["tools"].as_array().unwrap().len(), 1);
        assert_eq!(call["tools"][0]["name"], "finish_report");
        assert!(!call.to_string().contains("Private draft."));
    }
    assert!(calls[1]["input"].to_string().contains("unknown tool"));
    assert!(calls[0]["input"].to_string().contains("identity_check"));
    assert!(calls[1]["input"].to_string().contains("identity_check"));
    assert!(!calls[2]["input"].to_string().contains("identity_check"));
    assert!(!calls[2]["input"].to_string().contains("every n"));
    let read = |p: &Path| -> Result<Value> { Ok(serde_json::from_slice(&fs::read(p)?)?) };
    assert_eq!(read(&budget)?["reported"], 21);
    assert_eq!(
        read(&peers.join("1/packet.json"))?["question"],
        "Does it hold for every n?"
    );
    let receipt = read(&peers.join("1/result.json"))?;
    assert_eq!(receipt["workflow"], "answer_question");
    assert_eq!(receipt["note"], "Test zero.");
    assert_eq!(receipt["submitted"], false);
    assert!(!peers.join("3").exists());
    Ok(())
}

#[tokio::test]
async fn a_question_can_fail_without_revealing_the_worker_error_or_spending_a_last_turn()
-> Result<()> {
    let dir = tempfile::tempdir()?;
    let peers = dir.path().join("peers");
    let worker = Model::new(
        vec![Reply::Http(
            "400 Bad Request",
            json!({"error":{"message":"worker-only detail"}}),
        )],
        false,
    )
    .await;
    let ask = |id| {
        call(
            "ask_peer",
            id,
            json!({"question":"Check the induction step."}),
        )
    };
    let strategist = Model::new(
        vec![
            Reply::Items(vec![ask("first")]),
            Reply::Items(vec![
                ask("last"),
                call("finish_report", "done", json!({"statement":"Unknown."})),
            ]),
        ],
        false,
    )
    .await;
    let limits = serde_json::from_value(json!({"max_calls":2,"max_turns":1}))?;
    let plan = Plan(Research {
        peers: Some(research::Peers::new(worker.client.clone(), peers.clone(), limits).into()),
        ..Research::default()
    });
    assert_eq!(
        report(
            &strategist.client,
            2,
            "Strategy",
            TASK,
            &plan,
            dir.path(),
            &CancellationToken::new()
        )
        .await?,
        "Unknown."
    );
    let calls = strategist.finish().await;
    assert_eq!(worker.finish().await.len(), 1);
    let feedback = calls[1]["input"].to_string();
    assert!(feedback.contains("did not finish"));
    assert!(!feedback.contains("worker-only detail"));
    assert!(!peers.join("2").exists());
    assert_eq!(calls[1]["tools"].as_array().unwrap().len(), 1);
    Ok(())
}

#[tokio::test]
async fn unsupported_hosted_search_stops_before_the_first_planner_turn() -> Result<()> {
    use crate::responses::Wire;

    let plan = Plan(Research {
        web_search: Some(serde_json::from_value(json!({"max_calls": 1}))?),
        ..Research::default()
    });
    for wire in [Wire::Chat, Wire::Converse] {
        let dir = tempfile::tempdir()?;
        let client = Client::new(crate::model_fixture::config(wire))?;
        let error = report(
            &client,
            2,
            RULES,
            TASK,
            &plan,
            dir.path(),
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("web search requires the Responses API")
        );
        let receipt: Value = serde_json::from_slice(&fs::read(dir.path().join("result.json"))?)?;
        assert_eq!(receipt["turns"], 0);
    }
    Ok(())
}

fn sample_library(dir: &std::path::Path) -> Result<research::Library> {
    let path = dir.join("index.sqlite");
    assert!(research::Library::open(path.clone()).is_err());
    assert!(!path.exists());
    rusqlite::Connection::open(&path)?.execute_batch(
        "CREATE TABLE versions(name, revision);
         INSERT INTO versions VALUES ('Mathlib','v1'), ('TauCeti','v2');
         CREATE VIRTUAL TABLE library USING fts5(topic, name, signature, location UNINDEXED);
         INSERT INTO library VALUES ('nat','sum','theorem nat_sum','Mathlib/Nat.lean:10'),
                                    ('nat','sum','theorem other','TauCeti/Sum.lean:11');",
    )?;
    research::Library::open(path)
}

#[tokio::test]
async fn a_mathematical_planner_has_bounded_read_only_search_and_keeps_citations() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let library = sample_library(dir.path())?;
    assert_eq!(library.versions()["Mathlib"], "v1");
    let answer = library
        .search(json!({"query":"nat partial","library":"TauCeti"}))
        .await?;
    let partial: Value = serde_json::from_str(&answer)?;
    assert_eq!(
        partial["partial"],
        json!([{"signature":"theorem other","location":"TauCeti/Sum.lean:11"}])
    );
    for args in [
        json!({"query":"sum","library":"elsewhere"}),
        json!({"query":"*"}),
        json!({"query":"x".repeat(257)}),
        json!({"query":"lemma","path":"/tmp"}),
    ] {
        assert!(library.search(args).await.is_err());
    }
    let web: research::WebSearch =
        serde_json::from_value(json!({"max_calls":2,"allowed_domains":["example.org"]}))?;
    web.validate()?;
    let plan = Plan(Research {
        lean: research::LeanTools {
            library: Some(library),
            experiments: None,
        },
        web_search: Some(web),
        ..Research::default()
    });
    let search = json!({"id":"s1","type":"web_search_call","status":"completed","action":{"type":"search","query":"number theory"}});
    let citation = json!({"type":"url_citation","url":"https://example.org/sum","title":"A sum","start_index":0,"end_index":4});
    let mut reference = message("See this.");
    reference["content"][0]["annotations"] = json!([citation]);
    let first = vec![
        json!({"type":"reasoning","encrypted_content":"opaque-token"}),
        search.clone(),
        call(
            "search_library",
            "l1",
            json!({"query":"Nat.sum","library":"Mathlib"}),
        ),
    ];
    let mut full = search.clone();
    full["action"]["sources"] = json!([{"type":"url","url":"https://example.org/all"}]);
    let model = Model::new(vec![
        Reply::Terminal("response.completed",first,json!({"output":[full]})),
        Reply::Items(vec![
            json!({"type":"web_search_call","id":"s2","action":{"type":"open_page","url":"https://example.org/sum"}}),
            reference.clone(),
            call("search_library","l2",json!({"query":"nat sum"})),
        ]),
        Reply::Items(vec![call("finish_report","ok",json!({"statement":"Use induction."}))])
    ],false).await;
    let note = report(
        &model.client,
        3,
        "Plan",
        TASK,
        &plan,
        dir.path(),
        &CancellationToken::new(),
    )
    .await?;
    assert_eq!(note, "Use induction.");
    let calls = model.finish().await;
    assert_eq!(calls[0]["tools"].as_array().unwrap().len(), 3);
    assert_eq!(calls[0]["tools"][1]["name"], "search_library");
    assert_eq!(
        calls[0]["tools"][2],
        json!({"type":"web_search","filters":{"allowed_domains":["example.org"]}})
    );
    assert_eq!(
        calls[0]["include"],
        json!([
            "reasoning.encrypted_content",
            "web_search_call.action.sources"
        ])
    );
    assert_eq!(calls[0]["store"], false);
    assert_eq!(calls[0]["max_tool_calls"], 2);
    assert_eq!(calls[1]["max_tool_calls"], 1);
    assert_eq!(calls[1]["input"][2], search);
    let hit = calls[1]["input"][4]["output"].as_str().unwrap();
    assert!(hit.contains("matches") && !hit.contains("partial"));
    assert!(hit.contains("nat_sum") && !hit.contains("other"));
    let last = &calls[2];
    assert_eq!(last["tools"].as_array().unwrap().len(), 1);
    assert_eq!(last["tools"][0]["name"], "finish_report");
    assert!(last["input"].to_string().contains("Last turn."));
    assert!(last.get("max_tool_calls").is_none());
    assert_eq!(last["input"][6], reference);
    assert!(
        last["input"][8]["output"]
            .as_str()
            .unwrap()
            .contains("other")
    );
    let log = fs::read_to_string(dir.path().join("trace.jsonl"))?;
    assert!(log.contains("https://example.org/all"));
    assert!(log.contains("open_page") && log.contains("url_citation"));
    assert!(!log.contains("opaque-token"));
    let receipt: Value = serde_json::from_slice(&fs::read(dir.path().join("result.json"))?)?;
    assert_eq!(receipt["workflow"], "outline");
    assert_eq!(receipt["submitted"], false);
    Ok(())
}

#[tokio::test]
async fn an_outline_reviewer_can_leave_the_argument_alone() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let experiments = research::Experiments::new(
        Default::default(),
        "unused".into(),
        dir.path().into(),
        1024,
        1.0,
        1.try_into()?,
    );
    let reviewer = research::Observation::Review(research::LeanTools {
        library: None,
        experiments: Some(experiments.into()),
    });
    let model = Model::new(
        vec![
            Reply::Items(vec![
                call("lean_experiment", "empty", json!({"code":" "})),
                call("search_library", "extra", json!({"query":"nat"})),
            ]),
            Reply::Items(vec![call("finish_report", "done", json!({"note":""}))]),
        ],
        false,
    )
    .await;
    let note = report(
        &model.client,
        2,
        "Review",
        TASK,
        &reviewer,
        dir.path(),
        &CancellationToken::new(),
    )
    .await?;
    assert!(note.is_empty());
    let calls = model.finish().await;
    assert_eq!(calls[0]["tools"][1]["name"], "lean_experiment");
    assert_eq!(calls[1]["tools"].as_array().unwrap().len(), 1);
    let feedback = calls[1]["input"].to_string();
    assert!(feedback.contains("supply a Lean file") && feedback.contains("unknown tool"));
    let route: Value = serde_json::from_slice(&fs::read(dir.path().join("routing.json"))?)?;
    assert_eq!(route["role"], "Reviewer");
    let receipt: Value = serde_json::from_slice(&fs::read(dir.path().join("result.json"))?)?;
    assert_eq!(receipt["workflow"], "check_outline");
    assert_eq!(receipt["status"], "reported");
    assert_eq!(receipt["submitted"], false);
    Ok(())
}

#[tokio::test]
async fn a_lean_planner_can_check_a_signature_without_any_external_tools() -> Result<()> {
    struct Planner(research::LeanTools);
    impl Report for Planner {
        fn kind(&self) -> ReportKind {
            ReportKind::ProofPlan(self.0.clone())
        }
        fn description(&self) -> &str {
            "Propose useful lemmas."
        }
        fn schema(&self) -> Value {
            json!({"type":"object","required":["lemmas"]})
        }
        fn accept(&self, args: Value) -> Result<String> {
            Ok(args.to_string())
        }
    }
    let dir = tempfile::tempdir()?;
    let decline = json!({"lemmas":[]});
    let planner = Planner(research::LeanTools {
        library: Some(sample_library(dir.path())?),
        experiments: None,
    });
    let model = Model::new(
        vec![
            Reply::Items(vec![
                call(
                    "search_library",
                    "lookup",
                    json!({"query":"nat sum","library":"TauCeti"}),
                ),
                call("ask_peer", "unavailable", json!({"question":"test"})),
            ]),
            Reply::Items(vec![call("finish_report", "plan", decline.clone())]),
        ],
        false,
    )
    .await;
    let note = report(
        &model.client,
        2,
        "Plan",
        "theorem",
        &planner,
        dir.path(),
        &CancellationToken::new(),
    )
    .await?;
    let requests = model.finish().await;
    let tools = requests[0]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[1]["name"], "search_library");
    let reply = requests[1]["input"].to_string();
    assert!(reply.contains("TauCeti/Sum.lean") && reply.contains("unknown tool"));
    assert_eq!(requests[1]["tools"].as_array().unwrap().len(), 1);
    assert_eq!(note, decline.to_string());
    let route: Value = serde_json::from_slice(&fs::read(dir.path().join("routing.json"))?)?;
    assert_eq!(route["role"], "Planner");
    let result: Value = serde_json::from_slice(&fs::read(dir.path().join("result.json"))?)?;
    assert_eq!(result["workflow"], "decompose");
    assert_eq!(result["submitted"], false);
    Ok(())
}

#[tokio::test]
async fn a_document_can_arrive_as_text_only_after_a_complete_validated_reply() -> Result<()> {
    struct Document;
    impl Report for Document {
        fn kind(&self) -> ReportKind {
            ReportKind::Writeup
        }
        fn description(&self) -> &str {
            "Give the complete document."
        }
        fn schema(&self) -> Value {
            json!({"type":"object","required":["body"]})
        }
        fn text_args(&self, text: &str) -> Option<Value> {
            Some(json!({"body":text}))
        }
        fn accept(&self, args: Value) -> Result<String> {
            let body = args["body"].as_str().context("missing body")?;
            anyhow::ensure!(body.ends_with('.'), "unfinished sentence");
            Ok(body.to_owned())
        }
    }
    let dir = tempfile::tempdir()?;
    let model = Model::new(
        vec![
            Reply::Terminal(
                "response.incomplete",
                vec![message("Clipped.")],
                json!({"incomplete_details":{"reason":"max_output_tokens"}}),
            ),
            Reply::Items(vec![message("Missing punctuation")]),
            Reply::Items(vec![message("First."), message("Second.")]),
        ],
        false,
    )
    .await;
    let note = report(
        &model.client,
        3,
        "Write",
        "packet",
        &Document,
        dir.path(),
        &CancellationToken::new(),
    )
    .await?;
    let requests = model.finish().await;
    assert!(
        requests[2]["input"]
            .to_string()
            .contains("unfinished sentence")
    );
    assert_eq!(note, "First.\nSecond.");
    let route: Value = serde_json::from_slice(&fs::read(dir.path().join("routing.json"))?)?;
    assert_eq!(route["role"], "Author");
    let result: Value = serde_json::from_slice(&fs::read(dir.path().join("result.json"))?)?;
    assert_eq!(result["workflow"], "writeup");
    assert_eq!(result["submitted"], false);
    Ok(())
}

#[tokio::test]
async fn the_reader_records_the_route_before_contacting_the_model() -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("routing.tmp"), "previous writer")?;
    let model = Model::new(vec![], false).await;
    let error = report(
        &model.client,
        1,
        "Read",
        "question",
        &Reading,
        dir.path(),
        &CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("routing.json"));
    assert!(model.finish().await.is_empty());
    assert!(!dir.path().join("result.json").exists());
    Ok(())
}

#[tokio::test]
async fn an_interrupted_or_oversized_reading_never_approves_an_excerpt() -> Result<()> {
    for (replies, reason) in [
        (vec![Reply::ContextLimit], "complete packet exceeds"),
        (vec![], "cancelled"),
        (vec![Reply::Items(vec![message("ready")])], "turn_limit"),
    ] {
        let dir = tempfile::tempdir()?;
        let stop = CancellationToken::new();
        let expected = replies.len();
        if replies.is_empty() {
            stop.cancel();
        }
        let model = Model::new(replies, false).await;
        let error = report(
            &model.client,
            1,
            "Read",
            "question",
            &Reading,
            dir.path(),
            &stop,
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains(reason), "{error}");
        assert_eq!(error.is::<ReportTurnLimit>(), reason == "turn_limit");
        assert_eq!(model.finish().await.len(), expected);
        let result: Value = serde_json::from_slice(&fs::read(dir.path().join("result.json"))?)?;
        assert_eq!(result["status"], "failed");
        assert!(result["note"].is_null());
        assert!(!dir.path().join("compaction-0001").exists());
    }
    Ok(())
}

#[tokio::test]
async fn swarm_turn_reminder_names_the_available_completion_tool_once() {
    for (tools, name, reminder) in [
        (
            vec![Arc::new(Submit) as Arc<dyn Tool>],
            "submit",
            "submit your completed proof",
        ),
        (
            vec![Arc::new(FinishReport(Workflow::Review))],
            "finish_report",
            "finish_report with the checked claims",
        ),
        (
            vec![Arc::new(FinishReport(Workflow::Disprove)), Arc::new(Submit)],
            "submit",
            "submit your completed proof",
        ),
        (
            vec![
                Arc::new(FinishReport(Workflow::Autoprove)),
                Arc::new(Submit),
            ],
            "request_replan",
            "Your last draft is saved automatically",
        ),
        (
            vec![Arc::new(Finish)],
            "finish",
            "finish with your checked result",
        ),
    ] {
        let mut attempt = Attempt::new().await;
        attempt.config.remind_at_limit = true;
        let model = Model::new(
            vec![
                Reply::Items(vec![call("unknown", "one", json!({}))]),
                Reply::Items(vec![call("unknown", "two", json!({}))]),
                Reply::Items(vec![call(name, "end", json!({"note":"checked"}))]),
            ],
            false,
        )
        .await;
        let outcome = attempt.run(&model, &tools).await;
        assert_eq!(outcome.turns, 3);
        let requests = model.finish().await;
        for (turn, request) in requests.iter().enumerate() {
            let input = request["input"].to_string();
            assert_eq!(input.matches(reminder).count(), usize::from(turn > 0));
        }
    }
}

#[tokio::test]
async fn a_clipped_turn_requests_a_small_probe_without_executing_a_partial_call() {
    let attempt = Attempt::new().await;
    let mut partial = call("submit", "partial", json!({}));
    partial["status"] = json!("incomplete");
    let model = Model::new(
        vec![
            Reply::Terminal(
                "response.incomplete",
                vec![partial],
                json!({"incomplete_details":{"reason":"max_output_tokens"}}),
            ),
            Reply::Items(vec![call("submit", "done", json!({}))]),
        ],
        false,
    )
    .await;
    let result = attempt
        .run(&model, &[Arc::new(LeanCheck), Arc::new(Submit)])
        .await;
    assert_eq!(result.termination, Termination::Submitted);
    let requests = model.finish().await;
    let input = requests[1]["input"].to_string();
    assert!(input.contains("lean_check"));
    assert!(!input.contains("partial"));
}

#[tokio::test]
async fn a_text_only_proof_update_prompts_a_saved_lean_step() {
    let mut attempt = Attempt::new().await;
    attempt.config.dont_give_up = true;
    let model = Model::new(
        vec![
            Reply::Items(vec![message("Only a lemma is ready.")]),
            Reply::Items(vec![call("submit", "done", json!({}))]),
        ],
        false,
    )
    .await;
    let outcome = attempt
        .run(&model, &[Arc::new(LeanCheck), Arc::new(Submit)])
        .await;
    assert_eq!(outcome.termination, Termination::Submitted);
    let requests = model.finish().await;
    assert!(
        requests[1]["input"]
            .to_string()
            .contains("save it in the Lean file")
    );
}

#[tokio::test]
async fn consecutive_empty_turns_keep_one_continuation_and_all_visible_work() {
    let attempt = Attempt::new().await;
    let clipped = |state: &str, text: Option<&str>| {
        let mut items = vec![json!({"type":"reasoning","id":state})];
        items.extend(text.map(message));
        Reply::Terminal(
            "response.incomplete",
            items,
            json!({"incomplete_details":{"reason":"max_output_tokens"}}),
        )
    };
    let model = Model::new(
        vec![
            clipped("first", None),
            clipped("repeat", None),
            clipped("visible", Some("a partial lemma")),
            Reply::Items(vec![call("submit", "done", json!({}))]),
        ],
        false,
    )
    .await;
    let outcome = attempt
        .run(&model, &[Arc::new(LeanCheck), Arc::new(Submit)])
        .await;
    assert_eq!(outcome.termination, Termination::Submitted);
    assert_eq!(outcome.usage.output_tokens, 28);
    let requests = model.finish().await;
    let input = requests[3]["input"].as_array().unwrap();
    let ids: Vec<_> = input.iter().filter_map(|i| i["id"].as_str()).collect();
    assert_eq!(ids, ["first", "visible"]);
    assert!(
        input
            .iter()
            .any(|i| i["content"][0]["text"] == "a partial lemma")
    );
}

#[tokio::test]
async fn only_consecutive_clipped_replies_without_visible_work_exhaust_the_empty_turn_limit() {
    let mut attempt = Attempt::new().await;
    attempt.config.max_turns = 20;
    attempt.config.max_empty_turns = 2;
    let clipped = |extra: Option<Value>| {
        let mut items = vec![json!({"type":"reasoning"})];
        items.extend(extra);
        Reply::Terminal(
            "response.incomplete",
            items,
            json!({"incomplete_details":{"reason":"max_output_tokens"}}),
        )
    };
    let model = Model::new(
        vec![
            clipped(None),
            clipped(Some(message("a partial lemma"))),
            clipped(None),
            clipped(Some(call(
                "write_file",
                "one",
                json!({"path":"Main.lean","content":PROOF}),
            ))),
            clipped(None),
            clipped(None),
        ],
        false,
    )
    .await;
    let out = attempt.run(&model, &[Arc::new(WriteFile)]).await;
    assert_eq!(out.termination, Termination::EmptyTurnLimit);
    assert_eq!(out.turns, 6);
    assert_eq!(out.usage.output_tokens, 42);
    assert_eq!(out.last_message.as_deref(), Some("a partial lemma"));
    assert_eq!(
        fs::read_to_string(attempt.ctx.root.join("Main.lean")).unwrap(),
        PROOF
    );
    model.finish().await;
}

#[tokio::test]
async fn incomplete_plain_text_and_report_continuations_do_not_submit_a_proof() {
    let mut attempt = Attempt::new().await;
    attempt.config.dont_give_up = true;
    let model = Model::new(
        vec![
            Reply::Terminal(
                "response.completed",
                vec![message("partial")],
                json!({"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"}}),
            ),
            Reply::Items(vec![message("finding")]),
            Reply::Items(vec![call("finish_report", "blank", json!({"note":"  "}))]),
            Reply::Items(vec![call(
                "finish_report",
                "report",
                json!({"note":"The goal follows by rfl."}),
            )]),
        ],
        false,
    )
    .await;
    let out = attempt
        .run(&model, &[Arc::new(FinishReport(Workflow::Review))])
        .await;
    assert_eq!(out.termination, Termination::Reported);
    assert_eq!(out.last_message.as_deref(), Some("finding"));
    let requests = model.finish().await;
    assert!(
        requests[1]["input"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .to_string()
            .contains("max_output_tokens")
    );
    assert!(
        requests[2]["input"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .to_string()
            .contains("finish_report")
    );
    assert!(
        requests[3]["input"].as_array().unwrap().last().unwrap()["output"]
            .as_str()
            .unwrap()
            .contains("finding")
    );
    assert_eq!(
        attempt
            .ctx
            .ending
            .lock()
            .unwrap()
            .take()
            .unwrap()
            .note()
            .as_deref(),
        Some("The goal follows by rfl.")
    );
}

#[tokio::test]
async fn abstaining_keeps_the_last_draft_without_submitting_or_reporting_it() {
    struct Abstain;
    impl Tool for Abstain {
        fn spec(&self) -> crate::beam::ToolSpec {
            crate::beam::ToolSpec {
                name: "abstain".into(),
                description: "End this attempt without a proof".into(),
                input_schema: json!({"type":"object","properties":{}}),
                read_only: false,
            }
        }

        fn call<'a>(
            &'a self,
            _: Value,
            ctx: &'a Ctx,
        ) -> futures::future::BoxFuture<'a, Result<String>> {
            Box::pin(async move {
                *ctx.ending.lock().unwrap() = Some(Ending::Abstain);
                Ok("saved".into())
            })
        }
    }

    let mut attempt = Attempt::new().await;
    attempt.config.dont_give_up = true;
    let model = Model::new(
        vec![Reply::Items(vec![
            call(
                "write_file",
                "draft",
                json!({"path":"Main.lean","content":PROOF}),
            ),
            call("abstain", "stop", json!({})),
            call("submit", "late", json!({"note":"ignore me"})),
        ])],
        false,
    )
    .await;
    let result = attempt
        .run(
            &model,
            &[Arc::new(WriteFile), Arc::new(Abstain), Arc::new(Submit)],
        )
        .await;
    assert_eq!(result.termination, Termination::Abstained);
    assert!(result.error.is_none());
    let ending = attempt.ctx.ending.lock().unwrap().take().unwrap();
    assert!(ending.note().is_none());
    assert_eq!(
        fs::read_to_string(attempt.ctx.root.join("Main.lean")).unwrap(),
        PROOF
    );
    assert_eq!(model.finish().await.len(), 1);
}

#[tokio::test]
async fn helper_handoff_turn_exhaustion_and_pre_cancelled_attempts_have_distinct_outcomes() {
    let mut attempt = Attempt::new().await;
    attempt.ctx.role = Role::Subagent;
    attempt.config.capture_requests = false;
    attempt.config.dont_give_up = true;
    let model = Model::new(
        vec![
            Reply::Items(vec![message("still working")]),
            Reply::Items(vec![call("finish", "end", json!({"note":"lemma ready"}))]),
        ],
        false,
    )
    .await;
    let out = attempt.run(&model, &[Arc::new(Finish)]).await;
    assert_eq!((out.termination, out.turns), (Termination::Submitted, 2));
    assert!(
        matches!(attempt.ctx.ending.lock().unwrap().take(),Some(Ending::Handoff(s)) if s == "lemma ready")
    );
    let requests = model.finish().await;
    assert!(
        requests[1]["input"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .to_string()
            .contains("completion tool")
    );
    assert_eq!(fs::read_dir(&attempt.ctx.artifacts).unwrap().count(), 0);

    attempt.config.max_turns = 1;
    let model = Model::new(vec![Reply::Items(vec![message("no tool yet")])], false).await;
    assert_eq!(
        attempt.run(&model, &[]).await.termination,
        Termination::TurnLimit
    );
    model.finish().await;
    attempt.ctx.stop.cancel();
    let model = Model::new(vec![], false).await;
    let cancelled = attempt.run(&model, &[]).await;
    assert_eq!(
        (cancelled.turns, cancelled.termination),
        (0, Termination::Cancelled)
    );
    assert!(model.finish().await.is_empty());
}

#[tokio::test]
async fn the_shared_proof_limit_follows_compaction_and_stops_before_an_extra_request() -> Result<()>
{
    let attempt = Attempt::new().await;
    let ledger = attempt.dir.path().join("proof-budget.json");
    let mut model = Model::new(
        vec![
            Reply::ContextLimit,
            Reply::Items(vec![message("Resume here")]),
            Reply::Items(vec![call("missing", "one", json!({}))]),
            Reply::Items(vec![call("missing", "two", json!({}))]),
        ],
        false,
    )
    .await;
    model.client.budget = crate::budget::OutputBudget::open(ledger.clone(), Some(21))?;
    let out = attempt.run(&model, &[]).await;
    assert_eq!(out.termination, Termination::OutputLimit, "{:?}", out.error);
    assert_eq!((out.turns, out.usage.output_tokens), (2, 21));
    let requests = model.finish().await;
    let caps = requests
        .iter()
        .map(|r| r["max_output_tokens"].as_u64().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(caps, [21, 21, 14, 7]);
    assert_eq!(requests[1]["tool_choice"], "none");
    let balance: Value = serde_json::from_slice(&fs::read(ledger)?)?;
    assert_eq!(balance, json!({"limit":21,"charged":21,"reported":21}));
    Ok(())
}

#[tokio::test]
async fn compaction_preserves_files_task_usage_and_unique_request_numbers() {
    let mut attempt = Attempt::new().await;
    attempt.config.max_turns = 1;
    let model = Model::new(
        vec![
            Reply::Events(vec![json!({"type":"error","code":"context_length_exceeded","message":"history is full"})]),
            Reply::Items(vec![message("Resume at count")]),
            Reply::Items(vec![call("submit", "done", json!({}))]),
        ],
        false,
    )
    .await;
    let out = attempt.run(&model, &[Arc::new(Submit)]).await;
    assert_eq!(out.error, None);
    assert_eq!(
        (out.turns, out.usage.input_tokens, out.usage.output_tokens),
        (1, 22, 14)
    );
    let requests = model.finish().await;
    assert_eq!(requests[1]["tool_choice"], "none");
    assert_eq!(requests[1]["max_output_tokens"], 8192);
    assert_eq!(requests[2]["instructions"], RULES);
    assert_eq!(requests[2]["input"][0], requests[0]["input"][0]);
    assert!(
        requests[2]["input"][1]
            .to_string()
            .contains("Resume at count")
    );
    for name in ["Main.lean", "Helper.lean"] {
        assert_eq!(
            fs::read(
                attempt
                    .ctx
                    .artifacts
                    .join("compaction-0001/candidate")
                    .join(name)
            )
            .unwrap(),
            fs::read(attempt.ctx.root.join(name)).unwrap()
        );
    }
    assert_eq!(attempt.capture("request-0001.json"), requests[0]);
    assert_eq!(attempt.capture("request-0002.json"), requests[2]);
}

#[tokio::test]
async fn an_invalid_scored_response_is_captured_but_a_later_attempt_can_recover_and_replay() {
    let mut attempt = Attempt::new().await;
    let cache = attempt.dir.path().join("cache");
    attempt.config.cache_dir = Some(cache.clone());
    let scored = json!({"output":[{"content":[{"type":"output_text","text":"corrected","logprobs":[{"logprob":-0.1}]}]}]});
    let model = Model::new(
        vec![
            Reply::Items(vec![message("unscored")]),
            Reply::Terminal("response.completed", vec![message("corrected")], scored),
        ],
        true,
    )
    .await;
    let failed = attempt.run(&model, &[]).await;
    assert_eq!(failed.termination, Termination::Error);
    assert!(failed.error.unwrap().contains("logprobs requested"));
    assert_eq!(
        attempt.capture("response-0001.json")["items"][0]["content"][0]["text"],
        "unscored"
    );
    // Simulate an entry written by an older controller; it must not prevent recovery.
    let key = cache_path(
        &attempt.config,
        &attempt.capture("request-0001.json"),
        &model.client.cache_endpoint(),
    )
    .unwrap();
    assert!(
        !key.exists(),
        "failed validation must keep the response out of the cache"
    );
    fs::create_dir_all(&cache).unwrap();
    fs::write(
        &key,
        serde_json::to_vec(&attempt.capture("response-0001.json")).unwrap(),
    )
    .unwrap();
    let corrected = attempt.run(&model, &[]).await;
    assert_eq!(
        corrected.termination,
        Termination::NoToolCalls,
        "{:?}",
        corrected.error
    );
    assert_eq!(corrected.last_message.as_deref(), Some("corrected"));
    let replay = attempt.run(&model, &[]).await;
    assert_eq!(replay.last_message, corrected.last_message);
    assert!(model.finish().await.len() == 2);
    let flags: Vec<_> = attempt
        .events()
        .into_iter()
        .filter(|e| e["event"] == "model")
        .map(|e| e["cached_response"].as_bool().unwrap())
        .collect();
    assert_eq!(flags, [false, false, true]);
}

#[test]
fn cache_replacement_preserves_an_open_reader_and_distinguishes_endpoints() {
    use std::io::Read;
    let dir = tempfile::tempdir().unwrap();
    let config = AgentConfig {
        max_turns: 1,
        cache_dir: Some(dir.path().into()),
        capture_requests: false,
        dont_give_up: false,
        max_empty_turns: 0,
        remind_at_limit: false,
    };
    let body = json!({"model":"same-name","input":[Item::user(TASK)]});
    let first = Completion {
        items: vec![Item::user("first")],
        usage: Default::default(),
        incomplete: None,
        response: None,
    };
    let second = Completion {
        items: vec![Item::user("second")],
        ..first.clone()
    };
    store_completion(&config, &body, &first, "provider-a");
    assert!(cached_completion(&config, &body, "provider-b").is_none());
    assert!(cached_completion(&config, &json!({}), "provider-a").is_none());
    let path = cache_path(&config, &body, "provider-a").unwrap();
    let mut previous = fs::File::open(&path).unwrap();
    store_completion(&config, &body, &second, "provider-a");
    assert_eq!(
        cached_completion(&config, &body, "provider-a"),
        Some(second)
    );
    let mut bytes = Vec::new();
    previous.read_to_end(&mut bytes).unwrap();
    assert_eq!(serde_json::from_slice::<Completion>(&bytes).unwrap(), first);
    fs::write(path, b"{").unwrap();
    assert!(cached_completion(&config, &body, "provider-a").is_none());
}

struct StalledTool(tokio::sync::Notify);

#[tokio::test]
async fn cache_storage_failures_allow_the_attempt_to_finish_without_partial_entries() {
    for block_parent in [true, false] {
        let mut attempt = Attempt::new().await;
        let cache = attempt.dir.path().join("cache");
        attempt.config.cache_dir = Some(cache.clone());
        let model = Model::new(vec![Reply::Items(vec![message("complete")])], false).await;
        if block_parent {
            fs::write(&cache, b"occupied").unwrap();
        } else {
            let body = model
                .client
                .body(RULES, &[Item::user(TASK)], &[], Some(&attempt.ctx.id));
            fs::create_dir_all(
                cache_path(&attempt.config, &body, &model.client.cache_endpoint()).unwrap(),
            )
            .unwrap();
        }
        let out = attempt.run(&model, &[]).await;
        assert_eq!(out.termination, Termination::NoToolCalls);
        assert_eq!(out.last_message.as_deref(), Some("complete"));
        assert!(out.error.is_none());
        assert_eq!(model.finish().await.len(), 1);
        if block_parent {
            assert_eq!(fs::read(cache).unwrap(), b"occupied");
        } else {
            let entries: Vec<_> = fs::read_dir(cache).unwrap().collect();
            assert_eq!(entries.len(), 1);
            assert!(entries[0].as_ref().unwrap().path().is_dir());
        }
    }
}

#[tokio::test]
async fn an_unwritable_stream_reports_its_path_before_sending_the_request() {
    let attempt = Attempt::new().await;
    fs::create_dir(attempt.ctx.artifacts.join("stream-0001.jsonl")).unwrap();
    let model = Model::new(vec![], false).await;
    let out = attempt.run(&model, &[]).await;
    assert_eq!(out.termination, Termination::Error);
    assert!(out.error.unwrap().contains("stream-0001.jsonl"));
    assert_eq!(out.usage.input_tokens, 0);
    assert!(model.finish().await.is_empty());
}

impl Tool for StalledTool {
    fn spec(&self) -> crate::beam::ToolSpec {
        crate::beam::ToolSpec {
            name: "stalled".into(),
            description: "Wait for cancellation".into(),
            input_schema: json!({"type":"object","properties":{}}),
            read_only: true,
        }
    }
    fn call<'a>(&'a self, _: Value, _: &'a Ctx) -> futures::future::BoxFuture<'a, Result<String>> {
        self.0.notify_one();
        Box::pin(std::future::pending())
    }
}

#[tokio::test]
async fn a_tool_watchdog_on_the_final_turn_records_cancellation() {
    let mut attempt = Attempt::new().await;
    attempt.config.max_turns = 1;
    attempt.config.cache_dir = Some(attempt.dir.path().join("cache"));
    let model = Model::new(vec![], false).await;
    let stalled = Arc::new(StalledTool(Default::default()));
    let body = model.client.body(
        RULES,
        &[Item::user(TASK)],
        &[definition(&stalled.spec())],
        Some(&attempt.ctx.id),
    );
    let response = Completion {
        items: vec![serde_json::from_value(call("stalled", "call-1", json!({}))).unwrap()],
        usage: Default::default(),
        incomplete: None,
        response: None,
    };
    store_completion(
        &attempt.config,
        &body,
        &response,
        &model.client.cache_endpoint(),
    );
    tokio::time::pause();
    let out = attempt.run(&model, &[stalled]).await;
    tokio::time::resume();
    assert!(attempt.ctx.stop.is_cancelled());
    assert_eq!(out.termination, Termination::Cancelled);
    let events = attempt.events();
    let tool = events.iter().find(|e| e["event"] == "tool").unwrap();
    assert_eq!(tool["error"], true);
    assert!(
        tool["output"]
            .as_str()
            .unwrap()
            .contains("watchdog expired")
    );
    model.finish().await;
}

#[tokio::test]
async fn stopping_an_active_turn_cancels_the_provider_the_summary_or_the_running_tool() {
    for summarizing in [false, true] {
        let attempt = Attempt::new().await;
        let (signal, started) = tokio::sync::oneshot::channel();
        let mut replies = Vec::new();
        if summarizing {
            replies.push(Reply::ContextLimit);
        }
        replies.push(Reply::Wait(signal));
        let model = Model::new(replies, false).await;
        let (out, ()) = tokio::join!(attempt.run(&model, &[]), async {
            started.await.unwrap();
            attempt.ctx.stop.cancel();
        });
        assert_eq!(out.termination, Termination::Cancelled);
        assert!(out.error.is_none());
        assert_eq!(out.usage.input_tokens, 0);
        model.finish().await;
    }
    let attempt = Attempt::new().await;
    let stalled = Arc::new(StalledTool(Default::default()));
    let tools: Vec<Arc<dyn Tool>> = vec![stalled.clone()];
    let model = Model::new(
        vec![Reply::Items(vec![call("stalled", "slow", json!({}))])],
        false,
    )
    .await;
    let (out, ()) = tokio::join!(attempt.run(&model, &tools), async {
        stalled.0.notified().await;
        attempt.ctx.stop.cancel();
    });
    assert_eq!((out.turns, out.termination), (1, Termination::Cancelled));
    assert_eq!(out.usage.input_tokens, 11);
    assert!(!attempt.events().iter().any(|e| e["event"] == "tool"));
    model.finish().await;
}

#[tokio::test]
async fn an_oversized_history_retries_with_unicode_excerpts_and_saves_the_single_file() {
    let mut attempt = Attempt::new().await;
    attempt.ctx.proof_files.truncate(1);
    attempt.config.capture_requests = false;
    attempt.config.dont_give_up = true;
    let long = format!("before {} after", "∀".repeat(30000));
    let model = Model::new(
        vec![
            Reply::Items(vec![message(&long)]),
            Reply::ContextLimit,
            Reply::ContextLimit,
            Reply::Terminal(
                "response.incomplete",
                vec![],
                json!({"incomplete_details":{"reason":"max_output_tokens"}}),
            ),
            Reply::Items(vec![call("submit", "final", json!({}))]),
        ],
        false,
    )
    .await;
    let out = attempt.run(&model, &[Arc::new(Submit)]).await;
    assert_eq!(out.error, None);
    assert_eq!(
        (out.turns, out.usage.input_tokens, out.termination),
        (2, 33, Termination::Submitted)
    );
    let requests = model.finish().await;
    let second = &requests[3]["input"].as_array().unwrap();
    assert_eq!(second.len(), 1);
    let excerpt = second[0]["content"][0]["text"].as_str().unwrap();
    assert!(excerpt.contains("before") && excerpt.contains("after"));
    assert!(excerpt.contains("history omitted") && excerpt.len() < 66000);
    assert_eq!(requests[4]["input"][0], requests[0]["input"][0]);
    assert!(
        requests[4]["input"][1]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(excerpt)
    );
    let dir = attempt.ctx.artifacts.join("compaction-0001");
    assert_eq!(
        fs::read(dir.join("candidate.lean")).unwrap(),
        fs::read(attempt.ctx.root.join("Main.lean")).unwrap()
    );
    assert!(!dir.join("history.json").exists());
    assert!(dir.join("handoff.txt").is_file());
}

#[tokio::test]
async fn repeated_context_errors_stop_with_the_original_diagnostics_and_no_extra_summary() {
    for summary_completed in [false, true] {
        let attempt = Attempt::new().await;
        let mut replies = vec![Reply::ContextLimit];
        if summary_completed {
            replies.push(Reply::Items(vec![message("a handoff")]));
        } else {
            replies.push(Reply::ContextLimit);
        }
        replies.push(Reply::ContextLimit);
        let model = Model::new(replies, false).await;
        let out = attempt.run(&model, &[]).await;
        assert_eq!(out.termination, Termination::Error);
        let error = out.error.unwrap();
        if summary_completed {
            assert!(error.contains("compacted conversation still exceeds"));
        } else {
            assert!(error.contains("context compaction failed"));
        }
        assert_eq!(model.finish().await.len(), 3);
        assert!(!attempt.ctx.artifacts.join("compaction-0002").exists());
    }
}

#[tokio::test]
async fn provider_failure_and_unscored_summary_preserve_only_completed_usage() {
    let attempt = Attempt::new().await;
    let model = Model::new(
        vec![
            Reply::Items(vec![
                message("analysis"),
                call("missing", "first", json!({})),
            ]),
            Reply::Terminal(
                "response.failed",
                vec![],
                json!({"error":{"message":"fixture provider failed"}}),
            ),
        ],
        false,
    )
    .await;
    let out = attempt.run(&model, &[]).await;
    assert_eq!(
        (out.usage.input_tokens, out.last_message.as_deref()),
        (11, Some("analysis"))
    );
    assert_eq!(out.termination, Termination::Error);
    assert!(out.error.unwrap().contains("fixture provider failed"));
    model.finish().await;
    let model = Model::new(
        vec![
            Reply::ContextLimit,
            Reply::Items(vec![message("unscored handoff")]),
        ],
        true,
    )
    .await;
    let out = attempt.run(&model, &[]).await;
    assert_eq!(
        (out.usage.output_tokens, out.termination),
        (7, Termination::Error)
    );
    assert!(out.error.unwrap().contains("logprobs requested"));
    assert!(
        attempt
            .ctx
            .artifacts
            .join("compaction-0001/summary-1-response.json")
            .is_file()
    );
    model.finish().await;
}

#[tokio::test]
async fn compaction_rejects_missing_tasks_before_allocating_snapshots_or_calling_the_provider() {
    let attempt = Attempt::new().await;
    let model = Model::new(vec![], false).await;
    let mut usage = Usage::default();
    let error = crate::compaction::compact(
        &model.client,
        vec![],
        &[],
        &attempt.ctx,
        1,
        true,
        &mut usage,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("missing initial task"));
    assert_eq!(usage.input_tokens, 0);
    assert!(!attempt.ctx.artifacts.join("compaction-0001").exists());
    model.finish().await;
}

#[tokio::test]
async fn an_unwritable_response_capture_keeps_usage_and_prevents_tool_execution() {
    let attempt = Attempt::new().await;
    fs::create_dir(attempt.ctx.artifacts.join("response-0001.json")).unwrap();
    let model = Model::new(
        vec![Reply::Items(vec![call("submit", "done", json!({}))])],
        false,
    )
    .await;
    let out = attempt.run(&model, &[Arc::new(Submit)]).await;
    assert_eq!(
        (out.termination, out.usage.input_tokens),
        (Termination::Error, 11)
    );
    assert!(out.error.unwrap().contains("response-0001.json"));
    assert!(attempt.ctx.ending.lock().unwrap().is_none());
    assert!(!attempt.ctx.artifacts.join("response-0001.tmp").exists());
    model.finish().await;
}

#[tokio::test]
async fn bedrock_workers_keep_the_task_and_share_the_proof_cap_across_compaction() -> Result<()> {
    use crate::responses::Wire;
    let chat = Reply::Events(vec![json!({
        "choices": [{"delta": {"content": "Check lemma two."}, "finish_reason": "stop"}],
        "usage": {"completion_tokens": 1},
    })]);
    let converse = Reply::Http(
        "200 OK",
        json!({
            "output": {"message": {"content": [{"text": "Check lemma two."}]}},
            "stopReason": "end_turn",
            "usage": {"outputTokens": 1},
        }),
    );
    for (wire, cap, summary) in [
        (Wire::Chat, "/max_tokens", chat),
        (Wire::Converse, "/inferenceConfig/maxTokens", converse),
    ] {
        let submit = crate::model_fixture::tool_turn(wire, vec![call("submit", "a", json!({}))]);
        let attempt = Attempt::new().await;
        let ledger = attempt.dir.path().join("proof-budget.json");
        let mut model =
            Model::on_wire(wire, vec![Reply::ContextLimit, summary, submit], false).await;
        model.client.budget = crate::budget::OutputBudget::open(ledger.clone(), Some(8))?;
        let out = attempt.run(&model, &[Arc::new(Submit)]).await;
        assert_eq!(out.termination, Termination::Submitted, "{:?}", out.error);
        assert_eq!((out.turns, out.usage.output_tokens), (1, 8));
        let requests = model.finish().await;
        let limits: Vec<_> = requests
            .iter()
            .map(|r| r.pointer(cap).unwrap().as_u64().unwrap())
            .collect();
        assert_eq!(limits, [8, 8, 7]);
        if wire == Wire::Chat {
            assert_eq!(requests[1]["tool_choice"], "none");
        } else {
            assert_eq!(
                requests[1]["toolConfig"]["tools"][0]["toolSpec"]["name"],
                "submit"
            );
        }
        let handoff = requests[2]["messages"].to_string();
        assert!(handoff.contains(TASK) && handoff.contains("Check lemma two."));
        let balance: Value = serde_json::from_slice(&fs::read(ledger)?)?;
        assert_eq!(balance, json!({"limit":8,"charged":8,"reported":8}));
    }
    Ok(())
}
