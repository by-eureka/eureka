use super::*;
use crate::model_fixture::{Model, Reply, call, message};
use crate::tapis::TapisSpec;
use std::fs;
use std::sync::{Condvar, OnceLock};
use tempfile::TempDir;
use worktrees::{Options, Pool, RelPath, Verification, Verifier, VerifyError};

const MAIN: &str = "import Helper\n\ntheorem main : True := by\n  trivial\n";
const SHORT: &str = "import Helper\ntheorem main : True := helper\n";
const HELPER: &str = "theorem helper : True := trivial\n";
const HANDOFF: &str = "theorem helper : True := by trivial\n";

struct FileVerifier {
    checked: Mutex<Vec<(String, String)>>,
    contenders: OnceLock<Condvar>,
    fail_after_build: OnceLock<PathBuf>,
}

impl Verifier for FileVerifier {
    fn policy_id(&self) -> &str {
        "orchestration-test"
    }

    fn prepare(&self, pool: &Pool) -> std::io::Result<()> {
        if let Some(build) = self.fail_after_build.get() {
            assert_eq!(
                fs::read_to_string(pool.store().join("source/Main.lean"))?,
                MAIN
            );
            let start = std::time::Instant::now();
            while !build.is_file() {
                if start.elapsed() > Duration::from_secs(10) {
                    return Err(std::io::Error::other("workspace did not build"));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            return Err(std::io::Error::other("invalid reference"));
        }
        Ok(())
    }

    fn verify(&self, input: &Verification<'_>) -> Result<String, VerifyError> {
        let main = fs::read_to_string(input.root().join("Main.lean"))?;
        let helper = fs::read_to_string(input.root().join("Helper.lean"))?;
        let mut checked = self.checked.lock().unwrap();
        checked.push((main.clone(), helper));
        if let Some(contenders) = self.contenders.get() {
            contenders.notify_all();
            let (_checked, timeout) = contenders
                .wait_timeout_while(checked, Duration::from_secs(15), |inputs| inputs.len() < 2)
                .unwrap();
            if timeout.timed_out() {
                return Err(
                    std::io::Error::other("both contenders did not reach verification").into(),
                );
            }
        }
        if main.starts_with("-- rejected") {
            Err(VerifyError::Rejected("fixture rejected the claim".into()))
        } else if main.starts_with("-- unavailable") {
            Err(std::io::Error::other("verifier unavailable").into())
        } else {
            Ok("fixture checked both files".into())
        }
    }
}

struct Run {
    dir: TempDir,
    h: Arc<Harness>,
    model: Model,
    verifier: Arc<FileVerifier>,
}

impl Run {
    async fn new(workflow: Workflow, replies: Vec<Reply>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        let artifacts = dir.path().join("attempts");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&artifacts).unwrap();
        fs::write(source.join("Main.lean"), MAIN).unwrap();
        fs::write(source.join("Helper.lean"), HELPER).unwrap();
        fs::write(
            source.join("proof-files.json"),
            r#"["Main.lean","Helper.lean"]"#,
        )
        .unwrap();
        fs::write(dir.path().join("SKILL.md"), "fixture guide").unwrap();
        let verifier = Arc::new(FileVerifier {
            checked: Mutex::new(Vec::new()),
            contenders: OnceLock::new(),
            fail_after_build: OnceLock::new(),
        });
        let options = Options {
            additional_targets: [RelPath::new("Helper.lean").unwrap()].into(),
            ..Default::default()
        };
        let pool = Pool::create(&source, dir.path(), options, verifier.clone()).unwrap();
        let task = pool.task(RelPath::new("Main.lean").unwrap()).unwrap();
        let model = Model::new(replies, false).await;
        let h = Arc::new(Harness {
            swarm: None,
            task,
            client: Client::new(model.client.config.clone()).unwrap(),
            workflow,
            sandbox: SandboxSpec {
                image: "fixture".into(),
                network: "none".into(),
                packages: source,
                run_id: "fixture".into(),
                memory_mib: 64,
                cpus: 1.0,
                pids: 12,
                tools: None,
                env: vec![],
                tapis: Some(TapisSpec {
                    backend: Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("tests/fixtures/orchestration_pod.py"),
                    artifacts: artifacts.clone(),
                }),
            },
            trace: Arc::new(Trace::open(&dir.path().join("events.jsonl")).unwrap()),
            agent: AgentConfig {
                remind_at_limit: false,
                max_empty_turns: 0,
                max_turns: 6,
                cache_dir: None,
                capture_requests: false,
                dont_give_up: false,
            },
            instructions: "orchestration test".into(),
            verify_shorter_at_limit: workflow == Workflow::Golf,
            guides: Arc::new(Guides::load(dir.path()).unwrap()),
            shell: true,
            shell_timeout: Duration::from_secs(5),
            stop: CancellationToken::new(),
            usage: Mutex::new(Usage::default()),
            artifacts,
            next_id: AtomicU64::new(1),
            extra_servers: vec![],
        });
        Self {
            dir,
            h,
            model,
            verifier,
        }
    }

    fn enable_swarm(&mut self) {
        use crate::coordination::{Board, Peer};
        let board = Board::open(
            self.dir.path(),
            "fixture",
            std::iter::once(Peer {
                id: "question".into(),
                capability: "prove",
                assignment: "prove".into(),
                targets: vec![],
            }),
        )
        .unwrap();
        Arc::get_mut(&mut self.h).unwrap().swarm = Some(SwarmTask {
            agent: board.activate("question", "test", &[]).unwrap(),
            library: None,
            tools: vec![],
            helper_budget: 0.into(),
            helper_model: None,
        });
    }

    fn flag(&self, name: &str) {
        fs::write(self.h.artifacts.join(name), "").unwrap();
    }

    fn events(&self) -> Vec<Value> {
        fs::read_to_string(self.dir.path().join("events.jsonl"))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn saved(&self, id: &str) -> Value {
        let report: Value = serde_json::from_slice(
            &fs::read(self.h.artifacts.join(id).join("result.json")).unwrap(),
        )
        .unwrap();
        let events = self.events();
        let ends: Vec<_> = events
            .iter()
            .filter(|e| e["attempt"] == id && e["event"] == "attempt_end")
            .collect();
        assert_eq!(ends.len(), 1);
        for (k, v) in report.as_object().unwrap() {
            assert_eq!(ends[0][k], *v, "{k}");
        }
        report
    }

    async fn attempt(&self, id: &str, role: Role, seed: Option<Sources>) -> AttemptResult {
        self.h
            .run_attempt(
                id.into(),
                "fixture".into(),
                "check the project".into(),
                seed,
                role,
                self.h.stop.child_token(),
            )
            .await
            .unwrap()
    }
}

/// Run `work` until the fixture withholds a sync reply, then pass its deadline.
async fn past_sync_deadline<T>(run: &Run, work: impl Future<Output = T>) -> T {
    tokio::pin!(work);
    while !run.h.artifacts.join("stalled").is_file() {
        tokio::select! {
            biased;
            _ = &mut work => panic!("the sync must stall"),
            () = tokio::time::sleep(Duration::from_millis(10)) => {}
        }
    }
    tokio::select! {
        biased;
        _ = &mut work => panic!("the sync must stall"),
        () = tokio::task::yield_now() => {}
    }
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(601)).await;
    tokio::time::resume();
    work.await
}

fn write(path: &str, text: &str) -> Value {
    call("write_file", "edit", json!({"path":path, "content":text}))
}

fn submit() -> Value {
    call("submit", "done", json!({"note":"ready"}))
}

#[test]
fn golf_counts_empty_files_blank_lines_and_unterminated_source() {
    for (source, expected) in [("", 0), ("\n", 1), ("α\n\n", 2), ("α\r\nβ", 2)] {
        assert_eq!(source_lines(source.as_bytes()), expected, "{source:?}");
    }
}

#[tokio::test]
async fn verified_candidates_publish_once_and_later_contenders_get_the_same_winner() {
    let run = Run::new(
        Workflow::Prove,
        vec![
            Reply::Items(vec![write("Main.lean", SHORT), submit()]),
            Reply::Items(vec![write("Helper.lean", HANDOFF), submit()]),
        ],
    )
    .await;
    let (one, two) = tokio::join!(
        run.attempt("first", Role::Lead, None),
        run.attempt("second", Role::Lead, None)
    );
    for a in [&one, &two] {
        let r = run.saved(&a.id);
        assert_eq!(r["status"], "verified");
        assert_eq!(r["usage"]["input_tokens"], 11);
        let build: Vec<String> =
            serde_json::from_slice(&fs::read(a.artifacts.join("tapis/build.json")).unwrap())
                .unwrap();
        assert!(build.contains(&"+Main".into()) && build.contains(&"+Helper".into()));
        assert!(a.artifacts.join("tapis/deleted").is_file());
        assert!(a.candidate.as_ref().unwrap().join("Helper.lean").is_file());
    }
    let (Verdict::Verified(a), Verdict::Verified(b)) = (one.verdict, two.verdict) else {
        panic!("expected two verified candidates")
    };
    let (left, right) = tokio::join!(run.h.publish(a), run.h.publish(b));
    let (winner, other) = (left.unwrap(), right.unwrap());
    assert_eq!(winner.root(), other.root());
    assert_eq!(winner.report().unwrap(), "fixture checked both files");
    let id = winner.agent().unwrap();
    let winning_copy = run.h.artifacts.join(&id).join("candidate");
    for name in ["Main.lean", "Helper.lean"] {
        assert_eq!(
            fs::read(winner.root().join(name)).unwrap(),
            fs::read(winning_copy.join(name)).unwrap()
        );
    }
    assert!(run.h.stop.is_cancelled());
    assert_eq!(run.h.usage.lock().unwrap().input_tokens, 22);
    assert_eq!(run.model.finish().await.len(), 2);
}

#[tokio::test]
async fn independent_leads_keep_both_verified_receipts_and_one_winner() {
    let run = Run::new(
        Workflow::Prove,
        vec![
            Reply::Items(vec![write("Main.lean", SHORT), submit()]),
            Reply::Items(vec![write("Helper.lean", HANDOFF), submit()]),
        ],
    )
    .await;
    run.verifier.contenders.set(Condvar::new()).unwrap();
    let (winner, reports) = run.h.independent(2, "check", None).await.unwrap();
    assert!(reports.is_empty());
    let winner = winner.unwrap();
    assert_eq!(winner.root(), run.h.task.winner().unwrap().unwrap().root());
    let winner_id = winner.agent().unwrap();
    let mut recorded_sources = Vec::new();
    for id in ["attempt-000001", "attempt-000002"] {
        assert_eq!(run.saved(id)["status"], "verified");
        let candidate = run.h.artifacts.join(id).join("candidate");
        let source = fs::read_to_string(candidate.join("Main.lean")).unwrap();
        if id == winner_id {
            assert_eq!(
                fs::read_to_string(winner.root().join("Main.lean")).unwrap(),
                source
            );
            assert_eq!(
                fs::read(winner.root().join("Helper.lean")).unwrap(),
                fs::read(candidate.join("Helper.lean")).unwrap()
            );
        }
        recorded_sources.push(source);
    }
    assert_ne!(recorded_sources[0], recorded_sources[1]);
    assert!(run.h.stop.is_cancelled());
    assert_eq!(run.model.finish().await.len(), 2);
}

#[tokio::test]
async fn parallel_receipt_failures_keep_each_attempt_path() {
    let mut run = Run::new(Workflow::Prove, vec![]).await;
    Arc::get_mut(&mut run.h).unwrap().agent.max_turns = 0;
    run.flag("fail-receipt");
    let error = run.h.independent(2, "check", None).await.unwrap_err();
    let diagnostic = format!("{error:#}");
    for id in ["attempt-000001", "attempt-000002"] {
        let artifacts = run.h.artifacts.join(id);
        assert!(
            diagnostic.contains(artifacts.join("result.json").to_str().unwrap()),
            "{diagnostic}"
        );
        assert_eq!(
            fs::read_to_string(artifacts.join("result.tmp")).unwrap(),
            "existing receipt writer"
        );
    }
    assert!(run.h.task.winner().unwrap().is_none());
    assert!(run.events().iter().any(|event| event["event"] == "run_end"));
    run.model.finish().await;
}

#[tokio::test]
async fn rejected_proofs_and_operational_failures_retain_distinct_results_and_saved_sources() {
    for (prefix, status, rounds) in [
        ("-- rejected", "rejected", 1),
        ("-- unavailable", "failed", 2),
    ] {
        let source = format!("{prefix}\n{MAIN}");
        let run = Run::new(
            Workflow::Prove,
            vec![Reply::Items(vec![write("Main.lean", &source), submit()])],
        )
        .await;
        let (winner, reports) = run.h.independent(1, "check", None).await.unwrap();
        assert!(winner.is_none() && reports.is_empty());
        assert_eq!(run.verifier.checked.lock().unwrap().len(), rounds);
        let r = run.saved("attempt-000001");
        assert_eq!(r["status"], status);
        assert_eq!(r["termination"], "submitted");
        assert!(r["submitted"].as_bool().unwrap());
        assert_eq!(
            fs::read_to_string(Path::new(r["candidate"].as_str().unwrap()).join("Main.lean"))
                .unwrap(),
            source
        );
        assert!(!run.h.stop.is_cancelled());
        assert_eq!(run.model.finish().await.len(), 1);
    }
}

#[tokio::test]
async fn independent_reports_are_sorted_and_expose_only_the_review_tools() {
    let report = || {
        Reply::Items(vec![call(
            "finish_report",
            "note",
            json!({"note":"review finding"}),
        )])
    };
    let mut run = Run::new(Workflow::Review, vec![report(), report()]).await;
    Arc::get_mut(&mut run.h)
        .unwrap()
        .extra_servers
        .push(ExtraServer {
            name: "source".into(),
            command: "extra-test-peer".into(),
            args: vec![],
        });
    let (winner, reports) = run.h.independent(2, "review", None).await.unwrap();
    assert!(winner.is_none());
    let expected: Vec<_> = ["attempt-000001", "attempt-000002"]
        .into_iter()
        .map(|id| run.h.artifacts.join(id).join("result.json"))
        .collect();
    assert_eq!(reports, expected);
    for id in ["attempt-000001", "attempt-000002"] {
        let r = run.saved(id);
        assert_eq!(r["note"], "review finding");
        assert_eq!(r["status"], "reported");
        assert_eq!(r["submitted"], false);
    }
    assert!(run.verifier.checked.lock().unwrap().is_empty());
    for req in run.model.finish().await {
        let names: Vec<_> = req["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"finish_report") && names.contains(&"mcp_source_inspect"));
        for name in [
            "write_file",
            "shell",
            "apply_patch",
            "submit",
            "mcp_source_modify",
            "spawn_subagents",
        ] {
            assert!(!names.contains(&name), "{name}");
        }
    }
}

#[tokio::test]
async fn a_damaged_read_only_project_or_incomplete_capture_never_reaches_verification() {
    for (flag, workflow, reason) in [
        ("fail-capture", Workflow::Prove, "Helper.lean"),
        ("changed-during-review", Workflow::Review, "source changed"),
    ] {
        let action = if workflow == Workflow::Prove {
            submit()
        } else {
            call("finish_report", "note", json!({"note":"review"}))
        };
        let run = Run::new(workflow, vec![Reply::Items(vec![action])]).await;
        run.flag(flag);
        let a = run.attempt("broken", Role::Lead, None).await;
        let r = run.saved(&a.id);
        assert_eq!(r["status"], "failed");
        assert!(r["detail"].as_str().unwrap().contains(reason), "{r}");
        assert!(r["candidate"].is_null());
        assert!(run.verifier.checked.lock().unwrap().is_empty());
        assert_eq!(run.model.finish().await.len(), 1);
    }
}

#[tokio::test]
async fn startup_errors_preserve_the_seed_and_diagnose_can_report_a_sync_failure() {
    for flag in ["fail-create", "sync-error"] {
        let run = Run::new(Workflow::Prove, vec![]).await;
        run.flag(flag);
        let seed = [(RelPath::new("Main.lean").unwrap(), SHORT.to_owned())].into();
        let a = run.attempt("broken", Role::Lead, Some(seed)).await;
        let r = run.saved(&a.id);
        assert_eq!(r["status"], "failed");
        assert_eq!(r["termination"], "startup_error");
        assert_eq!(r["turns"], 0);
        assert_eq!(a.target_text.as_deref(), Some(SHORT));
        assert!(run.verifier.checked.lock().unwrap().is_empty());
        assert!(run.model.finish().await.is_empty());
    }
    let run = Run::new(
        Workflow::Diagnose,
        vec![Reply::Items(vec![call(
            "finish_report",
            "note",
            json!({"note":"sync failed"}),
        )])],
    )
    .await;
    run.flag("sync-error");
    let a = run.attempt("diagnose", Role::Lead, None).await;
    assert_eq!(run.saved(&a.id)["status"], "reported");
    assert!(
        run.events()
            .iter()
            .any(|e| e["event"] == "diagnose_initial_sync")
    );
    run.model.finish().await;
}

#[tokio::test]
async fn a_draft_that_never_finishes_checking_still_reaches_the_model_for_repair() {
    let run = Run::new(
        Workflow::Prove,
        vec![Reply::Items(vec![write("Main.lean", SHORT), submit()])],
    )
    .await;
    run.flag("stall-start");
    let endless = format!("{MAIN}#eval endless\n");
    let seed = [(RelPath::new("Main.lean").unwrap(), endless)].into();
    let a = past_sync_deadline(&run, run.attempt("stuck", Role::Lead, Some(seed))).await;
    assert_eq!(run.saved(&a.id)["status"], "verified");
    assert_eq!(a.target_text.as_deref(), Some(SHORT));
    assert!(run.h.artifacts.join("reset").is_file());
    assert!(
        run.events()
            .iter()
            .any(|e| e["event"] == "initial_sync_timeout")
    );
    let requests = run.model.finish().await;
    assert_eq!(requests.len(), 1);
    assert!(requests[0]["input"].to_string().contains("never ends"));
}

#[tokio::test]
async fn a_deferred_pod_stop_is_retried_after_the_captured_files_are_verified() {
    let run = Run::new(
        Workflow::Prove,
        vec![Reply::Items(vec![write("Main.lean", SHORT), submit()])],
    )
    .await;
    run.flag("defer-delete");
    let (winner, _) = run.h.independent(1, "submit", None).await.unwrap();
    let winner = winner.unwrap();
    assert_eq!(fs::read_to_string(winner.file()).unwrap(), SHORT);
    let pod = run.h.artifacts.join(winner.agent().unwrap()).join("tapis");
    assert!(pod.join("delete-retried").is_file() && pod.join("deleted").is_file());
    assert!(
        run.events()
            .iter()
            .any(|e| e["event"] == "pod_cleanup_deferred")
    );
    assert_eq!(run.verifier.checked.lock().unwrap().len(), 1);
    run.model.finish().await;
}

#[tokio::test]
async fn golf_verification_at_the_limit_counts_all_files_and_keeps_the_submission_flag() {
    for (helper, qualified) in [
        (HELPER, true),
        (
            "-- one\n-- two\n-- three\ntheorem helper : True := trivial\n",
            false,
        ),
    ] {
        let mut run = Run::new(
            Workflow::Golf,
            vec![Reply::Items(vec![
                write("Main.lean", SHORT),
                write("Helper.lean", helper),
            ])],
        )
        .await;
        Arc::get_mut(&mut run.h).unwrap().agent.max_turns = 1;
        let a = run.attempt("golf", Role::Lead, None).await;
        let r = run.saved(&a.id);
        assert_eq!(
            r["status"],
            if qualified {
                "verified"
            } else {
                "not_submitted"
            }
        );
        assert_eq!(r["submitted"], false);
        assert_eq!(r["termination"], "turn_limit");
        assert_eq!(
            run.verifier.checked.lock().unwrap().len(),
            usize::from(qualified)
        );
        if qualified {
            assert!(
                run.events()
                    .iter()
                    .any(|e| e["event"] == "verification_start"
                        && e["trigger"] == "shorter_at_turn_limit")
            );
        }
        run.model.finish().await;
    }
}

#[tokio::test]
async fn a_failed_reference_joins_the_workspace_build_without_contacting_the_model() {
    let mut run = Run::new(Workflow::Autoprove, vec![]).await;
    run.enable_swarm();
    let build = run.h.artifacts.join("worker/tapis/build.json");
    run.verifier.fail_after_build.set(build).unwrap();
    let seed = [(RelPath::new("Main.lean").unwrap(), SHORT.to_owned())].into();
    let attempt = run.attempt("worker", Role::Lead, Some(seed)).await;
    let saved = run.saved(&attempt.id);
    assert_eq!(saved["termination"], "startup_error");
    assert!(
        saved["detail"]
            .as_str()
            .unwrap()
            .contains("invalid reference")
    );
    assert!(run.events().iter().any(|e| e["event"] == "initial_build"));
    assert!(attempt.artifacts.join("tapis/deleted").is_file());
    assert_eq!(attempt.target_text.as_deref(), Some(SHORT));
    assert!(run.model.finish().await.is_empty());
}

#[tokio::test]
async fn only_swarm_proof_leads_get_checked_when_their_turn_budget_runs_out() {
    use Role::{Lead, Subagent};
    use Workflow::{Autoformalize, Autoprove, Disprove};
    for (workflow, role, end, expected) in [
        (Disprove, Lead, "turn_limit", "verified"),
        (Autoprove, Lead, "turn_limit", "verified"),
        (Autoprove, Lead, "empty_turn_limit", "verified"),
        (Autoprove, Subagent, "turn_limit", "not_submitted"),
        (Autoformalize, Lead, "turn_limit", "not_submitted"),
    ] {
        let mut replies = vec![Reply::Items(vec![write("Main.lean", SHORT)])];
        if end == "empty_turn_limit" {
            replies.push(Reply::Terminal(
                "response.incomplete",
                vec![],
                json!({"incomplete_details":{"reason":"max_output_tokens"}}),
            ));
        }
        let mut run = Run::new(workflow, replies).await;
        run.enable_swarm();
        let h = Arc::get_mut(&mut run.h).unwrap();
        h.agent.max_turns = if end == "empty_turn_limit" { 5 } else { 1 };
        h.agent.max_empty_turns = 1;
        let result = run.attempt("last", role, None).await;
        let saved = run.saved(&result.id);
        assert_eq!(saved["termination"], end);
        assert_eq!(saved["submitted"], false);
        assert_eq!(saved["status"], expected);
        assert_eq!(
            run.events()
                .iter()
                .any(|e| e["event"] == "verification_start" && e["trigger"] == "swarm_turn_limit"),
            expected == "verified"
        );
        run.model.finish().await;
    }
}

#[tokio::test]
async fn a_shorter_candidate_is_saved_without_verification_if_cancelled_during_capture() {
    let mut run = Run::new(
        Workflow::Golf,
        vec![Reply::Items(vec![write("Main.lean", SHORT)])],
    )
    .await;
    Arc::get_mut(&mut run.h).unwrap().agent.max_turns = 1;
    run.flag("pause-capture");
    let cancel = async {
        tokio::time::timeout(Duration::from_secs(10), async {
            while !run.h.artifacts.join("capture-started").is_file() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        run.h.stop.cancel();
        run.flag("resume-capture");
    };
    let (attempt, ()) = tokio::join!(run.attempt("golf", Role::Lead, None), cancel);
    let receipt = run.saved(&attempt.id);
    assert_eq!(receipt["status"], "not_submitted");
    assert_eq!(receipt["termination"], "turn_limit");
    assert_eq!(attempt.target_text.as_deref(), Some(SHORT));
    assert!(run.verifier.checked.lock().unwrap().is_empty());
    assert!(attempt.artifacts.join("tapis/deleted").is_file());
    run.model.finish().await;
}

#[tokio::test]
async fn golf_capture_failure_prevents_automatic_verification() {
    let mut run = Run::new(
        Workflow::Golf,
        vec![Reply::Items(vec![write("Main.lean", SHORT)])],
    )
    .await;
    Arc::get_mut(&mut run.h).unwrap().agent.max_turns = 1;
    run.flag("fail-capture");
    let attempt = run.attempt("golf", Role::Lead, None).await;
    let receipt = run.saved(&attempt.id);
    assert_eq!(receipt["termination"], "turn_limit");
    assert_eq!(receipt["status"], "failed");
    assert!(
        receipt["detail"]
            .as_str()
            .unwrap()
            .contains("cannot collect Helper.lean")
    );
    assert!(run.verifier.checked.lock().unwrap().is_empty());
    run.model.finish().await;
}

#[tokio::test]
async fn golf_helpers_can_save_a_shorter_draft_without_shell_or_automatic_verification() {
    let mut run = Run::new(
        Workflow::Golf,
        vec![Reply::Items(vec![write("Main.lean", SHORT)])],
    )
    .await;
    let settings = Arc::get_mut(&mut run.h).unwrap();
    settings.agent.max_turns = 1;
    settings.shell = false;
    let helper = run.attempt("helper", Role::Subagent, None).await;
    let result = run.saved(&helper.id);
    assert_eq!(result["termination"], "turn_limit");
    assert_eq!(result["status"], "not_submitted");
    assert_eq!(helper.target_text.as_deref(), Some(SHORT));
    assert!(run.verifier.checked.lock().unwrap().is_empty());
    let requests = run.model.finish().await;
    let tools = requests[0]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|spec| spec["name"] == "write_file"));
    assert!(!tools.iter().any(|spec| spec["name"] == "shell"));
}

#[tokio::test]
async fn unreadable_lean_text_leaves_a_failed_attempt_record_and_the_original_candidate_bytes() {
    for (role, path) in [
        (Role::Lead, "Main.lean"),
        (Role::Lead, "Helper.lean"),
        (Role::Subagent, "Helper.lean"),
    ] {
        let action = if role == Role::Lead {
            submit()
        } else {
            call("finish", "handoff", json!({"note":"candidate"}))
        };
        let run = Run::new(Workflow::Prove, vec![Reply::Items(vec![action])]).await;
        run.flag(&format!("invalid-{path}"));
        let a = run.attempt("invalid", role, None).await;
        let r = run.saved(&a.id);
        assert_eq!(r["status"], "failed");
        let detail = r["detail"].as_str().unwrap();
        assert!(
            detail.contains(path) && detail.contains("UTF-8"),
            "{detail}"
        );
        assert_eq!(r["usage"]["input_tokens"], 11);
        assert_eq!(
            fs::read(a.candidate.unwrap().join(path)).unwrap(),
            b"\xffbroken source"
        );
        assert!(a.files.is_empty() && a.target_text.is_none());
        assert!(run.verifier.checked.lock().unwrap().is_empty());
        run.model.finish().await;
    }
}

#[tokio::test]
async fn a_lead_collects_a_helpers_private_edits_exactly_once_before_submitting() {
    fn answer(body: &Value) -> Vec<Value> {
        let id = body["prompt_cache_key"].as_str().unwrap();
        if id != "attempt-000001" {
            assert_eq!(id, "attempt-000002");
            assert!(body["input"][0].to_string().contains("prove the helper"));
            let tools = body["tools"].as_array().unwrap();
            assert!(tools.iter().any(|t| t["name"] == "finish"));
            assert!(
                !tools
                    .iter()
                    .any(|t| t["name"] == "spawn_subagents" || t["name"] == "submit")
            );
            return vec![
                write("Helper.lean", HANDOFF),
                call("finish", "done", json!({"note":"helper ready"})),
            ];
        }
        let outputs: Vec<_> = body["input"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i["type"] == "function_call_output")
            .collect();
        match outputs.as_slice() {
            [] => vec![call(
                "spawn_subagents",
                "spawn",
                json!({"tasks":[{"label":"assistant","instructions":"prove the helper"}]}),
            )],
            [_] => vec![call("wait_subagents", "wait", json!({}))],
            [_, result] => {
                let report: Value =
                    serde_json::from_str(result["output"].as_str().unwrap()).unwrap();
                assert_eq!(report["remaining"], 0);
                let child = &report["completed"][0];
                assert_eq!(child["status"], "finished");
                assert_eq!(child["note"], "helper ready");
                assert_eq!(child["target_text"], SHORT);
                assert_eq!(child["files"]["Main.lean"], SHORT);
                assert_eq!(child["files"]["Helper.lean"], HANDOFF);
                vec![call("wait_subagents", "again", json!({}))]
            }
            [_, _, empty] => {
                assert_eq!(
                    serde_json::from_str::<Value>(empty["output"].as_str().unwrap()).unwrap(),
                    json!({"completed":[],"remaining":0})
                );
                vec![submit()]
            }
            _ => panic!("unexpected lead history"),
        }
    }
    let run = Run::new(
        Workflow::Prove,
        (0..5).map(|_| Reply::ForRequest(answer)).collect(),
    )
    .await;
    let seed = [(RelPath::new("Main.lean").unwrap(), SHORT.to_owned())].into();
    let (winner, _) = run.h.independent(1, "lead", Some(&seed)).await.unwrap();
    let winner = winner.unwrap();
    assert_eq!(fs::read_to_string(winner.file()).unwrap(), SHORT);
    assert_eq!(
        fs::read_to_string(winner.root().join("Helper.lean")).unwrap(),
        HELPER
    );
    assert_eq!(run.saved("attempt-000002")["status"], "finished");
    assert_eq!(run.saved("attempt-000001")["status"], "verified");
    assert_eq!(run.verifier.checked.lock().unwrap().len(), 1);
    assert_eq!(run.h.usage.lock().unwrap().input_tokens, 55);
    assert_eq!(run.model.finish().await.len(), 5);
}

#[tokio::test]
async fn a_swarm_reserves_its_shared_budget_and_routes_only_the_child_to_the_helper_model() {
    use crate::coordination::{Board, Peer};
    let mut run = Run::new(
        Workflow::Prove,
        vec![
            Reply::ForRequest(|b| {
                assert!(
                    b["tools"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|t| t["name"] == "search_library")
                );
                assert!(
                    b["tools"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|t| t["name"] == "coordinate")
                );
                let input = b["input"].to_string();
                assert!(input.contains("Direct peer notes available (1)"));
                assert!(!input.contains("Start with add_comm"));
                let task = json!({"label":"child","instructions":"check helper"});
                vec![call(
                    "spawn_subagents",
                    "over",
                    json!({"tasks":[task,task]}),
                )]
            }),
            Reply::ForRequest(|b| {
                assert!(b["input"].to_string().contains("2 requested, 1 remaining"));
                assert_eq!(
                    b["input"]
                        .to_string()
                        .matches("Direct peer notes available")
                        .count(),
                    1
                );
                vec![
                    call("read_messages", "read", json!({"offset":0})),
                    call(
                        "spawn_subagents",
                        "one",
                        json!({"tasks":[{"label":"child","instructions":"check helper"}]}),
                    ),
                    call("wait_subagents", "wait", json!({})),
                ]
            }),
            Reply::ForRequest(|b| {
                assert_eq!(b["model"], "child-model");
                assert!(
                    b["tools"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|t| t["name"] == "search_library")
                );
                assert!(!b["input"].to_string().contains("Direct peer notes"));
                assert!(!b["input"].to_string().contains("Start with add_comm"));
                assert!(!b["tools"].as_array().unwrap().iter().any(|t| matches!(
                    t["name"].as_str(),
                    Some("coordinate" | "read_messages" | "spawn_subagents")
                )));
                vec![call("finish", "end", json!({"note":"child complete"}))]
            }),
            Reply::ForRequest(|b| {
                assert_eq!(b["model"], "proof-model");
                assert!(b["input"].to_string().contains("Start with add_comm"));
                assert!(b["input"].to_string().contains("child complete"));
                vec![submit()]
            }),
        ],
    )
    .await;
    let board = Board::open(
        run.dir.path(),
        "fixture",
        ["lead", "peer"].into_iter().map(|id| Peer {
            id: id.into(),
            capability: "prove",
            assignment: "prove".into(),
            targets: vec![],
        }),
    )
    .unwrap();
    board
        .activate("peer", "sender", &[])
        .unwrap()
        .send("lead", "Start with add_comm")
        .unwrap();
    let path = run.dir.path().join("index.sqlite");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE versions(name, revision);
         INSERT INTO versions VALUES ('TauCeti','v1');
         CREATE VIRTUAL TABLE library USING fts5(topic, name, signature, location UNINDEXED);",
        )
        .unwrap();
    let h = Arc::get_mut(&mut run.h).unwrap();
    h.swarm = Some(SwarmTask {
        agent: board.activate("lead", "test", &[]).unwrap(),
        library: Some(agent::research::Library::open(path).unwrap()),
        tools: vec![],
        helper_budget: 1.into(),
        helper_model: Some("child-model".into()),
    });
    let seed = [(RelPath::new("Main.lean").unwrap(), SHORT.to_owned())].into();
    assert!(
        run.h
            .independent(1, "lead", Some(&seed))
            .await
            .unwrap()
            .0
            .is_some()
    );
    assert_eq!(
        run.h
            .swarm
            .as_ref()
            .unwrap()
            .helper_budget
            .load(Ordering::Relaxed),
        0
    );
    assert_eq!(
        run.events()
            .iter()
            .filter(|e| e["event"] == "inbox_notice")
            .count(),
        1
    );
    assert_eq!(
        run.events()
            .iter()
            .filter(|e| e["event"] == "child_spawn")
            .count(),
        1
    );
    let requests = run.model.finish().await;
    let start = requests[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "spawn_subagents")
        .unwrap();
    assert_eq!(start["parameters"]["properties"]["tasks"]["maxItems"], 1);
}

#[tokio::test]
async fn a_failed_seed_check_and_invalid_spawn_requests_do_not_allocate_children() {
    let run = Run::new(
        Workflow::Autoprove,
        vec![
            Reply::Items(vec![
                call("spawn_subagents", "missing", json!({})),
                call("spawn_subagents", "empty", json!({"tasks":[]})),
                call(
                    "spawn_subagents",
                    "large",
                    json!({"tasks":vec![json!({"label":"a","instructions":"b"});9]}),
                ),
                call(
                    "spawn_subagents",
                    "label",
                    json!({"tasks":[{"instructions":"b"}]}),
                ),
                call(
                    "spawn_subagents",
                    "instructions",
                    json!({"tasks":[{"label":"a"}]}),
                ),
                call(
                    "spawn_subagents",
                    "bad-seed",
                    json!({"tasks":[{"label":"a","instructions":"b"}]}),
                ),
            ]),
            Reply::Items(vec![message("needs repair")]),
        ],
    )
    .await;
    run.flag("bad-seed");
    let a = run.attempt("lead", Role::Lead, None).await;
    assert_eq!(run.saved(&a.id)["status"], "not_submitted");
    assert_eq!(a.last_message.as_deref(), Some("needs repair"));
    assert!(!run.events().iter().any(|e| e["event"] == "child_spawn"));
    let req = run.model.finish().await;
    let messages: Vec<_> = req[1]["input"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i.get("output").and_then(Value::as_str))
        .collect();
    assert_eq!(messages.len(), 6);
    for (actual, reason) in messages.iter().zip([
        "missing tasks",
        "1..8",
        "1..8",
        "missing label",
        "missing instructions",
        "repair the seed",
    ]) {
        assert!(
            actual.starts_with("ERROR:") && actual.contains(reason),
            "{actual}"
        );
    }
}

#[tokio::test]
async fn malformed_slow_and_unready_seed_syncs_leave_the_helper_queue_empty() {
    for (flag, detail) in [
        ("stall-seed", "Remove or shrink its slow command"),
        ("invalid-sync", "invalid sync response"),
        ("unready-seed", "repair the seed"),
    ] {
        let run = Run::new(
            Workflow::Autoprove,
            vec![
                Reply::Items(vec![call(
                    "spawn_subagents",
                    "check",
                    json!({"tasks":[{"label":"helper","instructions":"inspect the project"}]}),
                )]),
                Reply::Items(vec![message("will continue alone")]),
            ],
        )
        .await;
        run.flag(flag);
        let lead = run.attempt("lead", Role::Lead, None);
        if flag == "stall-seed" {
            past_sync_deadline(&run, lead).await;
        } else {
            lead.await;
        }
        assert!(
            !run.events()
                .iter()
                .any(|event| event["event"] == "child_spawn")
        );
        let requests = run.model.finish().await;
        let output = requests[1]["input"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|item| item.get("output").and_then(Value::as_str))
            .unwrap();
        assert!(
            output.starts_with("ERROR:") && output.contains(detail),
            "{output}"
        );
    }
}

#[tokio::test]
async fn seed_paths_outside_the_declared_targets_stop_the_run_before_any_pod_or_model_request() {
    let run = Run::new(Workflow::Prove, vec![]).await;
    let seed = [(RelPath::new("Other.lean").unwrap(), "out of scope".into())].into();
    let err = run.h.independent(1, "lead", Some(&seed)).await.unwrap_err();
    assert!(err.to_string().contains("invalid seed path Other.lean"));
    assert!(run.h.stop.is_cancelled());
    assert!(!run.h.artifacts.join("attempt-000001/tapis").exists());
    assert!(run.model.finish().await.is_empty());
}

#[tokio::test]
async fn cancelling_the_lead_while_a_helper_is_calling_the_model_joins_and_captures_both_attempts()
{
    let (started, ready) = tokio::sync::oneshot::channel();
    let run = Run::new(
        Workflow::Prove,
        vec![
            Reply::Items(vec![
                call(
                    "spawn_subagents",
                    "spawn",
                    json!({"tasks":[{"label":"helper","instructions":"inspect"}]}),
                ),
                call("wait_subagents", "wait", json!({})),
            ]),
            Reply::Wait(started),
        ],
    )
    .await;
    let cancel = async {
        tokio::time::timeout(Duration::from_secs(5), ready)
            .await
            .unwrap()
            .unwrap();
        run.h.stop.cancel();
    };
    let (result, ()) = tokio::join!(run.h.independent(1, "lead", None), cancel);
    let (winner, reports) = result.unwrap();
    assert!(winner.is_none() && reports.is_empty());
    for id in ["attempt-000001", "attempt-000002"] {
        let record = run.saved(id);
        assert_eq!(record["termination"], "cancelled");
        assert_eq!(record["status"], "not_submitted");
        assert!(run.h.artifacts.join(id).join("tapis/deleted").is_file());
    }
    assert_eq!(run.h.usage.lock().unwrap().input_tokens, 11);
    assert_eq!(run.model.finish().await.len(), 2);
}

#[tokio::test]
async fn collected_child_errors_reach_the_lead_and_shutdown_drains_remaining_work() {
    let mut tasks = Children {
        running: JoinSet::new(),
        stop: CancellationToken::new(),
    };
    let stop = tasks.stop.clone();
    let finished = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let observed = finished.clone();
    tasks.running.spawn(async move {
        stop.cancelled().await;
        observed.store(true, Ordering::SeqCst);
        Err(anyhow!("child could not finish"))
    });
    let error = tasks.close().await.unwrap_err();
    assert!(error.to_string().contains("child could not finish"));
    assert!(finished.load(Ordering::SeqCst) && tasks.running.is_empty());
    let task = tokio::spawn(async { Err(anyhow!("child startup failed")) });
    let report = child_report(task.await);
    assert_eq!(report["status"], "failed");
    assert_eq!(report["detail"], "child startup failed");
}

#[tokio::test]
async fn a_wait_delivers_all_already_finished_children_once() {
    let mut run = Run::new(
        Workflow::Prove,
        vec![Reply::Items(vec![call(
            "finish",
            "done",
            json!({"note":"single file ready"}),
        )])],
    )
    .await;
    let pool = Pool::create(
        &run.dir.path().join("source"),
        run.dir.path(),
        Options::default(),
        run.verifier.clone(),
    )
    .unwrap();
    Arc::get_mut(&mut run.h).unwrap().task = pool.task(RelPath::new("Main.lean").unwrap()).unwrap();
    let child = run.attempt("helper", Role::Subagent, None).await;
    let mut running = JoinSet::new();
    let ready = [
        running.spawn(async { Ok(child) }),
        running.spawn(async { Err(anyhow!("another helper failed to start")) }),
    ];
    tokio::time::timeout(Duration::from_secs(5), async {
        while !ready.iter().all(tokio::task::AbortHandle::is_finished) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let children = Arc::new(tokio::sync::Mutex::new(Children {
        running,
        stop: CancellationToken::new(),
    }));
    let tool = Subagents {
        harness: Arc::downgrade(&run.h),
        children,
        action: ChildAction::Wait,
    };
    let dir = tempfile::tempdir().unwrap();
    let ctx = crate::tool_fixture::context(dir.path()).await;
    let data: Value = serde_json::from_str(&tool.call(json!({}), &ctx).await.unwrap()).unwrap();
    let completed = data["completed"].as_array().unwrap();
    assert_eq!(data["remaining"], 0);
    assert_eq!(completed.len(), 2);
    let finished = completed
        .iter()
        .find(|result| result["status"] == "finished")
        .unwrap();
    assert_eq!(finished["note"], "single file ready");
    assert_eq!(finished["target_text"], MAIN);
    assert!(finished.get("files").is_none());
    let failed = completed
        .iter()
        .find(|result| result["status"] == "failed")
        .unwrap();
    assert_eq!(failed["detail"], "another helper failed to start");
    assert_eq!(
        serde_json::from_str::<Value>(&tool.call(json!({}), &ctx).await.unwrap()).unwrap(),
        json!({"completed":[],"remaining":0}),
    );
    ctx.sandbox.close().await.unwrap();
    run.model.finish().await;
}

#[tokio::test]
async fn a_retained_spawn_tool_returns_an_error_after_its_harness_exits() {
    let run = Run::new(Workflow::Prove, vec![]).await;
    let tool = Subagents {
        harness: Arc::downgrade(&run.h),
        children: Arc::new(tokio::sync::Mutex::new(Children {
            running: JoinSet::new(),
            stop: CancellationToken::new(),
        })),
        action: ChildAction::Spawn(MAX_CHILDREN),
    };
    run.model.finish().await;
    drop(run.h);
    let dir = tempfile::tempdir().unwrap();
    let ctx = crate::tool_fixture::context(dir.path()).await;
    let error = tool
        .call(
            json!({"tasks":[{"label":"helper","instructions":"inspect"}]}),
            &ctx,
        )
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "harness is gone");
    assert!(tool.children.lock().await.running.is_empty());
    ctx.sandbox.close().await.unwrap();
}

#[tokio::test]
async fn lead_receipt_keeps_the_model_error_when_cleanup_or_capture_also_fails() {
    for stage in ["child cleanup", "capture"] {
        let mut replies = Vec::new();
        if stage == "child cleanup" {
            replies.push(Reply::Items(vec![call(
                "spawn_subagents",
                "spawn",
                json!({"tasks":[{"label":"helper","instructions":"inspect the proof"}]}),
            )]));
        }
        replies.push(Reply::Http(
            "403 Forbidden",
            json!({"error":"fixture denied the lead's request"}),
        ));
        let run = Run::new(Workflow::Prove, replies).await;
        if stage == "child cleanup" {
            fs::create_dir(run.h.artifacts.join("attempt-000002")).unwrap();
        } else {
            run.flag("fail-capture");
        }
        let (winner, reports) = run.h.independent(1, "lead", None).await.unwrap();
        assert!(winner.is_none() && reports.is_empty());
        let record = run.saved("attempt-000001");
        assert_eq!(record["status"], "failed");
        assert_eq!(record["termination"], "error");
        let detail = record["detail"].as_str().unwrap();
        assert!(
            detail.contains("fixture denied the lead's request"),
            "{detail}"
        );
        assert!(detail.contains(&format!("{stage}:")), "{detail}");
        if stage == "child cleanup" {
            let candidate = Path::new(record["candidate"].as_str().unwrap());
            assert_eq!(
                fs::read_to_string(candidate.join("Main.lean")).unwrap(),
                MAIN
            );
        } else {
            assert!(record["candidate"].is_null());
            assert!(detail.contains("cannot collect Helper.lean"), "{detail}");
        }
        assert!(run.verifier.checked.lock().unwrap().is_empty());
        assert_eq!(
            run.model.finish().await.len(),
            if stage == "child cleanup" { 2 } else { 1 }
        );
    }
}

#[tokio::test]
async fn foreign_verified_work_cannot_stop_another_campaign() {
    let one = Run::new(Workflow::Prove, vec![Reply::Items(vec![submit()])]).await;
    let two = Run::new(Workflow::Prove, vec![]).await;
    let a = one.attempt("one", Role::Lead, None).await;
    let Verdict::Verified(v) = a.verdict else {
        panic!("expected verification")
    };
    assert!(two.h.publish(v).await.is_err());
    assert!(!two.h.stop.is_cancelled());
    assert!(two.h.task.winner().unwrap().is_none());
    one.model.finish().await;
    two.model.finish().await;
}

#[tokio::test]
async fn failed_pruning_still_emits_run_usage_and_preserves_the_attempt_receipt() {
    let run = Run::new(Workflow::Prove, vec![Reply::Items(vec![submit()])]).await;
    run.flag("fail-delete");
    let error = run.h.independent(1, "lead", None).await.unwrap_err();
    assert!(error.to_string().contains("pod remains in service"));
    let receipt = run.saved("attempt-000001");
    assert_eq!(receipt["status"], "verified");
    let winner = run.h.task.winner().unwrap().unwrap();
    assert_eq!(fs::read_to_string(winner.file()).unwrap(), MAIN);
    let events = run.events();
    assert!(
        events
            .iter()
            .any(|event| event["event"] == "pod_cleanup_deferred")
    );
    let endings: Vec<_> = events
        .iter()
        .filter(|event| event["event"] == "run_end")
        .collect();
    assert_eq!(endings.len(), 1);
    assert_eq!(endings[0]["usage"], receipt["usage"]);
    run.model.finish().await;
}

#[tokio::test]
async fn publication_error_stops_the_campaign_without_replacing_the_winner() {
    let run = Run::new(
        Workflow::Prove,
        vec![Reply::Items(vec![write("Main.lean", SHORT), submit()])],
    )
    .await;
    let original = run
        .h
        .task
        .attempt("original")
        .unwrap()
        .freeze()
        .unwrap()
        .verify()
        .unwrap();
    let winner = run.h.task.publish(original).unwrap();
    let root = winner.published().root();
    let lock = root.ancestors().nth(2).unwrap().join("lock");
    // Simulate an unusable result store while leaving its already published project readable.
    fs::remove_file(&lock).unwrap();
    fs::create_dir(&lock).unwrap();

    let error = run.h.independent(1, "lead", None).await.unwrap_err();
    assert!(matches!(error.downcast_ref::<Error>(), Some(Error::Io(_))));
    assert!(run.h.stop.is_cancelled());
    let receipt = run.saved("attempt-000001");
    assert_eq!(receipt["status"], "verified");
    assert_eq!(
        fs::read_to_string(Path::new(receipt["candidate"].as_str().unwrap()).join("Main.lean"))
            .unwrap(),
        SHORT
    );
    let published = run.h.task.winner().unwrap().unwrap();
    assert_eq!(published.agent().unwrap(), "original");
    assert_eq!(fs::read_to_string(published.file()).unwrap(), MAIN);
    run.model.finish().await;
}

#[tokio::test]
async fn a_visible_winner_with_uncertain_durability_is_returned_and_traced() {
    let run = Run::new(Workflow::Prove, vec![]).await;
    let verified = run
        .h
        .task
        .attempt("original")
        .unwrap()
        .freeze()
        .unwrap()
        .verify()
        .unwrap();
    let published = run.h.task.publish(verified).unwrap().published().clone();
    let winner = run
        .h
        .record_publication(Err(Error::CommitUncertain {
            published,
            source: std::io::Error::other("directory sync failed"),
        }))
        .unwrap();
    assert_eq!(run.h.task.winner().unwrap().unwrap().root(), winner.root());
    assert_eq!(fs::read_to_string(winner.file()).unwrap(), MAIN);
    assert!(run.h.stop.is_cancelled());
    let events = run.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["event"], "commit_uncertain");
    assert_eq!(events[0]["error"], "directory sync failed");
    run.model.finish().await;
}

#[tokio::test]
async fn a_failed_pending_receipt_stops_verification_and_preserves_candidate_bytes() {
    let run = Run::new(Workflow::Prove, vec![Reply::Items(vec![submit()])]).await;
    run.flag("fail-receipt");
    let error = run.h.independent(1, "lead", None).await.unwrap_err();
    let dir = run.h.artifacts.join("attempt-000001");
    assert!(
        error
            .to_string()
            .contains(&dir.join("result.json").display().to_string())
    );
    assert_eq!(
        fs::read_to_string(dir.join("result.tmp")).unwrap(),
        "existing receipt writer"
    );
    assert_eq!(
        fs::read_to_string(dir.join("candidate/Main.lean")).unwrap(),
        MAIN
    );
    assert!(dir.join("tapis/deleted").is_file());
    assert!(run.verifier.checked.lock().unwrap().is_empty());
    assert!(run.h.task.winner().unwrap().is_none());
    run.model.finish().await;
}

#[tokio::test]
async fn failed_terminal_receipt_does_not_replace_the_result_or_emit_a_second_end_event() {
    let run = Run::new(Workflow::Prove, vec![Reply::Items(vec![submit()])]).await;
    let result = run.attempt("lead", Role::Lead, None).await;
    let receipt = run.saved("lead");
    fs::write(
        result.artifacts.join("result.tmp"),
        "existing receipt writer",
    )
    .unwrap();
    let error = result.record_end(&run.h.trace).unwrap_err();
    assert!(error.to_string().contains("result.json"));
    assert_eq!(run.saved("lead"), receipt);
    run.model.finish().await;
}

#[tokio::test]
async fn controller_mount_failure_stops_the_pod_before_contacting_the_model() {
    let mut run = Run::new(Workflow::Prove, vec![]).await;
    let h = Arc::get_mut(&mut run.h).unwrap();
    h.sandbox.tools = Some(("fixture-tools".into(), "internal".into()));
    h.sandbox.packages = run.dir.path().join("missing-packages");
    h.extra_servers.push(ExtraServer {
        name: "search".into(),
        command: "extra-test-peer".into(),
        args: vec![],
    });
    let attempt = run.attempt("lead", Role::Lead, None).await;
    let receipt = run.saved(&attempt.id);
    assert_eq!(receipt["status"], "failed");
    assert_eq!(receipt["termination"], "startup_error");
    assert!(run.h.artifacts.join("lead/tapis/deleted").is_file());
    assert!(run.model.finish().await.is_empty());
}

#[tokio::test]
async fn duplicate_external_tool_names_fail_at_startup_before_any_model_request() {
    let mut run = Run::new(Workflow::Prove, vec![]).await;
    for _ in 0..2 {
        Arc::get_mut(&mut run.h)
            .unwrap()
            .extra_servers
            .push(ExtraServer {
                name: "same".into(),
                command: "extra-test-peer".into(),
                args: vec![],
            });
    }
    let a = run.attempt("lead", Role::Lead, None).await;
    let record = run.saved(&a.id);
    assert_eq!(record["status"], "failed");
    assert_eq!(record["termination"], "startup_error");
    assert!(
        record["detail"]
            .as_str()
            .unwrap()
            .contains("duplicate MCP tool mcp_same_inspect")
    );
    assert!(run.model.finish().await.is_empty());
}

fn docker_fixture() -> Option<PathBuf> {
    // Docker discovery uses PATH. Scope the stub to one subprocess, because Rust
    // runs the other tests concurrently and the parent may have a real Docker CLI.
    if let Some(state) = std::env::var_os("SEARCH_DOCKER_STATE") {
        Some(state.into())
    } else {
        let state = tempfile::tempdir().unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        std::os::unix::fs::symlink(
            fixtures.join("orchestration_docker.sh"),
            state.path().join("docker"),
        )
        .unwrap();
        let mut paths = vec![state.path().to_owned()];
        paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
        let test_name = std::thread::current().name().unwrap().to_owned();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &test_name, "--nocapture"])
            .env("PATH", std::env::join_paths(paths).unwrap())
            .env("SEARCH_DOCKER_STATE", state.path())
            .env("SEARCH_DOCKER_PEER", fixtures.join("orchestration_pod.py"))
            .status()
            .unwrap();
        assert!(status.success());
        None
    }
}

