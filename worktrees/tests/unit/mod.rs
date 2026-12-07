use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FsOperation {
    CreateLease,
    PruneLock,
    PruneRemove,
    ReadRegular,
    ReplaceMetadata,
    ReplaceStage,
    ReplaceWrite,
    WriteMetadata,
}

thread_local! {
    static FILESYSTEM_FAULT: std::cell::Cell<Option<(FsOperation, io::ErrorKind)>> =
        const { std::cell::Cell::new(None) };
}

pub(super) fn filesystem_fault(operation: FsOperation) -> io::Result<()> {
    FILESYSTEM_FAULT.with(|fault| match fault.get() {
        Some((pending, kind)) if operation == pending => {
            fault.set(None);
            Err(kind.into())
        }
        _ => Ok(()),
    })
}

struct Accept;
impl Verifier for Accept {
    fn policy_id(&self) -> &str {
        "tests/accept-v1"
    }
    fn verify(&self, _: &Verification<'_>) -> Result<String, VerifyError> {
        Ok("accepted".into())
    }
}

struct Fixture {
    _dir: OwnedDir,
    source: PathBuf,
    store: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let dir = OwnedDir::create(&std::env::temp_dir(), "worktrees-test").unwrap();
        let source = dir.path.join("template");
        private_dir(&source).unwrap();
        fs::write(source.join("Solution.lean"), "original").unwrap();
        private_dir(&dir.path.join("runs")).unwrap();
        Self {
            store: dir.path.join("runs"),
            source,
            _dir: dir,
        }
    }
    fn pool(&self) -> Pool {
        Pool::create(
            &self.source,
            &self.store,
            Options::default(),
            Arc::new(Accept),
        )
        .unwrap()
    }
}
fn task(pool: &Pool) -> Task {
    pool.task(RelPath::new("Solution.lean").unwrap()).unwrap()
}
fn verified(task: &Task, bytes: &[u8]) -> Verified {
    let mut a = task.attempt("worker").unwrap();
    a.write(bytes).unwrap();
    a.freeze().unwrap().verify().unwrap()
}

#[test]
fn path_limits_count_utf8_bytes_and_preserve_lean_names() {
    let component = format!("{}a", "é".repeat(127));
    let path = format!("Proofs/{component}");
    let rel = RelPath::new(&path).unwrap();
    assert_eq!(rel.to_string(), path);
    assert_eq!(rel.as_path(), Path::new(&path));
    assert!(matches!(
        RelPath::new(format!("{path}a")),
        Err(Error::InvalidPath(_))
    ));

    let prefix = format!("{component}/").repeat(15);
    let at_limit = format!("{prefix}{}/x", "y".repeat(254));
    assert_eq!(at_limit.len(), 4096);
    assert!(RelPath::new(&at_limit).is_ok());
    let too_long = at_limit + "x";
    assert!(matches!(
        RelPath::new(too_long.as_str()),
        Err(Error::InvalidPath(_))
    ));
}

#[test]
fn invalid_module_paths_report_the_original_spelling() {
    for input in [
        "",
        "/Main.lean",
        "Proofs//Main.lean",
        "Proofs/",
        "./Main.lean",
        "Proofs/../Main.lean",
        "Proofs\\Main.lean",
        "Main\0.lean",
    ] {
        let error = RelPath::new(input).unwrap_err();
        assert!(matches!(&error, Error::InvalidPath(path) if path == input));
        assert_eq!(
            error.to_string(),
            format!("invalid relative path: {input:?}")
        );
    }
}

#[test]
fn capture_limits_accept_the_boundaries_and_reject_unusable_values() {
    let allowed = Options {
        max_file_bytes: 1,
        max_source_bytes: 1,
        max_entries: 1,
        max_depth: 128,
        ..Options::default()
    };
    assert!(allowed.validate().is_ok());
    for invalid in [
        Options {
            max_file_bytes: 0,
            ..allowed.clone()
        },
        Options {
            max_source_bytes: 0,
            ..allowed.clone()
        },
        Options {
            max_entries: 0,
            ..allowed.clone()
        },
        Options {
            max_depth: 0,
            ..allowed.clone()
        },
        Options {
            max_depth: 129,
            ..allowed.clone()
        },
        Options {
            max_file_bytes: u64::MAX,
            max_source_bytes: u64::MAX,
            ..allowed.clone()
        },
        Options {
            excluded_names: BTreeSet::from([String::from("nested/entry")]),
            ..allowed
        },
    ] {
        assert!(matches!(
            invalid.validate(),
            Err(Error::InvalidConfiguration(_))
        ));
    }
}

#[test]
fn pruning_preserves_live_directories_and_removes_abandoned_ones() {
    let f = Fixture::new();
    let pool = f.pool();
    let a = task(&pool).attempt("live").unwrap();
    let mut abandoned = OwnedDir::create(&pool.store().join("scratch"), "abandoned").unwrap();
    let abandoned_path = abandoned.path.clone();
    abandoned.persist();
    drop(abandoned);
    assert_eq!(pool.prune_abandoned().unwrap(), 1);
    assert!(a.root().is_dir());
    assert!(!abandoned_path.exists());
}

#[test]
fn error_before_rename_leaves_no_winner() {
    let f = Fixture::new();
    let pool = f.pool();
    let t = task(&pool);
    let v = verified(&t, b"proof");
    COMMIT_FAULT.with(|fault| fault.set(1));
    assert!(matches!(t.publish(v), Err(Error::Io(_))));
    assert!(t.winner().unwrap().is_none());
    assert_eq!(
        fs::read_dir(pool.store().join("scratch")).unwrap().count(),
        0
    );
}

#[test]
fn error_after_rename_reports_visible_commit_and_retry_keeps_winner() {
    let f = Fixture::new();
    let pool = f.pool();
    let t = task(&pool);
    let v = verified(&t, b"first proof");
    COMMIT_FAULT.with(|fault| fault.set(2));
    match t.publish(v) {
        Err(Error::CommitUncertain { published, .. }) => {
            assert_eq!(fs::read(published.file()).unwrap(), b"first proof");
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
    let second = t.publish(verified(&t, b"second proof")).unwrap();
    assert!(matches!(second, PublishOutcome::AlreadyWon(_)));
    assert_eq!(fs::read(second.published().file()).unwrap(), b"first proof");
}

mod filesystem;
mod recovery;
