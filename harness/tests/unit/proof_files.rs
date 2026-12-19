use super::*;

#[test]
fn manifest_selects_existing_distinct_sources_and_protects_the_challenge() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for name in [
        "A.lean",
        "B.lean",
        "Ref.lean",
        "lakefile.lean",
        "config.json",
    ] {
        std::fs::write(root.join(name), "").unwrap();
    }
    let (legacy, others) = scope(root, None, "Ref.lean").unwrap();
    assert_eq!(legacy.as_str(), "Proofs/Solution.lean");
    assert!(others.is_empty());
    std::fs::write(root.join("proof-files.json"), r#"["B.lean","A.lean"]"#).unwrap();
    let (primary, others) = scope(root, None, "Ref.lean").unwrap();
    assert_eq!(primary.as_str(), "B.lean");
    assert_eq!(others, [RelPath::new("A.lean").unwrap()].into());
    assert!(scope(root, Some("Other.lean"), "Ref.lean").is_err());
    for other in [
        "A.lean",
        "Ref.lean",
        "lakefile.lean",
        "../B.lean",
        "Missing.lean",
        "config.json",
    ] {
        let names = [String::from("A.lean"), other.into()];
        std::fs::write(
            root.join("proof-files.json"),
            serde_json::to_vec(&names).unwrap(),
        )
        .unwrap();
        assert!(scope(root, None, "Ref.lean").is_err(), "{other}");
    }
}

#[test]
fn the_reference_restores_only_fixed_imports_and_survives_retargeting() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let solution = "Solution.lean";
    let challenge = "Challenge.lean";
    let import = "Lemma.lean";
    for file in [solution, challenge, import, "lakefile.lean", "config.json"] {
        std::fs::write(root.join(file), "original")?;
    }
    let write = |file: &str| {
        Manifest::WithImports {
            files: vec![solution.into()],
            contracts: vec![file.into()],
            imported_theorems: vec!["Lemma.parent".into()],
        }
        .write(root)
    };
    Manifest::restore_contracts(root, challenge)?;
    for invalid in [
        "../x.lean",
        "config.json",
        "lakefile.lean",
        challenge,
        solution,
        "absent.lean",
    ] {
        write(invalid)?;
        assert!(Manifest::restore_contracts(root, challenge).is_err());
    }
    write(import)?;
    let (first, extra) = scope(root, None, challenge)?;
    assert_eq!(first.as_str(), solution);
    assert!(extra.is_empty());
    assert!(Manifest::restore_contracts(root, challenge).is_err());
    std::fs::write(root.join("Lemma.lean.contract"), "contract")?;
    assert_eq!(
        Manifest::retarget(root, "Refute.lean".into())?.imported_theorems(),
        ["Lemma.parent"]
    );
    Manifest::restore_contracts(root, challenge)?;
    assert_eq!(std::fs::read_to_string(root.join(import))?, "contract");
    assert_eq!(std::fs::read_to_string(root.join(solution))?, "original");
    assert_eq!(std::fs::read_to_string(root.join(challenge))?, "original");
    Ok(())
}

struct FixtureVerifier;

impl worktrees::Verifier for FixtureVerifier {
    fn policy_id(&self) -> &str {
        "proof-file-roundtrip"
    }
    fn verify(&self, _: &worktrees::Verification<'_>) -> Result<String, worktrees::VerifyError> {
        Ok("fixture".into())
    }
}

fn task(root: &Path, names: &[&str], options: worktrees::Options) -> Task {
    let template = root.join("template");
    let store = root.join("store");
    std::fs::create_dir_all(&store).unwrap();
    for name in names {
        let file = template.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "x").unwrap();
    }
    let options = worktrees::Options {
        additional_targets: names
            .iter()
            .skip(1)
            .map(|name| RelPath::new(name).unwrap())
            .collect(),
        ..options
    };
    let pool = worktrees::Pool::create(
        &template,
        &store,
        options,
        std::sync::Arc::new(FixtureVerifier),
    )
    .unwrap();
    pool.task(RelPath::new(names[0]).unwrap()).unwrap()
}

