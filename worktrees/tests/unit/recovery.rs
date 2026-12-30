use super::*;

#[test]
fn metadata_preserves_the_v1_record_and_the_order_of_proof_modules() {
    let mut options = Options {
        max_file_bytes: 10,
        max_source_bytes: 20,
        max_entries: 30,
        max_depth: 4,
        excluded_names: [String::from("A")].into(),
        ..Options::default()
    };
    let original = "agent-worktrees-v1\n700a\n10\n20\n30\n4\n41\n";
    assert_eq!(options.metadata("p\n"), original);
    options.additional_targets = [RelPath::new("B").unwrap(), RelPath::new("A").unwrap()].into();
    assert_eq!(
        options.metadata("p\n"),
        format!("{original}file 41\nfile 42\n")
    );
}

#[test]
fn replay_keeps_the_committed_source_after_the_original_template_changes() {
    let f = Fixture::new();
    let nested = RelPath::new("Proofs/Result.lean").unwrap();
    fs::create_dir(f.source.join("Proofs")).unwrap();
    let pool = f.pool();
    let t = pool.task(nested.clone()).unwrap();
    let attempt = t.attempt("first").unwrap();
    assert_eq!(attempt.target(), &nested);
    fs::write(attempt.root().join(nested.as_path()), b"result").unwrap();
    let frozen = attempt.freeze().unwrap();
    assert_eq!(frozen.target(), &nested);
    assert_eq!(frozen.bytes(), b"result");
    assert_eq!(frozen.files().len(), 1);
    let verified = frozen.verify().unwrap();
    assert_eq!(verified.report(), "accepted");
    assert_eq!(verified.target(), &nested);
    let first = t.publish(verified).unwrap();
    assert_eq!(first.published().target(), &nested);

    fs::write(
        f.source.join("Solution.lean"),
        "changed after pool creation",
    )
    .unwrap();
    let reopened = Pool::open(pool.store(), Options::default(), Arc::new(Accept)).unwrap();
    let task = reopened.task(nested.clone()).unwrap();
    let winner = task.winner().unwrap().unwrap();
    assert_eq!(winner.target(), task.target());
    assert_eq!(winner.agent().unwrap(), "first");
    assert_eq!(winner.report().unwrap(), "accepted");
    assert_eq!(fs::read(winner.file()).unwrap(), b"result");
    let baseline = f._dir.path.join("baseline");
    reopened.write_baseline(&baseline).unwrap();
    assert_eq!(
        fs::read(baseline.join("Solution.lean")).unwrap(),
        b"original"
    );
    assert!(!baseline.join(nested.as_path()).exists());
}

#[test]
fn restored_receipts_report_the_result_that_needs_repair() {
    let f = Fixture::new();
    let t = task(&f.pool());
    let result = t.publish(verified(&t, b"proof")).unwrap();
    let winner = result.published();
    for (member, value) in [
        ("agent", &[255][..]),
        ("report", &[255]),
        ("target", b"Other"),
        ("policy", b"old"),
    ] {
        let path = winner.dir.join(member);
        let before = fs::read(&path).unwrap();
        fs::write(&path, value).unwrap();
        assert!(
            matches!(t.winner(), Err(Error::CorruptStore(dir)) if dir == winner.dir),
            "{member}"
        );
        fs::write(path, before).unwrap();
    }
    assert_eq!(t.winner().unwrap().unwrap().file(), winner.file());
}

#[test]
fn changing_the_configuration_is_distinct_from_a_missing_store() {
    let f = Fixture::new();
    let pool = f.pool();
    for max_depth in [8, 65, 128] {
        let options = Options {
            max_depth,
            ..Options::default()
        };
        let Err(error) = Pool::open(pool.store(), options, Arc::new(Accept)) else {
            panic!("pool reopened with different options");
        };
        assert!(matches!(error, Error::PolicyMismatch));
        assert_eq!(
            error.to_string(),
            "pool options or verifier policy do not match"
        );
    }
    fs::remove_file(pool.store().join("metadata")).unwrap();
    assert!(
        matches!(Pool::open(pool.store(), Options::default(), Arc::new(Accept)),
        Err(Error::Io(e)) if e.kind() == io::ErrorKind::NotFound)
    );
}