#[tokio::test]
async fn a_docker_writer_that_cannot_be_stopped_retains_its_worktree_and_records_spent_usage() {
    let Some(state) = docker_fixture() else {
        return;
    };
    let mut run = Run::new(Workflow::Prove, vec![Reply::Items(vec![submit()])]).await;
    Arc::get_mut(&mut run.h).unwrap().sandbox.tapis = None;
    let error = run.h.independent(1, "lead", None).await.unwrap_err();
    assert!(error.to_string().contains("cannot stop sandbox"));
    let r = run.saved("attempt-000001");
    assert_eq!(r["status"], "cleanup_failed");
    assert_eq!(r["submitted"], true);
    assert_eq!(r["turns"], 1);
    assert_eq!(r["usage"]["input_tokens"], 11);
    assert_eq!(run.h.usage.lock().unwrap().input_tokens, 11);
    assert!(r["candidate"].is_null());
    assert!(
        r["error"]
            .as_str()
            .unwrap()
            .contains("could not stop the writer")
    );
    let retained = Path::new(r["root"].as_str().unwrap());
    assert_eq!(
        fs::read_to_string(retained.join("Main.lean")).unwrap(),
        MAIN
    );
    assert!(run.verifier.checked.lock().unwrap().is_empty());
    assert!(state.join("pruned").is_file());
    assert_eq!(run.model.finish().await.len(), 1);
}

