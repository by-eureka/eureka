use super::*;
use harness::responses;
use serde_json::json;
use std::fs;
use std::os::unix::fs::symlink;
use std::process::{Command, Output};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

// Share the provider fixture with the library's model tests.
#[allow(dead_code)]
#[path = "model_fixture.rs"]
mod model_fixture;
use model_fixture::{Model, Reply, call};

#[test]
fn custom_headers_require_an_explicit_destination() {
    let parsed = Cli::try_parse_from([
        "harness",
        "--template",
        ".",
        "--packages",
        ".",
        "--store",
        ".",
        "--header-env",
        "X-Tapis-Token=TAPIS_TOKEN",
    ]);
    assert_eq!(
        parsed.unwrap_err().kind(),
        clap::error::ErrorKind::MissingRequiredArgument
    );
}

#[tokio::test]
async fn cli_provider_headers_reach_http_without_bearer_auth() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    // Use an existing variable so this test never mutates process-wide environment.
    let expected = std::env::var("PATH").unwrap();
    let cli = Cli::parse_from([
        "harness",
        "--template",
        ".",
        "--store",
        ".",
        "--packages",
        ".",
        "--base-url",
        &format!("http://{address}/v1"),
        "--no-bearer-auth",
        "--header-env",
        "X-Tapis-Token=PATH",
        "--header-env",
        "X-Tapis-Tenant=PATH",
        "--logprobs=false",
    ]);
    let client = cli.runtime.model_client().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        while !bytes.ends_with(b"\r\n\r\n") {
            bytes.push(socket.read_u8().await.unwrap());
        }
        let headers = String::from_utf8(bytes).unwrap();
        assert!(!headers.to_ascii_lowercase().contains("\r\nauthorization:"));
        assert!(headers.contains(&format!("x-tapis-token: {expected}\r\n")));
        assert!(headers.contains(&format!("x-tapis-tenant: {expected}\r\n")));
        let mut body = [0; 2];
        socket.read_exact(&mut body).await.unwrap();
        assert_eq!(&body, b"{}");
        let response = "data: {\"type\":\"response.completed\",\"response\":{}}\n\n";
        socket.write_all(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
            response.len()
        ).as_bytes()).await.unwrap();
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trace.jsonl");
    let trace = trace::Trace::open(&path).unwrap();
    tokio::time::timeout(
        Duration::from_secs(5),
        client.complete(&json!({}), &trace, "headers", Some(&trace)),
    )
    .await
    .unwrap()
    .unwrap();
    server.await.unwrap();
    let capture = std::fs::read_to_string(&path).unwrap();
    assert!(!capture.contains(&std::env::var("PATH").unwrap()));
}

fn parse(extra: &[&str]) -> Cli {
    Cli::try_parse_from(
        [
            "harness",
            "--template",
            ".",
            "--packages",
            ".",
            "--store",
            ".",
        ]
        .into_iter()
        .chain(extra.iter().copied()),
    )
    .unwrap()
}

#[test]
fn bedrock_configuration_is_explicit_and_logprobs_are_checked_before_dispatch() -> Result<()> {
    let base = "https://bedrock-runtime.us-west-2.amazonaws.com";
    let args = |extra: &[&str]| {
        Cli::try_parse_from(
            [
                "harness",
                "--template",
                ".",
                "--packages",
                ".",
                "--store",
                ".",
                "--wire-api",
                "converse",
                "--api-key-file",
                "private/key",
            ]
            .into_iter()
            .chain(extra.iter().copied()),
        )
    };
    assert_eq!(
        args(&[]).unwrap_err().kind(),
        clap::error::ErrorKind::MissingRequiredArgument
    );
    assert_eq!(
        args(&["--base-url", base, "--no-bearer-auth"])
            .unwrap_err()
            .kind(),
        clap::error::ErrorKind::ArgumentConflict
    );
    let runtime = args(&["--base-url", base])?.runtime;
    let error = runtime
        .model_client()
        .err()
        .expect("Converse cannot return logprobs");
    assert!(error.to_string().contains("--logprobs=false"));
    let client = args(&["--base-url", base, "--logprobs=false"])?
        .runtime
        .model_client()?;
    assert_eq!(client.config.wire, Wire::Converse);
    assert!(matches!(client.config.auth,Auth::KeyFile(path) if path == Path::new("private/key")));
    assert_eq!(parse(&[]).runtime.wire_api, Wire::Responses);
    Ok(())
}

