use super::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use tempfile::{TempDir, tempdir};

struct Backend {
    temp: TempDir,
    spec: TapisSpec,
}

impl Backend {
    fn new() -> Self {
        let temp = tempdir().unwrap();
        let spec = TapisSpec {
            backend: temp.path().join("pod backend"),
            artifacts: temp.path().join("run artifacts"),
        };
        fs::create_dir(&spec.artifacts).unwrap();
        fs::write(
            &spec.backend,
            r#"#!/bin/sh
set -eu
op=$1
state=$2
shift 2
case "$op" in
create)
    mkdir -p "$state"
    printf '%s\n' "$@" > "$state/create-args"
    test -d "$1" || { echo 'project missing' >&2; exit 1; }
    touch "$state/pod.json"
    cat "$1/startup-reply"
    ;;
exec) printf '%s\n' "$@"; cat ;;
write) cat > "$state/$1" ;;
read)
    if test "$1" = failed-transfer; then exec cat "$state/$1" >&2; fi
    exec cat "$state/$1"
    ;;
delete)
    echo delete >> "$state/delete-calls"
    if test -e "$state/busy"; then echo 'still running' >&2; exit 1; fi
    test ! -e "$state/deleted"
    touch "$state/deleted"
    ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(&spec.backend, fs::Permissions::from_mode(0o700)).unwrap();
        Self { temp, spec }
    }

    async fn start(&self, reply: &[u8]) -> Result<(String, TapisPod)> {
        fs::write(self.temp.path().join("startup-reply"), reply).unwrap();
        self.spec
            .create("lead", self.temp.path(), "fixture-image", 512, 1.375)
            .await
    }

    fn state(&self, attempt: &str) -> PathBuf {
        self.spec.artifacts.join(attempt).join("tapis")
    }
}

#[tokio::test]
async fn create_exec_and_transfer_use_the_backend_protocol() {
    let backend = Backend::new();
    let (id, pod) = backend.start(b"pod-one\n").await.unwrap();
    assert_eq!(id, "pod-one");
    let args = fs::read_to_string(backend.state("lead").join("create-args")).unwrap();
    assert_eq!(
        args.lines().collect::<Vec<_>>(),
        [
            backend.temp.path().to_str().unwrap(),
            "fixture-image",
            "512",
            "1375"
        ]
    );

    let mut child = pod
        .command("lake", &["env", "lean", "My Proof.lean"])
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"payload")
        .await
        .unwrap();
    let output = child.wait_with_output().await.unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"lake\nenv\nlean\nMy Proof.lean\npayload");

    let bytes = "theorem égalité : 2 = 2 := rfl\n".as_bytes();
    assert!(
        pod.file("My Proof.lean", 0, Some(bytes))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        pod.file("My Proof.lean", bytes.len() as u64, None)
            .await
            .unwrap(),
        bytes
    );
    assert!(
        pod.file("My Proof.lean", bytes.len() as u64 - 1, None)
            .await
            .unwrap_err()
            .to_string()
            .contains("size limit")
    );
    assert!(
        pod.file("missing", 10, None)
            .await
            .unwrap_err()
            .to_string()
            .contains("Tapis file operation failed")
    );
    pod.close().await.unwrap();
    assert!(backend.state("lead").join("deleted").is_file());
}

#[tokio::test]
async fn concurrent_sandbox_cleanup_shares_success_and_retries_failure() {
    use crate::sandbox::{Sandbox, SandboxSpec};
    let backend = Backend::new();
    let root = backend.temp.path();
    fs::write(root.join("startup-reply"), "pod-one\n").unwrap();
    let sandbox = Sandbox::create(
        &SandboxSpec {
            tapis: Some(backend.spec.clone()),
            image: "fixture".into(),
            network: "none".into(),
            packages: root.into(),
            run_id: "unit".into(),
            memory_mib: 128,
            cpus: 1.0,
            pids: 16,
            env: vec![],
        },
        "lead",
        root,
    )
    .await
    .unwrap();
    let state = backend.state("lead");
    fs::write(state.join("busy"), "").unwrap();
    let err = sandbox.close().await.unwrap_err();
    assert!(err.to_string().contains("still running"), "{err:#}");
    fs::remove_file(state.join("busy")).unwrap();

    let (owner, other) = tokio::join!(sandbox.close(), sandbox.close());
    owner.unwrap();
    other.unwrap();
    sandbox.close().await.unwrap();
    assert!(state.join("deleted").is_file());
    assert_eq!(
        fs::read_to_string(state.join("delete-calls")).unwrap(),
        "delete\ndelete\n",
        "one failed delete and one successful retry",
    );
}

