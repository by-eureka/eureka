use super::*;

#[test]
fn allocation_retries_collisions_and_keeps_existing_directories() {
    let f = Fixture::new();
    let existing = f.store.join("attempt-existing");
    fs::create_dir(&existing).unwrap();
    fs::write(existing.join("proof"), b"keep").unwrap();

    let mut ids = ["existing", "available"].into_iter();
    let created =
        OwnedDir::allocate(&f.store, "attempt", &mut || ids.next().unwrap().into()).unwrap();
    assert_eq!(created.path, f.store.join("attempt-available"));
    assert!(created.path.join("lease").is_file());
    drop(created);
    assert!(!f.store.join("attempt-available").exists());

    let mut tries = 0;
    let exhausted = OwnedDir::allocate(&f.store, "attempt", &mut || {
        tries += 1;
        "existing".into()
    });
    assert!(matches!(exhausted, Err(e) if e.kind() == io::ErrorKind::AlreadyExists));
    assert_eq!(tries, 100);
    assert_eq!(fs::read(existing.join("proof")).unwrap(), b"keep");
    assert_eq!(fs::read_dir(&f.store).unwrap().count(), 1);
}

#[test]
fn allocation_leaves_no_workdir_without_a_lease() {
    let f = Fixture::new();
    let absent = OwnedDir::create(&f.store.join("missing"), "attempt");
    assert!(matches!(absent, Err(e) if e.kind() == io::ErrorKind::NotFound));

    FILESYSTEM_FAULT
        .with(|fault| fault.set(Some((FsOperation::CreateLease, io::ErrorKind::StorageFull))));
    let failed = OwnedDir::create(&f.store, "attempt");
    assert!(matches!(failed, Err(e) if e.kind() == io::ErrorKind::StorageFull));
    assert_eq!(fs::read_dir(&f.store).unwrap().count(), 0);

    let retry = OwnedDir::create(&f.store, "attempt").unwrap();
    assert!(retry.path.join("lease").is_file());
}

#[test]
fn a_pool_leaves_no_partial_snapshot_when_writing_metadata_fails() {
    let f = Fixture::new();
    FILESYSTEM_FAULT.with(|fault| {
        fault.set(Some((
            FsOperation::WriteMetadata,
            io::ErrorKind::StorageFull,
        )))
    });
    let failed = Pool::create(&f.source, &f.store, Options::default(), Arc::new(Accept));
    assert!(matches!(failed, Err(Error::Io(e)) if e.kind() == io::ErrorKind::StorageFull));
    assert_eq!(fs::read_dir(&f.store).unwrap().count(), 0);
    assert_eq!(
        fs::read(f.source.join("Solution.lean")).unwrap(),
        b"original"
    );

    let retry = f.pool();
    assert!(Pool::open(retry.store(), Options::default(), Arc::new(Accept)).is_ok());
}

#[test]
fn pruning_retries_after_lock_and_removal_errors() {
    let f = Fixture::new();
    let pool = f.pool();
    let scratch = pool.store().join("scratch");
    let mut abandoned = OwnedDir::create(&scratch, "interrupted").unwrap();
    let path = abandoned.path.clone();
    abandoned.persist();
    drop(abandoned);

    for (operation, kind) in [
        (FsOperation::PruneLock, io::ErrorKind::Interrupted),
        (FsOperation::PruneRemove, io::ErrorKind::PermissionDenied),
    ] {
        FILESYSTEM_FAULT.with(|fault| fault.set(Some((operation, kind))));
        assert!(matches!(pool.prune_abandoned(), Err(Error::Io(e)) if e.kind() == kind));
        assert!(path.is_dir());
    }

    // A concurrent drop can finish after the reaper opened the lease.
    FILESYSTEM_FAULT
        .with(|fault| fault.set(Some((FsOperation::PruneRemove, io::ErrorKind::NotFound))));
    assert_eq!(pool.prune_abandoned().unwrap(), 0);
    assert_eq!(pool.prune_abandoned().unwrap(), 1);
    assert!(!path.exists());
}