#[test]
fn workflow_options_require_the_matching_workflow() {
    for (flag, expected) in [
        (
            &["--refute", "claim"][..],
            "--refute requires --workflow disprove",
        ),
        (
            &["--verify-shorter-at-limit"][..],
            "--verify-shorter-at-limit requires --workflow golf",
        ),
    ] {
        assert_eq!(parse(flag).validate().unwrap_err().to_string(), expected);
    }
    parse(&["--workflow", "disprove", "--refute", "claim"])
        .validate()
        .unwrap();
    parse(&["--workflow", "golf", "--verify-shorter-at-limit"])
        .validate()
        .unwrap();
}

#[test]
fn agent_options_are_validated_only_for_agent_runs() {
    assert_eq!(
        parse(&["--agents", "0"])
            .validate()
            .unwrap_err()
            .to_string(),
        "--agents must be positive"
    );
    let remote = ["--tapis-backend", "backend.py", "--network", "private"];
    assert!(
        parse(&remote)
            .validate()
            .unwrap_err()
            .to_string()
            .contains("Docker networks")
    );
    parse(&["--network", "private"]).validate().unwrap();
    parse(&["--tapis-backend", "backend.py"])
        .validate()
        .unwrap();
    parse(
        &[
            remote.as_slice(),
            &["--verify-only", "saved", "--agents", "0"],
        ]
        .concat(),
    )
    .validate()
    .unwrap();
}

struct SourceVerifier;

impl worktrees::Verifier for SourceVerifier {
    fn policy_id(&self) -> &str {
        "cli-test"
    }
    fn verify(
        &self,
        input: &worktrees::Verification<'_>,
    ) -> Result<String, worktrees::VerifyError> {
        let primary = std::fs::read_to_string(input.root().join(input.target().as_str()))?;
        if input.is_multi_file() {
            assert_eq!(
                std::fs::read_to_string(input.root().join("Lib/Helper.lean"))?,
                "saved helper"
            );
        }
        match primary.as_str() {
            "rejected proof" => Err(worktrees::VerifyError::Rejected("claim failed".into())),
            "broken verifier" => Err(std::io::Error::other("checker unavailable").into()),
            _ => Ok(format!("checked {primary}")),
        }
    }
}

fn saved_candidate_task(root: &Path, multi: bool) -> Task {
    saved_candidate_task_with_verifier(root, multi, Arc::new(SourceVerifier))
}

fn saved_candidate_task_with_verifier(
    root: &Path,
    multi: bool,
    verifier: Arc<dyn worktrees::Verifier>,
) -> Task {
    let template = root.join("template");
    let store = root.join("store");
    std::fs::create_dir_all(template.join("Lib")).unwrap();
    std::fs::create_dir(&store).unwrap();
    std::fs::write(template.join("Main.lean"), "original").unwrap();
    let mut options = Options::default();
    if multi {
        std::fs::write(template.join("Lib/Helper.lean"), "original helper").unwrap();
        options
            .additional_targets
            .insert(worktrees::RelPath::new("Lib/Helper.lean").unwrap());
    }
    Pool::create(&template, &store, options, verifier)
        .unwrap()
        .task(worktrees::RelPath::new("Main.lean").unwrap())
        .unwrap()
}

fn receipt(dir: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(dir.join("reverification/result.json")).unwrap()).unwrap()
}

#[tokio::test]
async fn reverification_keeps_each_submission_and_returns_the_first_winner() {
    let root = tempfile::tempdir().unwrap();
    let task = saved_candidate_task(root.path(), false);
    let candidate = root.path().join("submitted.lean");
    for source in ["first proof", "second proof"] {
        std::fs::write(&candidate, source).unwrap();
        let dir = tempfile::tempdir_in(root.path()).unwrap();
        let winner = reverify(&task, &candidate, dir.path()).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(published_path(&winner, false)).unwrap(),
            "first proof"
        );
        assert_eq!(winner.report().unwrap(), "checked first proof");
        let record = receipt(dir.path());
        assert_eq!(record["status"], "verified");
        assert!(record["detail"].is_null());
        assert_eq!(
            std::fs::read_to_string(record["candidate"].as_str().unwrap()).unwrap(),
            source
        );
        assert!(reverify(&task, &candidate, dir.path()).await.is_err());
        assert_eq!(receipt(dir.path()), record);
    }
}