#[tokio::test]
async fn docker_startup_failure_preserves_its_cause_and_retains_an_unstopped_workspace() {
    let Some(state) = docker_fixture() else {
        return;
    };
    for (step, failure, operation) in [
        ("run", "fixture cannot start container", "docker run"),
        (
            "home",
            "fixture cannot create home",
            "prepare Docker sandbox home",
        ),
    ] {
        fs::write(state.join("startup-mode"), step).unwrap();
        for cleanup in ["immediate", "prune", "unavailable"] {
            fs::write(state.join("cleanup-mode"), cleanup).unwrap();
            fs::write(state.join("removals"), "").unwrap();
            fs::write(state.join("pruned"), "").unwrap();
            let mut run = Run::new(Workflow::Prove, vec![]).await;
            Arc::get_mut(&mut run.h).unwrap().sandbox.tapis = None;
            let result = run.h.independent(1, "lead", None).await;
            let receipt = run.saved("attempt-000001");
            assert_eq!(receipt["termination"], "startup_error");
            assert_eq!(receipt["turns"], 0);
            let detail = receipt["detail"].as_str().unwrap();
            assert!(
                detail.contains(operation) && detail.contains(failure),
                "{detail}"
            );
            let name = fs::read_to_string(state.join("name")).unwrap();
            let removals = fs::read_to_string(state.join("removals")).unwrap();
            let prune = fs::read_to_string(state.join("pruned")).unwrap();
            assert_eq!(prune, "ps -aq --filter label=harness.run=fixture\n");
            let container = state.join("container");
            assert_eq!(container.exists(), cleanup == "unavailable");
            if cleanup != "immediate" {
                let error = format!("{:#}", result.unwrap_err());
                assert!(
                    error.contains(failure) && error.contains("could not stop the writer"),
                    "{error}"
                );
                assert_eq!(receipt["status"], "cleanup_failed");
                assert!(detail.contains("could not stop the writer"), "{detail}");
                assert!(receipt["candidate"].is_null());
                let root = Path::new(receipt["root"].as_str().unwrap());
                assert_eq!(fs::read_to_string(root.join("Main.lean")).unwrap(), MAIN);
                assert_eq!(
                    removals,
                    format!("rm -f {}\nrm -f fixture-container\n", name.trim_end())
                );
                if cleanup == "unavailable" {
                    assert!(
                        error.contains("fixture final prune returned an error"),
                        "{error}"
                    );
                    fs::remove_file(container).unwrap();
                }
            } else {
                let (winner, reports) = result.unwrap();
                assert!(winner.is_none() && reports.is_empty());
                assert_eq!(receipt["status"], "failed");
                assert!(Path::new(receipt["candidate"].as_str().unwrap()).is_dir());
                assert_eq!(removals, format!("rm -f {name}"));
            }
            assert!(run.verifier.checked.lock().unwrap().is_empty());
            assert!(run.model.finish().await.is_empty());
        }
    }
}

