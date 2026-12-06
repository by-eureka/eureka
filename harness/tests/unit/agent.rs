use super::*;
use crate::{
    beam::Beam,
    responses::ModelConfig,
    sandbox::{Sandbox, SandboxSpec},
    tapis::TapisSpec,
    tools::{Finish, FinishReport, ReadFile, Role, Submit, WriteFile},
    trace::Trace,
    workflow::Workflow,
};
use std::{fs, path::Path, sync::Mutex, time::Duration};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    task::JoinHandle,
};
use worktrees::RelPath;

const TASK: &str = "Prove the equality in Main.lean";
const RULES: &str = "Preserve the supplied statement.";
const PROOF: &str = "theorem count : 1 + 1 = 2 := rfl\n";

enum Reply {
    Items(Vec<Value>),
    Terminal(&'static str, Vec<Value>, Value),
    ContextLimit,
    Wait(tokio::sync::oneshot::Sender<()>),
}

fn stream(terminal: &str, items: Vec<Value>, mut data: Value) -> String {
    data["usage"] = json!({"input_tokens":11,"output_tokens":7});
    let mut events = String::new();
    for item in items {
        let event = json!({"type":"response.output_item.done","item":item});
        events.push_str(&format!("data: {event}\n\n"));
    }
    let event = json!({"type":terminal,"response":data});
    events.push_str(&format!("data: {event}\n\n"));
    events
}

fn call(name: &str, id: &str, args: Value) -> Value {
    json!({"type":"function_call","call_id":id,"name":name,"arguments":args.to_string()})
}
fn message(text: &str) -> Value {
    json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]})
}

struct Model {
    client: Client,
    server: JoinHandle<Vec<Value>>,
}

impl Model {
    async fn new(replies: Vec<Reply>, logprobs: bool) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for reply in replies {
                let (socket, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(socket);
                let mut length = None;
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                assert_eq!(line, "POST /v1/responses HTTP/1.1\r\n");
                loop {
                    line.clear();
                    assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("content-length") {
                            length = Some(value.trim().parse::<usize>().unwrap());
                        }
                    }
                }
                let mut body = vec![0; length.unwrap()];
                reader.read_exact(&mut body).await.unwrap();
                requests.push(serde_json::from_slice(&body).unwrap());
                let (status, mime, response) = match reply {
                    Reply::ContextLimit => ("400 Bad Request", "application/json",
                        json!({"error":{"code":"context_length_exceeded","message":"input is too long"}}).to_string()),
                    Reply::Items(items) => ("200 OK", "text/event-stream", stream("response.completed", items, json!({}))),
                    Reply::Terminal(event, items, data) => ("200 OK", "text/event-stream", stream(event, items, data)),
                    Reply::Wait(started) => {
                        started.send(()).unwrap();
                        assert_eq!(reader.read(&mut [0]).await.unwrap(), 0, "the cancelled request must close");
                        continue;
                    }
                };
                let http = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                    response.len()
                );
                reader.get_mut().write_all(http.as_bytes()).await.unwrap();
            }
            requests
        });
        let client = Client::new(ModelConfig {
            base_url: url,
            api_key: "fixture".into(),
            model: "proof-model".into(),
            effort: "low".into(),
            max_output_tokens: 16384,
            logprobs,
            idle_timeout: Duration::from_secs(5),
            max_attempts: 1,
        })
        .unwrap();
        Self { client, server }
    }
    async fn finish(self) -> Vec<Value> {
        tokio::time::timeout(Duration::from_secs(5), self.server)
            .await
            .expect("unused scripted model response")
            .unwrap()
    }
}

struct Attempt {
    dir: TempDir,
    ctx: Ctx,
    config: AgentConfig,
}
impl Attempt {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let artifacts = dir.path().join("capture");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&artifacts).unwrap();
        fs::write(
            root.join("Main.lean"),
            "theorem count : 1 + 1 = 2 := by sorry\n",
        )
        .unwrap();
        fs::write(root.join("Helper.lean"), "def helper := 2\n").unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let mut command = tokio::process::Command::new("python3");
        command.arg(fixtures.join("agent_mcp.py"));
        let beam = Beam::spawn(command, &root).await.unwrap();
        let sandbox = Sandbox::create(
            &SandboxSpec {
                image: "fixture".into(),
                tapis: Some(TapisSpec {
                    backend: fixtures.join("agent_files.sh"),
                    artifacts: dir.path().join("pods"),
                }),
                network: "none".into(),
                packages: root.clone(),
                run_id: "unit".into(),
                memory_mib: 64,
                cpus: 1.0,
                pids: 16,
                env: vec![],
            },
            "lead",
            &root,
        )
        .await
        .unwrap();
        let target = RelPath::new("Main.lean").unwrap();
        let ctx = Ctx {
            id: "lead".into(),
            role: Role::Lead,
            root,
            proof_files: vec![target.clone(), RelPath::new("Helper.lean").unwrap()],
            target,
            beam: Arc::new(beam),
            sandbox: Arc::new(sandbox),
            trace: Arc::new(Trace::open(&dir.path().join("trace.jsonl")).unwrap()),
            ending: Mutex::new(None),
            artifacts,
            stop: Default::default(),
        };
        let config = AgentConfig {
            max_turns: 4,
            cache_dir: None,
            capture_requests: true,
            dont_give_up: false,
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
    assert_eq!(outcome.termination, "submitted");
    assert!(outcome.submitted && outcome.error.is_none());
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
    let calls: Vec<_> = events
        .iter()
        .filter(|e| e["event"] == "tool")
        .map(|e| e["call_id"].as_str().unwrap())
        .collect();
    assert_eq!(
        calls,
        ["unknown", "bad-json", "bad-path", "write", "read", "done"]
    );
}