#[test]
fn discarded_attempts_and_unleased_scratch_do_not_block_a_restart() {
    let f = Fixture::new();
    let pool = f.pool();
    let scratch = pool.store().join("scratch");
    let active = task(&pool).attempt("active").unwrap();
    fs::create_dir(scratch.join("interrupted")).unwrap();
    fs::write(scratch.join("note"), b"keep").unwrap();
    let abandoned = task(&pool).attempt("discard").unwrap();
    let editable = abandoned.root();
    abandoned.discard().unwrap();
    assert!(!editable.exists());
    assert_eq!(pool.prune_abandoned().unwrap(), 1);
    assert_eq!(pool.prune_abandoned().unwrap(), 0);
    assert!(active.root().is_dir());
    assert!(scratch.join("note").is_file());
    assert!(task(&pool).winner().unwrap().is_none());
}

#[test]
fn restoring_a_snapshot_keeps_original_modes_and_untouched_files() {
    let main = RelPath::new("Main.lean").unwrap();
    let script = RelPath::new("Helper").unwrap();
    let extra = RelPath::new("New.lean").unwrap();
    let entry = |bytes: &[u8], executable| Entry::File {
        bytes: Arc::from(bytes),
        executable,
    };
    let snapshot = Snapshot(
        [
            (main.clone(), entry(b"before", 0o100)),
            (script.clone(), entry(b"helper", 0o111)),
        ]
        .into(),
    );
    let result = snapshot.with_candidate(
        &[
            (main.clone(), Arc::from(&b"after"[..])),
            (extra.clone(), Arc::from(&b"new"[..])),
        ]
        .into(),
    );
    assert_eq!(snapshot.0[&main], entry(b"before", 0o100));
    assert!(!snapshot.0.contains_key(&extra));
    assert_eq!(result.0[&main], entry(b"after", 0o100));
    assert_eq!(result.0[&script], snapshot.0[&script]);
    assert_eq!(result.0[&extra], entry(b"new", 0));
}

#[test]
fn preparing_a_verifier_does_not_consume_a_live_attempt_or_publish_a_proof() {
    let f = Fixture::new();
    let pool = f.pool();
    let t = task(&pool);
    let mut attempt = t.attempt("worker").unwrap();
    attempt.write(b"private edit").unwrap();
    t.clone().prepare_verifier().unwrap();
    assert!(t.winner().unwrap().is_none());
    assert_eq!(
        fs::read(pool.store().join("source/Solution.lean")).unwrap(),
        b"original"
    );
    attempt.write(b"final proof").unwrap();
    let published = t
        .publish(attempt.freeze().unwrap().verify().unwrap())
        .unwrap();
    assert_eq!(
        fs::read(published.published().file()).unwrap(),
        b"final proof"
    );
}

#[test]
fn a_transient_verifier_failure_keeps_the_frozen_candidate_retryable() {
    use std::error::Error as _;
    use std::sync::atomic::AtomicBool;

    struct Retry(AtomicBool);
    impl Verifier for Retry {
        fn policy_id(&self) -> &str {
            "retry-v1"
        }
        fn verify(&self, input: &Verification<'_>) -> Result<String, VerifyError> {
            assert_eq!(input.policy_id(), self.policy_id());
            assert_eq!(input.target().as_str(), "Solution.lean");
            assert!(input.is_multi_file());
            assert_eq!(fs::read(input.root().join("Aux.lean"))?, b"lemma");
            assert!(input.pool().store().join("source").is_dir());
            if self.0.swap(true, Ordering::SeqCst) {
                Ok("verified on retry".into())
            } else {
                Err(io::Error::from(io::ErrorKind::TimedOut).into())
            }
        }
    }

    let f = Fixture::new();
    fs::write(f.source.join("Aux.lean"), b"lemma").unwrap();
    let options = Options {
        additional_targets: [RelPath::new("Aux.lean").unwrap()].into(),
        ..Options::default()
    };
    let pool = Pool::create(
        &f.source,
        &f.store,
        options,
        Arc::new(Retry(AtomicBool::new(false))),
    )
    .unwrap();
    let t = task(&pool);
    let mut attempt = t.attempt("retrying worker").unwrap();
    attempt.write(b"proof").unwrap();
    let frozen = attempt.freeze().unwrap();
    let Err(failure) = frozen.clone().verify() else {
        panic!("first verification should time out")
    };
    assert!(matches!(&failure, Error::VerifierFailed(e) if e.kind() == io::ErrorKind::TimedOut));
    assert_eq!(
        failure.to_string(),
        format!(
            "verifier failed: {}",
            io::Error::from(io::ErrorKind::TimedOut)
        )
    );
    assert!(failure.source().unwrap().is::<io::Error>());
    assert!(t.winner().unwrap().is_none());
    assert_eq!(
        fs::read_dir(pool.store().join("scratch")).unwrap().count(),
        0
    );
    let published = t.publish(frozen.verify().unwrap()).unwrap();
    assert_eq!(published.published().report().unwrap(), "verified on retry");
    assert_eq!(fs::read(published.published().file()).unwrap(), b"proof");
}