#[tokio::test]
async fn reverification_reconstructs_the_declared_multi_file_project() {
    let root = tempfile::tempdir().unwrap();
    let task = saved_candidate_task(root.path(), true);
    let candidate = root.path().join("submission");
    std::fs::create_dir_all(candidate.join("Lib")).unwrap();
    for (name, contents) in [
        ("Main.lean", "saved main"),
        ("Lib/Helper.lean", "saved helper"),
    ] {
        std::fs::write(candidate.join(name), contents).unwrap();
    }
    let winner = reverify(&task, &candidate, root.path()).await.unwrap();
    let record = receipt(root.path());
    assert_eq!(record["status"], "verified");
    for dir in [
        published_path(&winner, true),
        PathBuf::from(record["candidate"].as_str().unwrap()),
    ] {
        assert_eq!(
            std::fs::read_to_string(dir.join("Main.lean")).unwrap(),
            "saved main"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("Lib/Helper.lean")).unwrap(),
            "saved helper"
        );
    }
}

#[tokio::test]
async fn failed_reverification_preserves_the_proof_and_records_each_checker_round() {
    let root = tempfile::tempdir().unwrap();
    let task = saved_candidate_task(root.path(), false);
    let candidate = root.path().join("submitted.lean");
    assert!(reverify(&task, &candidate, root.path()).await.is_err());
    assert!(!root.path().join("reverification").exists());
    for (source, status, detail, rounds) in [
        ("rejected proof", "rejected", "claim failed", 1),
        ("broken verifier", "failed", "checker unavailable", 2),
    ] {
        std::fs::write(&candidate, source).unwrap();
        let dir = tempfile::tempdir_in(root.path()).unwrap();
        assert!(reverify(&task, &candidate, dir.path()).await.is_err());
        let record = receipt(dir.path());
        assert_eq!(record["status"], status);
        assert!(record["detail"].as_str().unwrap().contains(detail));
        assert_eq!(
            std::fs::read_to_string(record["candidate"].as_str().unwrap()).unwrap(),
            source
        );
        let log =
            std::fs::read_to_string(dir.path().join("reverification/verification.txt")).unwrap();
        assert_eq!(log.matches(detail).count(), rounds);
    }
}