#[tokio::test]
async fn swarm_turn_reminder_names_the_available_completion_tool_once() {
    for (tool, name, reminder) in [
        (
            Arc::new(Submit) as Arc<dyn Tool>,
            "submit",
            "submit your completed proof",
        ),
        (
            Arc::new(FinishReport(Workflow::Review)),
            "finish_report",
            "finish_report with the checked claims",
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
        let outcome = attempt.run(&model, &[tool]).await;
        assert_eq!(outcome.turns, 3);
        let requests = model.finish().await;
        for (turn, request) in requests.iter().enumerate() {
            let input = request["input"].to_string();
            assert_eq!(input.matches(reminder).count(), usize::from(turn > 0));
        }
    }
}

#[tokio::test]
async fn incomplete_plain_text_and_report_continuations_do_not_submit_a_proof() {
    let mut attempt = Attempt::new().await;
    attempt.config.dont_give_up = true;
    let model = Model::new(
        vec![
            Reply::Terminal(
                "response.incomplete",
                vec![message("partial")],
                json!({"incomplete_details":{"reason":"max_output_tokens"}}),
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
    assert_eq!(out.termination, "reported");
    assert!(!out.submitted);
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
    assert!(out.submitted && out.turns == 2);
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
    assert_eq!(attempt.run(&model, &[]).await.termination, "turn_limit");
    model.finish().await;
    attempt.ctx.stop.cancel();
    let model = Model::new(vec![], false).await;
    let cancelled = attempt.run(&model, &[]).await;
    assert_eq!(
        (cancelled.turns, cancelled.termination.as_str()),
        (0, "cancelled")
    );
    assert!(model.finish().await.is_empty());
}

#[tokio::test]
async fn compaction_preserves_files_task_usage_and_unique_request_numbers() {
    let mut attempt = Attempt::new().await;
    attempt.config.max_turns = 1;
    let model = Model::new(
        vec![
            Reply::ContextLimit,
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
    assert_eq!(failed.termination, "error");
    assert!(failed.error.unwrap().contains("logprobs requested"));
    assert_eq!(
        attempt.capture("response-0001.json")["items"][0]["content"][0]["text"],
        "unscored"
    );
    // Simulate an entry written by an older controller; it must not prevent recovery.
    let key = cache_path(
        &attempt.config,
        &attempt.capture("request-0001.json"),
        model.client.endpoint(),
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
        corrected.termination, "no_tool_calls",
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
                cache_path(&attempt.config, &body, model.client.endpoint()).unwrap(),
            )
            .unwrap();
        }
        let out = attempt.run(&model, &[]).await;
        assert_eq!(out.termination, "no_tool_calls");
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
    assert_eq!(out.termination, "error");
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
    store_completion(&attempt.config, &body, &response, model.client.endpoint());
    tokio::time::pause();
    let out = attempt.run(&model, &[stalled]).await;
    tokio::time::resume();
    assert!(attempt.ctx.stop.is_cancelled());
    assert_eq!(out.termination, "cancelled");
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
        assert_eq!(out.termination, "cancelled");
        assert!(!out.submitted && out.error.is_none());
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
    assert_eq!((out.turns, out.termination.as_str()), (1, "cancelled"));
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
        (out.turns, out.usage.input_tokens, out.submitted),
        (2, 33, true)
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
        assert_eq!(out.termination, "error");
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
    assert_eq!(out.termination, "error");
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
        (out.usage.output_tokens, out.termination.as_str()),
        (7, "error")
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
    for (input, reason) in [
        (Value::Null, "missing conversation"),
        (json!([]), "missing initial task"),
        (json!([{"type":"missing"}]), "decode initial task"),
    ] {
        let mut usage = Usage::default();
        let error = crate::compaction::compact(
            &model.client,
            &json!({"input":input}),
            &attempt.ctx,
            1,
            true,
            &mut usage,
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains(reason));
        assert_eq!(usage.input_tokens, 0);
        assert!(!attempt.ctx.artifacts.join("compaction-0001").exists());
    }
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
        (out.termination.as_str(), out.usage.input_tokens),
        ("error", 11)
    );
    assert!(out.error.unwrap().contains("response-0001.json"));
    assert!(!out.submitted && attempt.ctx.ending.lock().unwrap().is_none());
    assert!(!attempt.ctx.artifacts.join("response-0001.tmp").exists());
    model.finish().await;
}