#[test]
fn a_policy_changed_during_verification_never_produces_a_receipt() {
    use std::sync::atomic::AtomicBool;
    struct ChangingPolicy(AtomicBool);
    impl Verifier for ChangingPolicy {
        fn policy_id(&self) -> &str {
            if self.0.load(Ordering::SeqCst) {
                "new"
            } else {
                "old"
            }
        }
        fn verify(&self, _: &Verification<'_>) -> Result<String, VerifyError> {
            assert!(
                !self.0.swap(true, Ordering::SeqCst),
                "outdated work reached the verifier"
            );
            Ok("old policy".into())
        }
    }
    let f = Fixture::new();
    let verifier = Arc::new(ChangingPolicy(AtomicBool::new(false)));
    let pool = Pool::create(&f.source, &f.store, Options::default(), verifier.clone()).unwrap();
    let task = task(&pool);
    let candidate = task.attempt("agent").unwrap().freeze().unwrap();
    assert!(matches!(
        candidate.clone().verify(),
        Err(Error::PolicyMismatch)
    ));
    assert!(matches!(candidate.verify(), Err(Error::PolicyMismatch)));
    assert!(matches!(
        Pool::open(pool.store(), Options::default(), verifier),
        Err(Error::PolicyMismatch)
    ));
    assert!(task.winner().unwrap().is_none());
    assert_eq!(
        fs::read_dir(pool.store().join("scratch")).unwrap().count(),
        0
    );
}

#[test]
fn candidate_file_and_combined_limits_apply_at_different_stages() {
    let f = Fixture::new();
    fs::write(f.source.join("Solution.lean"), b"1234").unwrap();
    fs::write(f.source.join("Aux.lean"), b"12").unwrap();
    let options = Options {
        max_file_bytes: 5,
        max_source_bytes: 7,
        additional_targets: [RelPath::new("Aux.lean").unwrap()].into(),
        ..Options::default()
    };
    let pool = Pool::create(&f.source, &f.store, options, Arc::new(Accept)).unwrap();
    let task = task(&pool);
    assert_eq!(task.limits().max_file_bytes, 5);
    let mut attempt = task.attempt("first").unwrap();
    assert!(matches!(
        attempt.write(b"123456"),
        Err(Error::LimitExceeded("target bytes"))
    ));
    assert_eq!(
        fs::read(attempt.root().join("Solution.lean")).unwrap(),
        b"1234"
    );
    attempt.write(b"12345").unwrap();
    assert_eq!(attempt.freeze().unwrap().bytes(), b"12345");
    let mut attempt = task.attempt("second").unwrap();
    attempt.write(b"12345").unwrap();
    fs::write(attempt.root().join("Aux.lean"), b"123").unwrap();
    assert!(matches!(attempt.freeze(), Err(Error::LimitExceeded(_))));
    assert!(task.winner().unwrap().is_none());
}