#[tokio::test]
async fn a_failed_reverification_receipt_reports_the_verdict_and_keeps_the_candidate() {
    struct BlockReceipt(PathBuf);

    impl worktrees::Verifier for BlockReceipt {
        fn policy_id(&self) -> &str {
            "block-reverification-receipt"
        }

        fn verify(
            &self,
            input: &worktrees::Verification<'_>,
        ) -> Result<String, worktrees::VerifyError> {
            fs::write(&self.0, "existing receipt writer")?;
            SourceVerifier.verify(input)
        }
    }

    for (source, verdict, logged, rounds) in [
        (
            "saved proof",
            "successful verification",
            "checked saved proof",
            1,
        ),
        (
            "rejected proof",
            "verification rejected: claim failed",
            "claim failed",
            1,
        ),
        (
            "broken verifier",
            "checker unavailable",
            "checker unavailable",
            2,
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        let result_dir = root.path().join("reverification");
        let temporary = result_dir.join("result.tmp");
        let task = saved_candidate_task_with_verifier(
            root.path(),
            false,
            Arc::new(BlockReceipt(temporary.clone())),
        );
        let candidate = root.path().join("submitted.lean");
        fs::write(&candidate, source).unwrap();

        let error = reverify(&task, &candidate, root.path()).await.unwrap_err();
        let detail = format!("{error:#}");
        assert!(detail.contains(verdict), "{detail}");
        assert!(
            detail.contains(result_dir.join("result.json").to_str().unwrap()),
            "{detail}"
        );
        let io = error.downcast_ref::<std::io::Error>().unwrap();
        assert_eq!(io.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(
            fs::read_to_string(temporary).unwrap(),
            "existing receipt writer"
        );
        assert_eq!(
            fs::read_to_string(result_dir.join("candidate.lean")).unwrap(),
            source
        );
        let log = fs::read_to_string(result_dir.join("verification.txt")).unwrap();
        assert_eq!(log.matches(logged).count(), rounds);
        assert!(!result_dir.join("result.json").exists());
        assert!(task.winner().unwrap().is_none());
    }
}

#[tokio::test]
async fn startup_errors_identify_the_input_that_needs_repair() {
    let root = tempfile::tempdir().unwrap();
    let args = command().try_get_matches_from([
        "harness",
        "--template",
        root.path().join("missing problem").to_str().unwrap(),
        "--packages",
        root.path().join("missing packages").to_str().unwrap(),
        "--store",
        root.path().join("unused store").to_str().unwrap(),
    ]);
    let error = dispatch(args).await.unwrap_err();
    assert!(error.to_string().contains("open template"));
    assert!(error.to_string().contains("missing problem"));

    let mut cli = parse(&[]);
    cli.template = root.path().to_owned();
    cli.runtime.packages = root.path().join("missing packages");
    let error = run(cli).await.unwrap_err();
    assert!(error.to_string().contains("open prepared packages"));
    assert!(error.to_string().contains("missing packages"));
    assert_eq!(root.path().read_dir().unwrap().count(), 0);
}

fn with_tool_fixtures() -> Option<Output> {
    // Elan and systemd are resolved through PATH. Replace them only in this child process.
    if std::env::var_os("EUREKA_CLI_TEST_BIN").is_some() {
        return None;
    }
    let bin = tempfile::tempdir().unwrap();
    for tool in ["elan", "lean"] {
        symlink(fixtures().join("verifier_tools.sh"), bin.path().join(tool)).unwrap();
    }
    symlink(
        fixtures().join("verifier_process.py"),
        bin.path().join("systemd-run"),
    )
    .unwrap();
    for tool in ["lake", "leanexport", "leanchecker"] {
        fs::write(bin.path().join(tool), "").unwrap();
    }
    fs::write(bin.path().join("version"), "Lean (version 4.35.0, fixture)").unwrap();
    fs::write(bin.path().join("mode"), "accept").unwrap();
    let mut paths = vec![bin.path().to_owned()];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
    let name = std::thread::current().name().unwrap().to_owned();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &name, "--nocapture"])
        .env("EUREKA_CLI_TEST_BIN", bin.path())
        .env("PATH", std::env::join_paths(paths).unwrap())
        .env_remove("DEEPSEEK_API_KEY")
        .env_remove("OPENAI_API_KEY")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Some(output)
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

struct Project {
    dir: tempfile::TempDir,
    template: PathBuf,
    packages: PathBuf,
}

impl Project {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let template = dir.path().join("template");
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/core");
        worktrees::copy_template(&example, &template, &Options::default()).unwrap();
        let packages = dir.path().join("packages");
        fs::create_dir(&packages).unwrap();
        fs::write(dir.path().join("SKILL.md"), "CLI test guide").unwrap();
        Self {
            dir,
            template,
            packages,
        }
    }

    fn cli(&self, name: &str) -> Cli {
        let mut cli = parse(&[]);
        cli.template = self.template.clone();
        cli.runtime.packages = self.packages.clone();
        cli.store = self.dir.path().join(name);
        fs::create_dir(&cli.store).unwrap();
        cli.runtime.beam_skill = self.dir.path().to_owned();
        cli.trace = cli.store.join("events.jsonl");
        cli
    }

    fn tapis_cli(&self, name: &str) -> Cli {
        let mut cli = self.cli(name);
        cli.tapis_backend = Some(fixtures().join("orchestration_pod.py"));
        cli.runtime.no_bearer_auth = true;
        cli.runtime.logprobs = false;
        cli
    }
}

fn pool_path(store: &Path) -> PathBuf {
    let pools: Vec<_> = store
        .read_dir()
        .unwrap()
        .map(|item| item.unwrap())
        .filter(|item| item.file_name().to_string_lossy().starts_with("pool-"))
        .map(|item| item.path())
        .collect();
    assert_eq!(pools.len(), 1, "{pools:?}");
    pools.into_iter().next().unwrap()
}