#[tokio::test]
async fn docker_shell_watchdog_closes_the_writer_after_a_stalled_exec() {
    let Some(state) = docker_fixture() else {
        return;
    };
    fs::write(state.join("startup-mode"), "healthy").unwrap();
    fs::write(state.join("cleanup-mode"), "immediate").unwrap();
    fs::write(state.join("hang-shell"), "").unwrap();
    let run = Run::new(Workflow::Prove, vec![]).await;
    let mut spec = run.h.sandbox.clone();
    spec.tapis = None;
    let root = run.dir.path().join("workspace");
    fs::create_dir(&root).unwrap();
    let sandbox = Sandbox::create(&spec, "watchdog", &root).await.unwrap();
    assert_eq!(
        sandbox.name(),
        fs::read_to_string(state.join("name")).unwrap().trim_end()
    );
    let path = RelPath::new("Saved.lean").unwrap();
    sandbox
        .write_file(&root, &path, MAIN.as_bytes())
        .await
        .unwrap();
    assert_eq!(fs::read(root.join(path.as_str())).unwrap(), MAIN.as_bytes());
    assert_eq!(
        sandbox
            .read_file(&root, &path, MAIN.len() as u64)
            .await
            .unwrap(),
        MAIN.as_bytes()
    );

    let shell = sandbox.shell("printf ready", Duration::from_secs(1));
    tokio::pin!(shell);
    tokio::select! {
        biased;
        result = &mut shell => panic!("the fixture exec must stall: {result:?}"),
        () = tokio::task::yield_now() => {}
    }
    // Advance only the watchdog. The cleanup subprocess runs on the live clock.
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(12)).await;
    tokio::time::resume();
    let error = shell.await.unwrap_err();
    assert!(
        error
            .to_string()
            .contains("shell watchdog/transport failed"),
        "{error:#}"
    );
    assert!(!state.join("container").exists());
    sandbox.close().await.unwrap();
    assert_eq!(
        fs::read_to_string(state.join("removals")).unwrap(),
        format!("rm -f {}\n", sandbox.name())
    );
}