#[test]
fn copying_a_template_checks_the_budget_before_creating_the_destination() {
    let f = Fixture::new();
    fs::create_dir(f.source.join("generated")).unwrap();
    fs::write(f.source.join("generated/cache"), b"cached").unwrap();
    fs::write(f.source.join("helper"), b"helper").unwrap();
    let destination = f._dir.path.join("copy");
    let mut options = Options {
        max_file_bytes: 8,
        max_source_bytes: 13,
        max_entries: 2,
        ..Options::default()
    };
    options.excluded_names.insert("generated".into());
    assert!(matches!(
        copy_template(&f.source, &destination, &options),
        Err(Error::LimitExceeded("source bytes"))
    ));
    assert!(!destination.exists());
    options.max_source_bytes = 14;
    copy_template(&f.source, &destination, &options).unwrap();
    assert_eq!(
        fs::read(destination.join("Solution.lean")).unwrap(),
        b"original"
    );
    assert_eq!(fs::read(destination.join("helper")).unwrap(), b"helper");
    assert!(!destination.join("generated").exists());
    fs::write(destination.join("helper"), b"local edit").unwrap();
    assert!(
        matches!(copy_template(&f.source, &destination, &options), Err(Error::Io(e)) if e.kind() == io::ErrorKind::AlreadyExists)
    );
    assert_eq!(fs::read(destination.join("helper")).unwrap(), b"local edit");
}

#[test]
fn review_after_an_uncertain_commit_identifies_the_visible_result_and_cause() {
    use std::error::Error as _;
    let f = Fixture::new();
    let t = task(&f.pool());
    COMMIT_FAULT.with(|fault| fault.set(2));
    let error = t.publish(verified(&t, b"first")).unwrap_err();
    let winner = t.winner().unwrap().unwrap();
    let message = error.to_string();
    assert!(message.contains(winner.root().to_str().unwrap()));
    assert!(message.contains(&error.source().unwrap().to_string()));
    fs::remove_file(winner.file()).unwrap();
    let failure = t.winner().unwrap_err();
    assert!(failure.to_string().contains(winner.dir.to_str().unwrap()));
    assert!(matches!(failure, Error::CorruptStore(_)));
    assert!(failure.source().is_none());
}

