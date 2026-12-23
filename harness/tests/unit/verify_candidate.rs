use super::verify_candidate;
use crate::proof_files;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use worktrees::{Error, Options, Pool, RelPath, Verification, Verifier, VerifyError};

const SOLUTION: &str = "import Helper\r\ntheorem solved : True := helper\r\n";
const HELPER: &str = "-- π\ntheorem helper : True := by trivial\n";

#[derive(Clone, Copy)]
enum Reply {
    Accepted,
    Rejected,
    Unavailable,
    Unmounted,
    Panicked,
}

struct ScriptedVerifier {
    replies: &'static [Reply],
    roots: Mutex<Vec<PathBuf>>,
}

impl Verifier for ScriptedVerifier {
    fn policy_id(&self) -> &str {
        "retry-fixture"
    }

    fn verify(&self, input: &Verification<'_>) -> Result<String, VerifyError> {
        let index = {
            let mut roots = self.roots.lock().unwrap();
            roots.push(input.root().to_owned());
            roots.len() - 1
        };
        assert_sources(input.root());
        match self.replies[index] {
            Reply::Accepted => Ok("both files checked".into()),
            Reply::Rejected => Err(VerifyError::Rejected("unfinished declaration".into())),
            Reply::Unavailable => Err(std::io::Error::other("service unavailable").into()),
            Reply::Unmounted => Err(std::io::Error::other(
                "bwrap: Can't bind mount /oldroot/ on /newroot/: Unable to apply mount flags: \
                 remount \"/newroot/tmp/containerd-mount1\": Invalid argument",
            )
            .into()),
            Reply::Panicked => panic!("verifier task interrupted"),
        }
    }
}

fn assert_sources(root: &Path) {
    assert_eq!(
        fs::read(root.join("Solution.lean")).unwrap(),
        SOLUTION.as_bytes()
    );
    assert_eq!(
        fs::read(root.join("Helper.lean")).unwrap(),
        HELPER.as_bytes()
    );
}

async fn check_rounds(replies: &'static [Reply], messages: &[&str], blocked_report: bool) {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("template");
    let store = temp.path().join("store");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&store).unwrap();
    for name in ["Solution.lean", "Helper.lean"] {
        fs::write(source.join(name), "-- original template").unwrap();
    }
    let verifier = Arc::new(ScriptedVerifier {
        replies,
        roots: Mutex::default(),
    });
    let options = Options {
        additional_targets: [RelPath::new("Helper.lean").unwrap()].into(),
        ..Options::default()
    };
    let pool = Pool::create(&source, &store, options, verifier.clone()).unwrap();
    let task = pool.task(RelPath::new("Solution.lean").unwrap()).unwrap();
    let mut attempt = task.attempt("retry-test").unwrap();
    attempt.write(SOLUTION.as_bytes()).unwrap();
    fs::write(attempt.root().join("Helper.lean"), HELPER).unwrap();
    let frozen = attempt.freeze().unwrap();
    let candidate = proof_files::save(&frozen, temp.path()).unwrap();
    let pending = temp.path().join("verification.tmp");
    if blocked_report {
        fs::write(&pending, "existing report writer").unwrap();
    }
    let result = verify_candidate(frozen, temp.path()).await;
    let roots = verifier.roots.lock().unwrap();
    assert_eq!(roots.len(), replies.len());
    if roots.len() == 2 {
        assert_ne!(roots[0], roots[1]);
    }
    assert!(roots.iter().all(|p| !p.exists()));
    assert_sources(&candidate);
    assert!(task.winner().unwrap().is_none());
    if blocked_report {
        let error = result
            .err()
            .expect("unrecorded verification cannot succeed");
        assert!(matches!(error, Error::VerifierFailed(_)));
        let detail = error.to_string();
        assert!(detail.contains("verification.txt"), "{detail}");
        assert!(detail.contains(messages[0]), "{detail}");
        assert_eq!(
            fs::read_to_string(pending).unwrap(),
            "existing report writer"
        );
        return;
    }
    let report = fs::read_to_string(temp.path().join("verification.txt")).unwrap();
    let rounds: Vec<_> = report.split("Verification ").skip(1).collect();
    assert_eq!(rounds.len(), messages.len(), "{report}");
    for (i, (round, message)) in rounds.iter().zip(messages).enumerate() {
        assert!(
            round.starts_with(&format!("{}\n", i + 1)) && round.contains(message),
            "{report}"
        );
    }
    match replies.last().unwrap() {
        Reply::Accepted => {
            let verified = result.unwrap();
            assert_eq!(verified.report(), "both files checked");
            assert_sources(&task.publish(verified).unwrap().published().root());
        }
        Reply::Rejected => assert!(matches!(result, Err(Error::Rejected(_)))),
        Reply::Unavailable | Reply::Unmounted | Reply::Panicked => {
            assert!(matches!(result, Err(Error::VerifierFailed(_))))
        }
    }
}

#[tokio::test]
async fn transient_service_failure_rechecks_the_frozen_project() {
    check_rounds(
        &[Reply::Unavailable, Reply::Accepted],
        &["service unavailable", "both files checked"],
        false,
    )
    .await;
}

#[tokio::test]
async fn interrupted_verifier_records_the_failure_then_checks_the_same_project() {
    check_rounds(
        &[Reply::Panicked, Reply::Accepted],
        &["verifier task interrupted", "both files checked"],
        false,
    )
    .await;
}

#[tokio::test]
async fn a_rejection_stops_immediately_or_after_the_service_recovers() {
    check_rounds(&[Reply::Rejected], &["unfinished declaration"], false).await;
    check_rounds(
        &[Reply::Unavailable, Reply::Rejected],
        &["service unavailable", "unfinished declaration"],
        false,
    )
    .await;
}

#[tokio::test]
async fn persistent_failures_stop_after_two_recorded_rounds() {
    check_rounds(
        &[Reply::Unavailable, Reply::Unavailable],
        &["service unavailable", "service unavailable"],
        false,
    )
    .await;
    check_rounds(
        &[Reply::Unavailable, Reply::Panicked],
        &["service unavailable", "verifier task interrupted"],
        false,
    )
    .await;
}

#[tokio::test]
async fn a_sandbox_that_lost_a_mount_gets_more_rounds() {
    use Reply::{Accepted, Unavailable, Unmounted};
    let lost = "containerd-mount1";
    check_rounds(
        &[Unmounted, Unmounted, Unmounted, Accepted],
        &[lost, lost, lost, "both files checked"],
        false,
    )
    .await;
    check_rounds(
        &[Unmounted, Unavailable],
        &[lost, "service unavailable"],
        false,
    )
    .await;
    check_rounds(&[Unmounted; 6], &[lost; 6], false).await;
}

#[tokio::test]
async fn a_failed_report_write_preserves_the_verifier_diagnostic_and_stops() {
    check_rounds(&[Reply::Unavailable], &["service unavailable"], true).await;
    check_rounds(&[Reply::Accepted], &["both files checked"], true).await;
}