#[tokio::test]
async fn unfinished_seed_can_be_reverified_with_no_provider_or_pod() {
    if let Some(output) = with_tool_fixtures() {
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .any(|line| line.starts_with("VERIFIED "))
        );
        return;
    }

    let project = Project::new();
    let root = project.dir.path();
    let original = fs::read_to_string(project.template.join("Proofs/Solution.lean")).unwrap();
    let seed = root.join("seed.lean");
    fs::write(&seed, "the seeded source\n").unwrap();
    let extra = root.join("peer.json");
    fs::write(
        &extra,
        r#"{"name":"details","command":"extra-test-peer","args":[]}"#,
    )
    .unwrap();
    let mut disprove = project.cli("ambiguous");
    disprove.workflow = Workflow::Disprove;
    let error = run(disprove).await.unwrap_err();
    assert!(error.to_string().contains("--refute THEOREM"));
    let missing_key = project.cli("no-key");
    let error = run(missing_key).await.unwrap_err();
    assert!(
        error
            .to_string()
            .contains("set DEEPSEEK_API_KEY or OPENAI_API_KEY")
    );
    assert!(!root.join("no-key/events.jsonl").exists());

    let mut attempt = project.tapis_cli("first");
    attempt.runtime.base_url = Some("http://127.0.0.1:1".into());
    attempt.runtime.max_turns = 0;
    attempt.seed = Some(seed.clone());
    attempt.dont_give_up = true;
    attempt.mcp.push(extra);
    assert_eq!(run(attempt).await.unwrap(), ExitCode::from(2));
    let events = fs::read_to_string(root.join("first/events.jsonl")).unwrap();
    let end = events
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .find(|event| event["event"] == "attempt_end")
        .unwrap();
    assert_eq!(end["termination"], "turn_limit");
    let candidate = PathBuf::from(end["candidate"].as_str().unwrap());
    assert_eq!(fs::read(&candidate).unwrap(), fs::read(&seed).unwrap());
    let pool = candidate
        .ancestors()
        .find(|p| p.join("workflow.json").is_file())
        .unwrap();
    let workflow: serde_json::Value =
        serde_json::from_slice(&fs::read(pool.join("workflow.json")).unwrap()).unwrap();
    assert_eq!(workflow["workflow"], "autoprove");
    assert_eq!(workflow["target"], "Proofs/Solution.lean");
    assert!(
        workflow["task"]
            .as_str()
            .unwrap()
            .contains("Proofs/Solution.lean")
    );

    let mut verify = project.cli("recheck");
    verify.verify_only = Some(candidate);
    verify.tapis_backend = Some(root.join("unused-pod"));
    verify.runtime.beam_skill = root.join("unused-guide");
    assert_eq!(run(verify).await.unwrap(), ExitCode::SUCCESS);
    let pool = pool_path(&root.join("recheck"));
    let result = receipt(&pool.join("attempts"));
    assert_eq!(result["status"], "verified");
    assert_eq!(
        fs::read(result["candidate"].as_str().unwrap()).unwrap(),
        fs::read(seed).unwrap()
    );
    assert_eq!(
        fs::read_to_string(project.template.join("Proofs/Solution.lean")).unwrap(),
        original
    );
}

#[tokio::test]
async fn startup_errors_name_the_selected_runtime_files() {
    if with_tool_fixtures().is_some() {
        return;
    }
    let project = Project::new();
    let non_file = project.dir.path().join("missing input.json");

    for (input, diagnostic) in [
        ("docker", "validate Docker image"),
        ("tapis", "open Tapis backend"),
        ("seed", "load seed"),
        ("guide", "load Beam skill"),
        ("mcp", "load MCP server"),
    ] {
        let mut cli = project.tapis_cli(input);
        cli.workflow = Workflow::Review;
        let log = cli.trace.clone();
        match input {
            "docker" => {
                cli.tapis_backend = None;
                cli.runtime.image = " ".into();
            }
            "tapis" => cli.tapis_backend = Some(non_file.clone()),
            "seed" => cli.seed = Some(non_file.clone()),
            "guide" => cli.runtime.beam_skill = non_file.clone(),
            "mcp" => cli.mcp.push(non_file.clone()),
            _ => unreachable!(),
        }
        let err = run(cli).await.unwrap_err();
        assert!(err.to_string().starts_with(diagnostic), "{err:#}");
        if input == "docker" {
            assert!(format!("{err:#}").contains("missing runtime image name"));
        } else {
            assert!(
                err.to_string().contains(non_file.to_str().unwrap()),
                "{err:#}"
            );
        }
        if log.exists() {
            assert_eq!(fs::metadata(log).unwrap().len(), 0, "no attempt may start");
        }
    }
}