#[test]
fn saved_files_round_trip_with_their_exact_text_and_layout() {
    let primary = "Proofs/Main.lean";
    let helper = "Proofs/Lib/Helper.lean";
    for names in [vec![primary], vec![primary, helper]] {
        let temp = tempfile::tempdir().unwrap();
        let task = task(temp.path(), &names, worktrees::Options::default());
        let attempt = task.attempt("roundtrip").unwrap();
        let mut expected = Sources::new();
        for name in &names {
            let text = format!("-- {name}\r\n-- ∀ n : ℕ, n = n");
            std::fs::write(attempt.root().join(name), &text).unwrap();
            expected.insert(RelPath::new(name).unwrap(), text);
        }
        let frozen = attempt.freeze().unwrap();
        let saved = save(&frozen, temp.path()).unwrap();
        assert_eq!(load(&task, &saved).unwrap(), expected);
        if names.len() == 1 {
            assert_eq!(saved, temp.path().join("candidate.lean"));
            assert!(saved.is_file());
        } else {
            assert_eq!(saved, temp.path().join("candidate"));
            assert!(load(&task, &saved.join(primary)).is_err());
            assert!(save(&frozen, temp.path()).is_err());
            assert_eq!(load(&task, &saved).unwrap(), expected);
            assert!(!std::fs::read_dir(temp.path()).unwrap().any(|p| {
                p.unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".candidate-")
            }));
            std::fs::remove_file(saved.join(helper)).unwrap();
            assert!(
                load(&task, &saved)
                    .unwrap_err()
                    .to_string()
                    .contains(helper)
            );
        }
        assert_eq!(frozen.verify().unwrap().report(), "fixture");
    }
}

#[test]
fn legacy_candidate_enforces_the_file_limit_and_preserves_an_empty_proof() {
    let temp = tempfile::tempdir().unwrap();
    let task = task(
        temp.path(),
        &["Main.lean"],
        worktrees::Options {
            max_file_bytes: 4,
            ..Default::default()
        },
    );
    let file = temp.path().join("previous.lean");
    for source in ["", "∀x"] {
        std::fs::write(&file, source).unwrap();
        assert_eq!(load(&task, &file).unwrap()[task.target()], source);
    }
    std::fs::write(&file, "∀xy").unwrap();
    assert!(
        load(&task, &file)
            .unwrap_err()
            .to_string()
            .contains("size limit")
    );
    std::fs::write(&file, [0xff]).unwrap();
    assert!(load(&task, &file).is_err());
}

#[test]
fn multi_file_candidate_enforces_individual_and_total_byte_budgets() {
    let temp = tempfile::tempdir().unwrap();
    let task = task(
        temp.path(),
        &["A.lean", "B.lean"],
        worktrees::Options {
            max_file_bytes: 8,
            max_source_bytes: 12,
            ..Default::default()
        },
    );
    let input = temp.path().join("saved");
    std::fs::create_dir(&input).unwrap();
    std::fs::write(input.join("A.lean"), "12345678").unwrap();
    std::fs::write(input.join("B.lean"), "∀x").unwrap();
    assert_eq!(load(&task, &input).unwrap().len(), 2);
    std::fs::write(input.join("B.lean"), "∀xy").unwrap();
    assert!(load(&task, &input).is_err());
    std::fs::write(input.join("A.lean"), "123456789").unwrap();
    std::fs::write(input.join("B.lean"), "").unwrap();
    assert!(load(&task, &input).is_err());
}

#[test]
fn malformed_and_empty_manifests_do_not_select_the_legacy_default() {
    let temp = tempfile::tempdir().unwrap();
    let manifest = temp.path().join("proof-files.json");
    for text in ["[]", "{}", "broken", "[123]"] {
        std::fs::write(&manifest, text).unwrap();
        assert!(scope(temp.path(), None, "Ref.lean").is_err());
    }
    std::fs::remove_file(&manifest).unwrap();
    std::fs::create_dir(&manifest).unwrap();
    assert!(scope(temp.path(), None, "Ref.lean").is_err());
    let error = Manifest::Files(vec!["A.lean".into()])
        .write(temp.path())
        .unwrap_err();
    assert!(error.to_string().contains("proof-files.json"));
    assert!(manifest.is_dir());
}