#[tokio::test]
async fn startup_requires_a_successful_backend_and_a_pod_identifier() {
    let backend = Backend::new();
    let missing = backend.temp.path().join("missing");
    let (failed, started) = tokio::join!(
        backend.spec.create("absent", &missing, "image", 128, 1.0),
        backend.start(b"pod-one\n"),
    );
    let error = failed.err().expect("missing project started a pod");
    let missing_state = backend.state("absent");
    assert!(
        error.to_string().contains("project missing"),
        "missing-project startup returned {error:#}; backend recorded create arguments: {}",
        missing_state.join("create-args").is_file()
    );
    assert!(!missing_state.join("pod.json").exists());
    let (id, pod) = started.expect("concurrent valid project should still start");
    assert_eq!(id, "pod-one");
    assert!(backend.state("lead").join("pod.json").is_file());
    pod.close().await.unwrap();
}

#[tokio::test]
async fn startup_rejects_invalid_or_blank_pod_identifiers() {
    let backend = Backend::new();
    let error = backend
        .start(&[0xff])
        .await
        .err()
        .expect("invalid UTF-8 was accepted as a pod identifier");
    assert!(
        error.downcast_ref::<std::string::FromUtf8Error>().is_some(),
        "invalid pod identifier returned {error:#}"
    );
    for reply in [b"".as_slice(), b" \n "] {
        let error = backend
            .start(reply)
            .await
            .err()
            .expect("empty pod identifier was accepted");
        assert_eq!(
            error.to_string(),
            "Tapis startup returned an empty pod identifier"
        );
    }
}

#[tokio::test]
async fn prune_retries_every_live_pod_preserves_deleted_receipts_and_reports_failures() {
    let backend = Backend::new();
    for attempt in [
        "active",
        "already-deleted",
        "busy-a",
        "busy-b",
        "never-created",
    ] {
        let state = backend.state(attempt);
        fs::create_dir_all(&state).unwrap();
        if attempt != "never-created" {
            fs::write(state.join("pod.json"), "{}").unwrap();
        }
        if attempt.starts_with("busy-") {
            fs::write(state.join("busy"), "").unwrap();
        }
    }
    let previous = backend.state("already-deleted").join("deleted");
    fs::write(&previous, "earlier cleanup").unwrap();
    let errors = backend.spec.prune().await.unwrap_err().to_string();
    for attempt in ["busy-a", "busy-b"] {
        assert!(errors.contains(attempt));
        assert!(!backend.state(attempt).join("deleted").exists());
        fs::remove_file(backend.state(attempt).join("busy")).unwrap();
    }
    assert!(errors.contains("still running"));
    assert!(backend.state("active").join("deleted").is_file());
    assert!(!backend.state("never-created").join("deleted").exists());
    backend.spec.prune().await.unwrap();
    backend.spec.prune().await.unwrap();
    for attempt in ["busy-a", "busy-b"] {
        assert!(backend.state(attempt).join("deleted").exists());
    }
    assert_eq!(fs::read_to_string(previous).unwrap(), "earlier cleanup");
}

#[tokio::test]
async fn oversized_file_and_diagnostics_are_reported_while_the_backend_is_still_writing() {
    let backend = Backend::new();
    let (_, pod) = backend.start(b"pod-one").await.unwrap();
    let contents = vec![b'x'; 2 * 1024 * 1024];
    for (file, message) in [
        ("Large.lean", "remote file exceeds size limit"),
        ("failed-transfer", "remote error output exceeds limit"),
    ] {
        fs::write(backend.state("lead").join(file), &contents).unwrap();
        let result = tokio::time::timeout(Duration::from_secs(5), pod.file(file, 4096, None))
            .await
            .expect("a full subprocess pipe stalled the transfer");
        assert!(result.unwrap_err().to_string().contains(message));
    }
}
