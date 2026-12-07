use super::*;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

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
    let client = cli.model_client().unwrap();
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
    Pool::create(&template, &store, options, Arc::new(SourceVerifier))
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
async fn startup_errors_identify_the_input_that_needs_repair() {
    let root = tempfile::tempdir().unwrap();
    let mut cli = parse(&[]);
    cli.template = root.path().join("missing problem");
    cli.packages = root.path().join("missing packages");
    cli.store = root.path().join("unused store");
    let error = run(cli).await.unwrap_err();
    assert!(error.to_string().contains("open template"));
    assert!(error.to_string().contains("missing problem"));

    let mut cli = parse(&[]);
    cli.template = root.path().to_owned();
    cli.packages = root.path().join("missing packages");
    let error = run(cli).await.unwrap_err();
    assert!(error.to_string().contains("open prepared packages"));
    assert!(error.to_string().contains("missing packages"));
    assert_eq!(root.path().read_dir().unwrap().count(), 0);
}

#[tokio::test]
async fn unfinished_seed_can_be_reverified_with_no_provider_or_pod() {
    use std::fs;
    use std::os::unix::fs::symlink;

    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    // Elan and systemd are resolved through PATH. Replace them only in this child process.
    if std::env::var_os("EUREKA_CLI_TEST_BIN").is_none() {
        let bin = tempfile::tempdir().unwrap();
        for tool in ["elan", "lean"] {
            symlink(fixtures.join("verifier_tools.sh"), bin.path().join(tool)).unwrap();
        }
        symlink(
            fixtures.join("verifier_process.py"),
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
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--nocapture"])
            .env("EUREKA_CLI_TEST_BIN", bin.path())
            .env("PATH", std::env::join_paths(paths).unwrap())
            .env_remove("DEEPSEEK_API_KEY")
            .env_remove("OPENAI_API_KEY")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .any(|line| line.starts_with("VERIFIED "))
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let template = root.join("template");
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/core");
    worktrees::copy_template(&example, &template, &Options::default()).unwrap();
    let original = fs::read_to_string(template.join("Proofs/Solution.lean")).unwrap();
    let seed = root.join("seed.lean");
    fs::write(&seed, "the seeded source\n").unwrap();
    fs::write(root.join("SKILL.md"), "CLI test guide").unwrap();
    let extra = root.join("peer.json");
    fs::write(
        &extra,
        r#"{"name":"details","command":"extra-test-peer","args":[]}"#,
    )
    .unwrap();
    let packages = root.join("packages");
    fs::create_dir(&packages).unwrap();

    let configured = |store: &str| {
        let mut cli = parse(&[]);
        cli.template = template.clone();
        cli.packages = packages.clone();
        cli.store = root.join(store);
        fs::create_dir(&cli.store).unwrap();
        cli.beam_skill = root.to_owned();
        cli.trace = cli.store.join("events.jsonl");
        cli
    };
    let mut disprove = configured("ambiguous");
    disprove.workflow = Workflow::Disprove;
    let error = run(disprove).await.unwrap_err();
    assert!(error.to_string().contains("--refute THEOREM"));
    let missing_key = configured("no-key");
    let error = run(missing_key).await.unwrap_err();
    assert!(
        error
            .to_string()
            .contains("set DEEPSEEK_API_KEY or OPENAI_API_KEY")
    );
    assert!(!root.join("no-key/events.jsonl").exists());

    let mut attempt = configured("first");
    attempt.tapis_backend = Some(fixtures.join("orchestration_pod.py"));
    attempt.base_url = Some("http://127.0.0.1:1".into());
    attempt.no_bearer_auth = true;
    attempt.max_turns = 0;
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

    let mut verify = configured("recheck");
    verify.verify_only = Some(candidate);
    verify.tapis_backend = Some(root.join("unused-pod"));
    verify.beam_skill = root.join("unused-guide");
    assert_eq!(run(verify).await.unwrap(), ExitCode::SUCCESS);
    let pool = root
        .join("recheck")
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let result = receipt(&pool.join("attempts"));
    assert_eq!(result["status"], "verified");
    assert_eq!(
        fs::read(result["candidate"].as_str().unwrap()).unwrap(),
        fs::read(seed).unwrap()
    );
    assert_eq!(
        fs::read_to_string(template.join("Proofs/Solution.lean")).unwrap(),
        original
    );
}