#[test]
fn replacing_a_target_preserves_the_previous_file_on_error() {
    let f = Fixture::new();
    let target = RelPath::new("Solution.lean").unwrap();
    for (operation, kind) in [
        (FsOperation::ReplaceMetadata, io::ErrorKind::Interrupted),
        (FsOperation::ReplaceStage, io::ErrorKind::StorageFull),
        (FsOperation::ReplaceWrite, io::ErrorKind::StorageFull),
    ] {
        FILESYSTEM_FAULT.with(|fault| fault.set(Some((operation, kind))));
        assert!(
            matches!(replace_beneath(&f.source, &target, b"proof"), Err(Error::Io(e)) if e.kind() == kind)
        );
        assert_eq!(
            fs::read(f.source.join(target.as_path())).unwrap(),
            b"original"
        );
        assert_eq!(fs::read_dir(&f.source).unwrap().count(), 1);
    }

    fs::create_dir(f.source.join("Proofs")).unwrap();
    let directory = RelPath::new("Proofs").unwrap();
    assert!(
        matches!(replace_beneath(&f.source, &directory, b"proof"), Err(Error::UnsupportedEntry(path)) if path == directory.as_path())
    );
    assert!(f.source.join(directory.as_path()).is_dir());
    replace_beneath(&f.source, &target, b"proof").unwrap();
    assert_eq!(fs::read(f.source.join(target.as_path())).unwrap(), b"proof");
}

#[test]
fn a_regular_file_cannot_act_as_the_parent_of_a_proof() {
    let f = Fixture::new();
    let child = RelPath::new("Solution.lean/New.lean").unwrap();
    assert!(
        matches!(read_beneath(&f.source, &child, 100), Err(Error::Io(e)) if e.kind() == io::ErrorKind::NotADirectory)
    );
    assert!(
        matches!(replace_beneath(&f.source, &child, b"proof"), Err(Error::Io(e)) if e.kind() == io::ErrorKind::NotADirectory)
    );
    assert_eq!(
        fs::read(f.source.join("Solution.lean")).unwrap(),
        b"original"
    );
}

#[test]
fn a_stream_is_bounded_even_when_the_initial_file_size_was_smaller() {
    let mut content = &b"abcdef"[..];
    assert!(matches!(
        read_bounded(&mut content, 3),
        Err(Error::LimitExceeded("file bytes"))
    ));
    assert_eq!(
        content, b"ef",
        "only one extra byte is needed to detect overflow"
    );
    let mut exact = &b"abc"[..];
    assert_eq!(read_bounded(&mut exact, 3).unwrap(), b"abc");
}

#[test]
fn winner_lookup_reports_an_unavailable_result_directory_and_recovers() {
    let f = Fixture::new();
    let t = task(&f.pool());
    let result = t.publish(verified(&t, b"first proof")).unwrap();
    let saved = f.store.join("saved-result");
    fs::rename(&t.result_dir, &saved).unwrap();
    fs::write(&t.result_dir, b"not a directory").unwrap();
    assert!(matches!(t.winner(), Err(Error::Io(e)) if e.kind() == io::ErrorKind::NotADirectory));
    fs::remove_file(&t.result_dir).unwrap();
    fs::rename(saved, &t.result_dir).unwrap();

    FILESYSTEM_FAULT.with(|fault| {
        fault.set(Some((
            FsOperation::ReadRegular,
            io::ErrorKind::PermissionDenied,
        )))
    });
    assert!(matches!(t.winner(), Err(Error::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied));

    let retry = t.publish(verified(&t, b"other proof")).unwrap();
    assert!(matches!(retry, PublishOutcome::AlreadyWon(_)));
    assert_eq!(fs::read(retry.published().file()).unwrap(), b"first proof");
    assert_eq!(retry.published().file(), result.published().file());
}

#[test]
fn a_verified_receipt_cannot_be_published_for_another_target() {
    let f = Fixture::new();
    let pool = f.pool();
    let original = task(&pool);
    let other = pool.task(RelPath::new("Other.lean").unwrap()).unwrap();
    let error = other.publish(verified(&original, b"proof")).unwrap_err();
    assert!(matches!(error, Error::WrongTask));
    assert_eq!(
        error.to_string(),
        "verified candidate belongs to a different pool or target"
    );
    assert!(original.winner().unwrap().is_none());
    assert!(other.winner().unwrap().is_none());
}

#[test]
fn an_overlong_agent_label_leaves_no_attempt_directory() {
    let f = Fixture::new();
    let pool = f.pool();
    let task = task(&pool);
    let label = "a".repeat(MAX_REPORT);
    let overlong = format!("{label}a");
    assert!(matches!(
        task.attempt(overlong.as_str()),
        Err(Error::LimitExceeded("agent label"))
    ));
    let scratch = pool.store().join("scratch");
    assert_eq!(fs::read_dir(&scratch).unwrap().count(), 0);
    let accepted = task.attempt(label.as_str()).unwrap();
    assert!(accepted.root().is_dir());
    accepted.discard().unwrap();
    assert_eq!(fs::read_dir(scratch).unwrap().count(), 0);
}