#[tokio::test]
async fn workflow_completion_distinguishes_published_proofs_and_reports() {
    if let Some(output) = with_tool_fixtures() {
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(
            stdout.lines().any(
                |line| line.starts_with("VERIFIED ") && line.ends_with("/Proofs/Solution.lean")
            ),
            "{stdout}"
        );
        assert!(
            stdout.lines().any(|line| line == "Your solution is okay!"),
            "{stdout}"
        );
        assert!(
            stdout
                .lines()
                .any(|line| line.starts_with("REPORT ") && line.ends_with("/result.json")),
            "{stdout}"
        );
        return;
    }
    let project = Project::new();
    let source = project.template.join("Proofs/Solution.lean");
    let original = fs::read(&source).unwrap();
    let proof = "theorem goal : True := trivial\n";
    let prompt = "Inspect the proof obligations for the editor.";
    let note = "Two obligations still require proofs.";
    for (workflow, calls, expected_status) in [
        (
            Workflow::Autoprove,
            vec![
                call(
                    "write_file",
                    "write",
                    json!({"path":"Proofs/Solution.lean","content":proof}),
                ),
                call("submit", "done", json!({})),
            ],
            "verified",
        ),
        (
            Workflow::Review,
            vec![call("finish_report", "done", json!({"note":note}))],
            "reported",
        ),
    ] {
        let model = Model::new(vec![Reply::Items(calls)], false).await;
        let mut cli = project.tapis_cli(&workflow.name());
        cli.workflow = workflow;
        cli.runtime.base_url = Some(model.client.config.base_url.clone());
        cli.prompt = Some(prompt.to_owned());
        cli.runtime.max_turns = 1;
        let store = cli.store.clone();
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(15), run(cli))
                .await
                .unwrap()
                .unwrap(),
            ExitCode::SUCCESS
        );
        let calls = model.finish().await;
        assert_eq!(calls.len(), 1);
        assert!(calls[0]["input"].to_string().contains(prompt));
        let pool = pool_path(&store);
        let workflow_record: serde_json::Value =
            serde_json::from_slice(&fs::read(pool.join("workflow.json")).unwrap()).unwrap();
        assert_eq!(
            workflow_record,
            json!({"workflow":workflow.name(), "task":prompt, "target":"Proofs/Solution.lean"})
        );
        let result: serde_json::Value = serde_json::from_slice(
            &fs::read(pool.join("attempts/attempt-000001/result.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(result["status"], expected_status);
        if workflow == Workflow::Autoprove {
            assert_eq!(
                fs::read_to_string(result["candidate"].as_str().unwrap()).unwrap(),
                proof
            );
        } else {
            assert_eq!(result["note"], note);
        }
        assert_eq!(fs::read(&source).unwrap(), original);
    }
}

#[tokio::test]
async fn swarm_helper_override_keeps_the_lead_model_and_records_both_routes() {
    use harness::coordination::{Board, Peer};
    if with_tool_fixtures().is_some() {
        return;
    }
    let project = Project::new();
    let model = Model::new(
        vec![
            Reply::Items(vec![
                call(
                    "spawn_subagents",
                    "start",
                    json!({"tasks":[{"label":"lemma","instructions":"inspect the lemma"}]}),
                ),
                call("wait_subagents", "wait", json!({})),
            ]),
            Reply::Items(vec![call(
                "finish",
                "done",
                json!({"note":"checked the lemma"}),
            )]),
            Reply::Items(vec![call(
                "finish_report",
                "report",
                json!({"note":"review complete"}),
            )]),
        ],
        false,
    )
    .await;
    let mut cli = project.tapis_cli("delegation");
    cli.workflow = Workflow::Review;
    cli.runtime.base_url = Some(model.client.config.base_url.clone());
    cli.runtime.model = "lead-model".into();
    cli.runtime.max_turns = 2;
    let store = cli.store.clone();
    let peer = Peer {
        id: "review".into(),
        capability: "review",
        assignment: "review the claim".into(),
        targets: vec![],
    };
    let board = Board::open(project.dir.path(), "review", std::iter::once(peer)).unwrap();
    let swarm = SwarmTask {
        agent: board.activate("review", "first", &[]).unwrap(),
        library: None,
        helper_model: Some("helper-model".into()),
        helper_budget: 1.into(),
        tools: vec![],
    };
    let result = run_worker(cli, Some(swarm), CancellationToken::new())
        .await
        .unwrap();
    assert!(matches!(result, Completion::Reported(_)));
    let requests = model.finish().await;
    assert_eq!(requests[0]["model"], "lead-model");
    assert_eq!(requests[1]["model"], "helper-model");
    assert_eq!(requests[2]["model"], "lead-model");
    assert!(
        requests
            .iter()
            .all(|request| request["tools"]
                .as_array()
                .unwrap()
                .iter()
                .all(|tool| !matches!(
                    tool["name"].as_str(),
                    Some("coordinate" | "list_peers" | "send_message" | "read_messages")
                )))
    );
    assert!(
        requests[2]["input"]
            .to_string()
            .contains("checked the lemma")
    );
    let attempts = pool_path(&store).join("attempts");
    for (id, role, name) in [
        ("attempt-000001", "Lead", "lead-model"),
        ("attempt-000002", "Subagent", "helper-model"),
    ] {
        let bytes = fs::read(attempts.join(id).join("routing.json")).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
            json!({"role": role, "model": name})
        );
    }
}