#[test]
fn restored_support_files_keep_their_original_bytes_and_executable_bits() {
    let f = Fixture::new();
    let support = "prepare";
    let original = b"prepare step A";
    let script = f.source.join(support);
    fs::write(&script, original).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let pool = f.pool();
    let t = task(&pool);
    let published = t.publish(verified(&t, b"accepted proof")).unwrap();
    let winner = published.published();
    let restored = winner.root().join(support);

    for bytes in [b"prepare step B".as_slice(), b"", b"prepare step A twice"] {
        fs::write(&restored, bytes).unwrap();
        assert!(matches!(t.winner(), Err(Error::CorruptStore(path)) if path == winner.dir));
    }
    fs::write(&restored, original).unwrap();
    fs::set_permissions(&restored, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(matches!(t.winner(), Err(Error::CorruptStore(path)) if path == winner.dir));
    fs::set_permissions(&restored, fs::Permissions::from_mode(0o700)).unwrap();
    let retried = t.publish(verified(&t, b"later proof")).unwrap();
    assert!(matches!(retried, PublishOutcome::AlreadyWon(_)));
    assert_eq!(
        fs::read(retried.published().file()).unwrap(),
        b"accepted proof"
    );
}

#[test]
fn rejected_and_oversized_reports_leave_the_task_open_for_a_valid_proof() {
    struct Report;
    impl Verifier for Report {
        fn policy_id(&self) -> &str {
            "report-v1"
        }
        fn verify(&self, input: &Verification<'_>) -> Result<String, VerifyError> {
            let proof = fs::read(input.root().join(input.target().as_path()))?;
            match proof.as_slice() {
                b"unfinished" => Err(VerifyError::Rejected("proof is unfinished".into())),
                b"too long" => Ok("r".repeat(MAX_REPORT + 1)),
                _ => Ok("r".repeat(MAX_REPORT)),
            }
        }
    }
    let f = Fixture::new();
    let pool = Pool::create(&f.source, &f.store, Options::default(), Arc::new(Report)).unwrap();
    let t = task(&pool);
    assert!(matches!(
        t.attempt("a".repeat(MAX_REPORT + 1)),
        Err(Error::LimitExceeded("agent label"))
    ));
    let freeze = |source: &[u8]| {
        let mut attempt = t.attempt("first").unwrap();
        attempt.write(source).unwrap();
        attempt.freeze().unwrap()
    };
    let rejected = freeze(b"unfinished").verify().err().unwrap();
    assert!(matches!(&rejected, Error::Rejected(reason) if reason == "proof is unfinished"));
    assert!(rejected.to_string().contains("proof is unfinished"));
    assert!(matches!(
        freeze(b"too long").verify(),
        Err(Error::LimitExceeded("verification report"))
    ));
    assert!(t.winner().unwrap().is_none());
    assert_eq!(
        fs::read_dir(pool.store().join("scratch")).unwrap().count(),
        0
    );

    let another = pool.task(RelPath::new("Other.lean").unwrap()).unwrap();
    assert!(matches!(
        another.publish(freeze(b"valid").verify().unwrap()),
        Err(Error::WrongTask)
    ));
    assert!(another.winner().unwrap().is_none());
    let published = t.publish(freeze(b"valid").verify().unwrap()).unwrap();
    assert_eq!(published.published().report().unwrap().len(), MAX_REPORT);
    assert_eq!(t.winner().unwrap().unwrap().agent().unwrap(), "first");
}

#[test]
fn invalid_proof_modules_leave_no_result_slots_and_a_new_target_can_still_win() {
    let f = Fixture::new();
    fs::create_dir(f.source.join("Proofs")).unwrap();
    let helper = RelPath::new("Proofs/Helper.lean").unwrap();
    fs::write(f.source.join(helper.as_path()), b"helper").unwrap();
    let options = Options {
        additional_targets: [helper.clone()].into(),
        ..Options::default()
    };
    let pool = Pool::create(&f.source, &f.store, options, Arc::new(Accept)).unwrap();
    for (target, reason) in [
        ("Proofs/Helper.lean", "distinct template file"),
        ("Proofs", "target is a directory"),
        ("Proofs/.lake/Main.lean", "excluded"),
        ("Missing/Main.lean", "target parent"),
        ("Solution.lean/Main.lean", "target parent"),
    ] {
        let Err(Error::InvalidConfiguration(message)) = pool.task(RelPath::new(target).unwrap())
        else {
            panic!("expected an invalid target: {target}");
        };
        assert!(message.contains(reason), "{target}: {message}");
    }
    assert_eq!(
        fs::read_dir(pool.store().join("results")).unwrap().count(),
        0
    );
    let t = pool
        .task(RelPath::new("Proofs/Main.lean").unwrap())
        .unwrap();
    let result = t.publish(verified(&t, b"new main")).unwrap();
    let winner = result.published();
    assert_eq!(fs::read(winner.file()).unwrap(), b"new main");
    assert_eq!(
        fs::read(winner.root().join(helper.as_path())).unwrap(),
        b"helper"
    );
    assert!(!f.source.join("Proofs/Main.lean").exists());
}

#[test]
fn invalid_pool_locations_and_policy_ids_do_not_allocate_a_run() {
    struct Policy(String);
    impl Verifier for Policy {
        fn policy_id(&self) -> &str {
            &self.0
        }
        fn verify(&self, _: &Verification<'_>) -> Result<String, VerifyError> {
            Ok("accepted".into())
        }
    }

    let fixture = Fixture::new();
    let nested = fixture.source.join("runs");
    fs::create_dir(&nested).unwrap();
    let error = Pool::create(
        &fixture.source,
        &nested,
        Options::default(),
        Arc::new(Accept),
    )
    .err()
    .unwrap();
    assert_eq!(
        error.to_string(),
        "invalid configuration: store must be outside the template"
    );
    assert_eq!(fs::read_dir(&nested).unwrap().count(), 0);

    let max = MAX_REPORT / 4;
    for invalid in [String::new(), "x".repeat(max + 1)] {
        let error = Pool::create(
            &fixture.source,
            &fixture.store,
            Options::default(),
            Arc::new(Policy(invalid)),
        )
        .err()
        .unwrap();
        assert_eq!(
            error.to_string(),
            "invalid configuration: policy ID is empty or too long"
        );
        assert_eq!(fs::read_dir(&fixture.store).unwrap().count(), 0);
    }
    let policy = Arc::new(Policy("x".repeat(max)));
    let pool = Pool::create(
        &fixture.source,
        &fixture.store,
        Options::default(),
        policy.clone(),
    )
    .unwrap();
    let reopened = Pool::open(pool.store(), Options::default(), policy).unwrap();
    assert!(task(&reopened).winner().unwrap().is_none());
}

#[test]
fn capturing_a_nested_project_counts_directories_and_excludes_build_outputs() {
    let f = Fixture::new();
    fs::create_dir_all(f.source.join("Proofs/Parts")).unwrap();
    fs::write(f.source.join("Proofs/Parts/Lemma.lean"), b"proof").unwrap();
    fs::create_dir_all(f.source.join("Proofs/.lake/build/deeper")).unwrap();
    fs::write(f.source.join("Proofs/.lake/build/deeper/cache"), b"ignored").unwrap();
    let dest = f._dir.path.join("copy");
    let mut options = Options {
        max_entries: 4,
        max_depth: 1,
        ..Options::default()
    };
    let error = copy_template(&f.source, &dest, &options).unwrap_err();
    assert_eq!(error.to_string(), "capture limit exceeded: directory depth");
    assert!(!dest.exists());
    options.max_depth = 2;
    options.max_entries = 3;
    let error = copy_template(&f.source, &dest, &options).unwrap_err();
    assert_eq!(error.to_string(), "capture limit exceeded: entry count");
    assert!(!dest.exists());
    options.max_entries = 4;
    copy_template(&f.source, &dest, &options).unwrap();
    assert_eq!(
        fs::read(dest.join("Proofs/Parts/Lemma.lean")).unwrap(),
        b"proof"
    );
    assert_eq!(fs::read(dest.join("Solution.lean")).unwrap(), b"original");
    assert!(!dest.join("Proofs/.lake").exists());
}

#[test]
fn a_verifier_that_rewrites_lean_source_leaves_the_frozen_submission_retryable() {
    use std::sync::atomic::AtomicBool;
    struct Formatter(AtomicBool);
    impl Verifier for Formatter {
        fn policy_id(&self) -> &str {
            "formatting-check-v1"
        }
        fn verify(&self, input: &Verification<'_>) -> Result<String, VerifyError> {
            if self.0.swap(false, Ordering::SeqCst) {
                fs::write(
                    input.root().join(input.target().as_path()),
                    b"formatted proof",
                )?;
            }
            Ok("check passed".into())
        }
    }

    let f = Fixture::new();
    let pool = Pool::create(
        &f.source,
        &f.store,
        Options::default(),
        Arc::new(Formatter(AtomicBool::new(true))),
    )
    .unwrap();
    let task = task(&pool);
    let mut attempt = task.attempt("formatter").unwrap();
    attempt.write(b"original proof").unwrap();
    let frozen = attempt.freeze().unwrap();
    let error = frozen.clone().verify().err().unwrap();
    assert!(matches!(error, Error::VerificationInputsChanged));
    assert_eq!(
        error.to_string(),
        "verifier changed protected source inputs"
    );
    assert!(task.winner().unwrap().is_none());
    assert_eq!(
        fs::read_dir(pool.store().join("scratch")).unwrap().count(),
        0
    );
    let outcome = task.publish(frozen.verify().unwrap()).unwrap();
    assert_eq!(
        fs::read(outcome.published().file()).unwrap(),
        b"original proof"
    );
}

#[test]
fn reopened_controllers_recover_the_winner_only_after_its_report_is_restored() {
    let f = Fixture::new();
    let pool = f.pool();
    let original = task(&pool);
    let reopened = Pool::open(pool.store(), Options::default(), Arc::new(Accept)).unwrap();
    let other = task(&reopened);

    let mixed_up = other
        .publish(verified(&original, b"unpublished"))
        .unwrap_err();
    assert!(matches!(mixed_up, Error::WrongTask));
    assert_eq!(
        mixed_up.to_string(),
        "verified candidate belongs to a different pool or target"
    );
    assert!(other.winner().unwrap().is_none());

    let result = original
        .publish(verified(&original, b"first proof"))
        .unwrap();
    let published = result.published();
    let report = published.dir.join("report");
    fs::remove_file(&report).unwrap();
    let missing = published.report().unwrap_err();
    assert!(matches!(&missing, Error::Io(e) if e.kind() == io::ErrorKind::NotFound));
    assert!(
        missing
            .to_string()
            .starts_with("filesystem operation failed: ")
    );
    assert!(matches!(other.winner(), Err(Error::CorruptStore(path)) if path == published.dir));

    fs::create_dir(&report).unwrap();
    assert!(
        matches!(published.report(), Err(Error::UnsupportedEntry(path)) if path == Path::new("report"))
    );
    assert!(matches!(other.winner(), Err(Error::CorruptStore(path)) if path == published.dir));
    fs::remove_dir(&report).unwrap();
    fs::write(report, "accepted").unwrap();
    let retry = other.publish(verified(&other, b"later proof")).unwrap();
    assert!(matches!(retry, PublishOutcome::AlreadyWon(_)));
    assert_eq!(retry.published().report().unwrap(), "accepted");
    assert_eq!(fs::read(retry.published().file()).unwrap(), b"first proof");
}

#[test]
fn reopened_winners_must_fit_the_original_file_and_project_budgets() {
    let f = Fixture::new();
    fs::write(f.source.join("Solution.lean"), b"123").unwrap();
    fs::write(f.source.join("Aux.lean"), b"ab").unwrap();
    fs::write(f.source.join("Fixed.lean"), b"c").unwrap();
    let options = Options {
        max_file_bytes: 5,
        max_source_bytes: 8,
        additional_targets: [RelPath::new("Aux.lean").unwrap()].into(),
        ..Options::default()
    };
    let pool = Pool::create(&f.source, &f.store, options.clone(), Arc::new(Accept)).unwrap();
    let publisher = task(&pool);
    let result = publisher.publish(verified(&publisher, b"12345")).unwrap();
    let first = result.published();
    let auxiliary = first.root().join("Aux.lean");
    let reopened = Pool::open(pool.store(), options, Arc::new(Accept)).unwrap();
    let reader = task(&reopened);
    assert_eq!(reader.winner().unwrap().unwrap().file(), first.file());

    for (primary, aux) in [
        ("123456", ""),
        ("", "abcdef"),
        ("12345", "abcd"),
        ("12345", "abc"),
    ] {
        fs::write(first.file(), primary).unwrap();
        fs::write(&auxiliary, aux).unwrap();
        assert!(
            matches!(reader.winner(), Err(Error::CorruptStore(path)) if path == first.dir),
            "restored primary {primary:?}, auxiliary {aux:?}"
        );
        assert!(
            matches!(reader.publish(verified(&reader, b"next")), Err(Error::CorruptStore(path)) if path == first.dir)
        );
        assert_eq!(fs::read(first.file()).unwrap(), primary.as_bytes());
    }

    fs::write(first.file(), b"12345").unwrap();
    fs::remove_file(&auxiliary).unwrap();
    fs::create_dir(&auxiliary).unwrap();
    assert!(matches!(reader.winner(), Err(Error::CorruptStore(path)) if path == first.dir));
    fs::remove_dir(&auxiliary).unwrap();
    fs::write(auxiliary, b"ab").unwrap();
    let retry = reader.publish(verified(&reader, b"next")).unwrap();
    assert!(matches!(retry, PublishOutcome::AlreadyWon(_)));
    assert_eq!(fs::read(retry.published().file()).unwrap(), b"12345");
}

#[test]
fn additional_modules_must_be_files_in_the_captured_template() {
    let f = Fixture::new();
    fs::create_dir(f.source.join("Proofs")).unwrap();
    let helper = RelPath::new("Proofs/Helper.lean").unwrap();
    let options = Options {
        additional_targets: [helper.clone()].into(),
        ..Options::default()
    };
    for create_directory in [false, true] {
        if create_directory {
            fs::create_dir(f.source.join(helper.as_path())).unwrap();
        }
        let pool = Pool::create(&f.source, &f.store, options.clone(), Arc::new(Accept)).unwrap();
        let Err(Error::InvalidConfiguration(reason)) =
            pool.task(RelPath::new("Solution.lean").unwrap())
        else {
            panic!("expected the missing or non-file helper to be rejected");
        };
        assert_eq!(
            reason,
            "expected a distinct template file: Proofs/Helper.lean"
        );
        assert_eq!(
            fs::read_dir(pool.store().join("results")).unwrap().count(),
            0
        );
    }
    fs::remove_dir(f.source.join(helper.as_path())).unwrap();
    fs::write(f.source.join(helper.as_path()), b"helper").unwrap();
    let repaired = Pool::create(&f.source, &f.store, options, Arc::new(Accept)).unwrap();
    let task = task(&repaired);
    let win = task.publish(verified(&task, b"proof")).unwrap();
    assert_eq!(
        fs::read(win.published().root().join(helper.as_path())).unwrap(),
        b"helper"
    );
}

#[test]
fn restoring_the_result_directory_and_its_dependency_recovers_the_original_winner() {
    let f = Fixture::new();
    fs::write(f.source.join("Library.lean"), b"library").unwrap();
    let pool = f.pool();
    let writer = task(&pool);
    let winner = writer.publish(verified(&writer, b"first proof")).unwrap();
    let first = winner.published();
    let reopened = Pool::open(pool.store(), Options::default(), Arc::new(Accept)).unwrap();
    let reader = task(&reopened);

    let backup = f._dir.path.join("winner-backup");
    fs::rename(&first.dir, &backup).unwrap();
    fs::write(&first.dir, b"incomplete restoration").unwrap();
    assert!(matches!(reader.winner(), Err(Error::CorruptStore(path)) if path == first.dir));
    assert_eq!(fs::read(&first.dir).unwrap(), b"incomplete restoration");
    fs::remove_file(&first.dir).unwrap();
    fs::rename(backup, &first.dir).unwrap();

    let library = first.root().join("Library.lean");
    fs::remove_file(&library).unwrap();
    fs::create_dir(&library).unwrap();
    assert!(matches!(reader.winner(), Err(Error::CorruptStore(path)) if path == first.dir));
    assert!(matches!(
        reader.publish(verified(&reader, b"retry")),
        Err(Error::CorruptStore(path)) if path == first.dir
    ));
    fs::remove_dir(&library).unwrap();
    fs::write(&library, b"library").unwrap();

    let retry = reader.publish(verified(&reader, b"later proof")).unwrap();
    assert!(matches!(retry, PublishOutcome::AlreadyWon(_)));
    assert_eq!(fs::read(retry.published().file()).unwrap(), b"first proof");
}

#[test]
fn pruning_reports_an_unreadable_lease_and_resumes_after_repair() {
    let f = Fixture::new();
    let pool = f.pool();
    let live = task(&pool).attempt("live").unwrap();
    let abandoned = pool.store().join("scratch/interrupted");
    fs::create_dir_all(abandoned.join("lease")).unwrap();
    assert!(
        matches!(pool.prune_abandoned(), Err(Error::Io(e)) if e.kind() == io::ErrorKind::IsADirectory)
    );
    assert!(abandoned.is_dir());
    assert!(live.root().is_dir());

    fs::remove_dir(abandoned.join("lease")).unwrap();
    assert_eq!(pool.prune_abandoned().unwrap(), 1);
    assert!(!abandoned.exists());
    assert_eq!(
        fs::read(live.root().join("Solution.lean")).unwrap(),
        b"original"
    );
}

#[test]
fn copying_a_project_identifies_unrepresentable_filenames_and_runtime_sockets() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::net::UnixListener;

    let f = Fixture::new();
    let copy = f._dir.path.join("copy");
    let invalid_name = f.source.join(OsStr::from_bytes(b"proof-\xff.lean"));
    fs::write(&invalid_name, b"proof").unwrap();
    let error = copy_template(&f.source, &copy, &Options::default()).unwrap_err();
    assert!(matches!(error, Error::InvalidPath(reason) if reason == "non-UTF-8 filename"));
    assert!(!copy.exists());
    fs::remove_file(invalid_name).unwrap();

    let invalid_path = f.source.join("proof\\name.lean");
    fs::write(&invalid_path, b"proof").unwrap();
    let error = copy_template(&f.source, &copy, &Options::default()).unwrap_err();
    assert!(matches!(error, Error::InvalidPath(path) if path == "proof\\name.lean"));
    assert!(!copy.exists());
    fs::remove_file(invalid_path).unwrap();

    let socket = f.source.join("editor.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let error = copy_template(&f.source, &copy, &Options::default()).unwrap_err();
    assert!(matches!(&error, Error::UnsupportedEntry(path) if path == Path::new("editor.sock")));
    assert!(error.to_string().contains("editor.sock"));
    assert!(!copy.exists());
    drop(listener);
    fs::remove_file(socket).unwrap();

    copy_template(&f.source, &copy, &Options::default()).unwrap();
    assert_eq!(fs::read(copy.join("Solution.lean")).unwrap(), b"original");
}