#[tokio::test]
async fn termination_cancels_the_model_request_and_saves_the_tapis_attempt() {
    if let Some(output) = with_tool_fixtures() {
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.contains("stopping agents; saving candidates and joining children"),
            "{stderr}"
        );
        return;
    }
    let project = Project::new();
    let mut cli = project.tapis_cli("interrupted");
    let source = "theorem interrupted : True := trivial\n";
    let seed = project.dir.path().join("seed.lean");
    fs::write(&seed, source).unwrap();
    cli.seed = Some(seed);
    let store = cli.store.clone();
    let (request_started, wait_for_request) = tokio::sync::oneshot::channel();
    let model = Model::new(vec![Reply::Wait(request_started)], false).await;
    cli.runtime.base_url = Some(model.client.config.base_url.clone());
    let send_signal = async {
        wait_for_request.await.unwrap();
        // This test runs in its own process. The provider request can only
        // start once the CLI has installed its termination handler.
        let status = Command::new("/bin/sh")
            .args([
                "-c",
                "kill -TERM \"$1\"",
                "kill",
                &std::process::id().to_string(),
            ])
            .status()
            .unwrap();
        assert!(status.success());
    };
    let (status, ()) = tokio::time::timeout(Duration::from_secs(15), async {
        tokio::join!(run(cli), send_signal)
    })
    .await
    .unwrap();
    assert_eq!(status.unwrap(), ExitCode::from(2));
    assert_eq!(model.finish().await.len(), 1);
    let attempt = pool_path(&store).join("attempts/attempt-000001");
    let result: serde_json::Value =
        serde_json::from_slice(&fs::read(attempt.join("result.json")).unwrap()).unwrap();
    assert_eq!(result["termination"], "cancelled");
    assert_eq!(
        fs::read_to_string(result["candidate"].as_str().unwrap()).unwrap(),
        source
    );
    assert!(attempt.join("tapis/deleted").is_file());
}

#[tokio::test]
async fn informational_arguments_and_usage_errors_have_distinct_exit_codes() {
    if let Some(output) = with_tool_fixtures() {
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(stdout.contains("Usage:"));
        assert!(stdout.contains(env!("CARGO_PKG_VERSION")));
        assert!(!stdout.contains("unexpected argument"));
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains("unexpected argument '--bogus'"));
        return;
    }
    for (argument, expected) in [
        ("--help", ExitCode::SUCCESS),
        ("--version", ExitCode::SUCCESS),
        ("--bogus", ExitCode::FAILURE),
    ] {
        assert_eq!(
            dispatch(command().try_get_matches_from(["harness", argument]))
                .await
                .unwrap(),
            expected
        );
    }
}

#[test]
fn controller_tools_require_a_pod_backend_server_image_and_network() {
    let flags = [
        ["--tapis-backend", "backend.py"],
        ["--mcp", "retrieval.json"],
        ["--tools-image", "client"],
        ["--tools-network", "agents"],
    ];
    let full = parse(&flags.concat());
    full.validate().unwrap();
    assert_eq!(full.network, "none");
    assert_eq!(full.tools_image.as_deref(), Some("client"));
    assert_eq!(full.tools_network.as_deref(), Some("agents"));
    for missing in 0..flags.len() {
        let mut argv = vec![
            "harness",
            "--template",
            ".",
            "--packages",
            ".",
            "--store",
            ".",
        ];
        for (i, pair) in flags.iter().enumerate() {
            if i != missing {
                argv.extend(pair);
            }
        }
        assert_eq!(
            Cli::try_parse_from(argv).unwrap_err().kind(),
            clap::error::ErrorKind::MissingRequiredArgument
        );
    }
}
