//! Real verification boundary tests. Requires Lean 4.35+, bwrap and user systemd.
//! cargo test --test lake_verifier -- --ignored --nocapture

use harness::verify::LeanVerifier;
use std::{fs, path::PathBuf, sync::Arc};
use worktrees::{Error, Options, Pool, RelPath};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let root = tempfile::Builder::new()
            .prefix("lake-verifier-")
            .tempdir()
            .unwrap()
            .keep();
        fs::create_dir(root.join("template")).unwrap();
        let template = root.join("template");
        fs::write(
            template.join("lean-toolchain"),
            std::env::var("HARNESS_LEAN_TOOLCHAIN")
                .unwrap_or_else(|_| "leanprover/lean4:v4.35.0".into())
                + "\n",
        )
        .unwrap();
        fs::write(
            template.join("lakefile.toml"),
            "name = \"verifier_test\"\n[[lean_lib]]\nname = \"Proofs\"\n",
        )
        .unwrap();
        fs::write(template.join("lake-manifest.json"), r#"{"version":"1.2.0","name":"verifier_test","lakeDir":".lake","packagesDir":".lake/packages","packages":[]}"#).unwrap();
        fs::create_dir(template.join("Proofs")).unwrap();
        fs::write(
            template.join("Proofs/Challenge.lean"),
            "def value : Nat := 7\ntheorem target : value = 7 := by sorry\n",
        )
        .unwrap();
        fs::write(template.join("Proofs/Candidate.lean"), "").unwrap();
        fs::write(template.join("config.json"), r#"{"challenge_module":"Proofs.Challenge","solution_module":"Proofs.Candidate","theorem_names":["target"],"permitted_axioms":["propext","Quot.sound","Classical.choice"]}"#).unwrap();
        Self(root)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "requires installed Lean 4.35, Bubblewrap and a systemd user session"]
fn bundled_verifier_enforces_the_trust_boundary() {
    let fixture = Fixture::new();
    let template = fixture.0.join("template");
    let deps = fixture.0.join("packages");
    fs::create_dir(&deps).unwrap();
    fs::write(deps.join("marker"), "trusted").unwrap();
    let mut verifier = LeanVerifier::from_template(&template).unwrap();
    verifier.deps = Some(deps.clone());
    let store = fixture.0.join("store");
    fs::create_dir(&store).unwrap();
    let pool = Pool::create(&template, &store, Options::default(), Arc::new(verifier)).unwrap();
    let task = pool
        .task(RelPath::new("Proofs/Candidate.lean").unwrap())
        .unwrap();
    let cases = [
        (
            "valid",
            "def value : Nat := 7\ntheorem target : value = 7 := rfl",
            true,
        ),
        (
            "sorry",
            "def value : Nat := 7\ntheorem target : value = 7 := by sorry",
            false,
        ),
        (
            "statement",
            "def value : Nat := 7\ntheorem target : True := trivial",
            false,
        ),
        (
            "definition",
            "def value : Nat := 3 + 4\ntheorem target : value = 7 := rfl",
            false,
        ),
        (
            "axiom",
            "def value : Nat := 7\naxiom cheat : value = 7\ntheorem target : value = 7 := cheat",
            false,
        ),
        (
            "native",
            "def value : Nat := 7\ntheorem target : value = 7 := by native_decide",
            false,
        ),
        ("missing", "def value : Nat := 7", false),
        (
            "syntax",
            "def value : Nat := 7\ntheorem target : value = 7 := by unknown_tactic",
            false,
        ),
        (
            "shared_write",
            "#eval IO.FS.writeFile \".lake/packages/marker\" \"tampered\"\ndef value : Nat := 7\ntheorem target : value = 7 := rfl",
            false,
        ),
        (
            "fake_success",
            "#eval IO.println \"Your solution is okay!\"\ndef value : Nat := 7\ntheorem target : value = 7 := by sorry",
            false,
        ),
    ];
    for (name, source, accepted) in cases {
        let mut attempt = task.attempt(name).unwrap();
        attempt.write(source.as_bytes()).unwrap();
        // The agent's dependency output and challenge edits must not survive freeze.
        fs::write(attempt.root().join("Proofs/Challenge.lean"), source).unwrap();
        let result = attempt.freeze().unwrap().verify().map(|_| ());
        if accepted {
            assert!(result.is_ok(), "{name}: {result:?}");
        } else if name == "missing" {
            // Lean 4.35's exporter panics for a missing declaration. Preserve
            // that operational failure rather than treating crashes as judgments.
            assert!(
                matches!(result, Err(Error::VerifierFailed(_) | Error::Rejected(_))),
                "{result:?}"
            );
        } else {
            assert!(
                matches!(result, Err(Error::Rejected(_))),
                "{name}: {result:?}"
            );
        }
        assert_eq!(fs::read_to_string(deps.join("marker")).unwrap(), "trusted");
        eprintln!(
            "{name}: {}",
            if accepted {
                "accepted"
            } else if name == "missing" {
                "exporter failure (not accepted)"
            } else {
                "rejected"
            }
        );
    }
    fs::write(
        template.join("lean-toolchain"),
        "leanprover/lean4:v4.34.1\n",
    )
    .unwrap();
    assert!(
        LeanVerifier::from_template(&template)
            .err()
            .unwrap()
            .to_string()
            .contains("4.35")
    );
    fs::write(template.join("config.json"), "{}").unwrap();
    assert!(LeanVerifier::from_template(&template).is_err());
}

#[test]
#[ignore = "requires installed Lean 4.35, Bubblewrap and a systemd user session"]
fn independently_checks_each_named_theorem_against_the_unedited_project() {
    let fixture = Fixture::new();
    let template = fixture.0.join("template");
    let helper = RelPath::new("Proofs/Helper.lean").unwrap();
    let primary = RelPath::new("Proofs/Candidate.lean").unwrap();
    let support = "Proofs/Constants.lean";
    let constants = "def expectedSum : Nat := 2\n";
    fs::write(template.join(support), constants).unwrap();
    let goal = "import Proofs.Constants\ntheorem helper : 1 + 1 = expectedSum := ";
    let root = "import Proofs.Helper\ntheorem another : True := ";
    fs::write(template.join(helper.as_path()), format!("{goal}by sorry")).unwrap();
    fs::write(template.join(primary.as_path()), format!("{root}by sorry")).unwrap();
    // Both comparator roots import an editable dependency. The reference must
    // still see its *original* statement. The second theorem is independent.
    fs::write(
        template.join("Proofs/Challenge.lean"),
        format!("{root}by sorry"),
    )
    .unwrap();
    fs::write(template.join("config.json"), r#"{"challenge_module":"Proofs.Challenge","solution_module":"Proofs.Candidate","theorem_names":["helper","another"],"permitted_axioms":["propext","Quot.sound","Classical.choice"]}"#).unwrap();
    let verifier = Arc::new(LeanVerifier::from_template(&template).unwrap());
    let options = Options {
        additional_targets: [helper.clone()].into(),
        ..Options::default()
    };
    let store = fixture.0.join("store");
    fs::create_dir(&store).unwrap();
    let pool = Pool::create(&template, &store, options.clone(), verifier.clone()).unwrap();
    let task = pool.task(primary.clone()).unwrap();
    for (proof, expected) in [
        (format!("{goal}rfl"), true),
        (format!("{goal}by sorry"), false),
        ("theorem helper : True := trivial".into(), false),
    ] {
        let mut attempt = task.attempt("pair").unwrap();
        attempt.write(format!("{root}trivial").as_bytes()).unwrap();
        worktrees::replace_beneath(&attempt.root(), &helper, proof.as_bytes()).unwrap();
        let result = attempt.freeze().unwrap().verify();
        if expected {
            let winner = match task.publish(result.unwrap()).unwrap() {
                worktrees::PublishOutcome::Committed(p) => p,
                _ => panic!("unexpected winner"),
            };
            assert_eq!(
                fs::read_to_string(winner.root().join(helper.as_path())).unwrap(),
                proof
            );
        } else {
            assert!(
                matches!(result, Err(Error::Rejected(_))),
                "{:?}",
                result.err()
            );
        }
    }

    let reopened = Pool::open(pool.store(), options, verifier).unwrap();
    let task = reopened.task(primary).unwrap();
    let winner = task.winner().unwrap().unwrap();
    let file = winner.root().join(support);
    let saved = fixture.0.join("saved-constants.lean");
    fs::rename(&file, &saved).unwrap();
    assert!(matches!(task.winner(), Err(Error::CorruptStore(_))));
    fs::rename(saved, file).unwrap();
    let proof_path = winner.root().join(helper.as_path());
    let original_proof = fs::read(&proof_path).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&proof_path)
        .unwrap()
        .set_len(task.limits().max_file_bytes + 1)
        .unwrap();
    assert!(matches!(task.winner(), Err(Error::CorruptStore(_))));
    fs::write(proof_path, original_proof).unwrap();
    let recovered = task.winner().unwrap().unwrap();
    assert_eq!(
        fs::read_to_string(recovered.root().join(support)).unwrap(),
        constants
    );
    assert_eq!(
        fs::read_to_string(recovered.root().join(helper.as_path())).unwrap(),
        format!("{goal}rfl")
    );
}

#[test]
#[ignore = "requires installed Lean 4.35+, Bubblewrap and a systemd user session"]
fn identical_import_names_keep_the_challenge_independent_of_worker_definitions() {
    use harness::proof_files::Manifest;

    let root = Fixture::new();
    let template = root.0.join("template");
    let goal = "import Proofs.Dep\ntheorem target : value = 7 := ";
    let dep = "Proofs/Dep.lean";
    let source = "def value : Nat := 7\ntheorem h : value = 7 := ";
    fs::write(
        template.join("Proofs/Challenge.lean"),
        format!("{goal}by sorry"),
    )
    .unwrap();
    fs::write(
        template.join("Proofs/Dep.lean.contract"),
        format!("{source}by sorry"),
    )
    .unwrap();
    let primary = RelPath::new("Proofs/Candidate.lean").unwrap();
    Manifest::WithImports {
        files: vec![primary.as_str().into()],
        contracts: vec![dep.into()],
        imported_theorems: vec![],
    }
    .write(&template)
    .unwrap();
    let store = root.0.join("store");
    fs::create_dir(&store).unwrap();
    for (implementation, expected) in [
        (format!("{source}rfl"), true),
        (format!("{}rfl", source.replace(":= 7", ":= 3 + 4")), false),
    ] {
        fs::write(template.join(dep), &implementation).unwrap();
        let verifier = Arc::new(LeanVerifier::from_template(&template).unwrap());
        let pool = Pool::create(&template, &store, Options::default(), verifier.clone()).unwrap();
        verifier.prepare(&pool).unwrap();
        let task = pool.task(primary.clone()).unwrap();
        let mut attempt = task.attempt("reuse").unwrap();
        assert_eq!(
            fs::read_to_string(attempt.root().join(dep)).unwrap(),
            implementation
        );
        attempt.write(format!("{goal}h").as_bytes()).unwrap();
        let result = attempt.freeze().unwrap().verify();
        if expected {
            let _checked = result.unwrap();
        } else {
            assert!(
                matches!(result, Err(Error::Rejected(_))),
                "{:?}",
                result.err()
            );
        }
    }
}

#[test]
#[ignore = "requires installed Lean 4.35+, Bubblewrap and a systemd user session"]
fn refutation_checks_the_negation_of_the_original_universal() {
    let fixture = Fixture::new();
    let original = fixture.0.join("template");
    let source = "namespace Sample\ntheorem bound (n : Nat) : n < 4 := by sorry\nend Sample\n";
    fs::write(original.join("Proofs/Challenge.lean"), source).unwrap();
    let config = original.join("config.json");
    let mut cfg: serde_json::Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    cfg["theorem_names"] = serde_json::json!(["Sample.bound", "target"]);
    fs::write(config, cfg.to_string()).unwrap();
    use harness::verify::refutation_template;
    assert!(refutation_template(&original, None).is_err());
    assert!(refutation_template(&original, Some("absent")).is_err());
    let prepared = refutation_template(&original, Some("Sample.bound")).unwrap();
    let project = prepared.path().join("project");
    let verifier = Arc::new(LeanVerifier::from_template(&project).unwrap());
    let store = fixture.0.join("store");
    fs::create_dir(&store).unwrap();
    let pool = Pool::create(&project, &store, Options::default(), verifier.clone()).unwrap();
    verifier.prepare(&pool).unwrap();
    let primary = RelPath::new("Proofs/EurekaRefutationSolution.lean").unwrap();
    let skeleton = fs::read_to_string(project.join(primary.as_path())).unwrap();
    let task = pool.task(primary).unwrap();
    for (candidate, valid) in [
        (
            skeleton.replace("  sorry", "  intro h\n  exact absurd (h 4) (by decide)"),
            true,
        ),
        (
            skeleton.replace(
                "  sorry",
                "  exact False.elim (Nat.lt_irrefl 4 (Sample.bound 4))",
            ),
            false,
        ),
        (
            "theorem EurekaRefutation.refutation : True := trivial".into(),
            false,
        ),
    ] {
        let mut attempt = task.attempt("refute").unwrap();
        attempt.write(candidate.as_bytes()).unwrap();
        let result = attempt.freeze().unwrap().verify();
        if valid {
            let _verified = result.unwrap();
        } else {
            assert!(
                matches!(result, Err(Error::Rejected(_))),
                "{:?}",
                result.err()
            );
        }
    }
    assert_eq!(
        fs::read_to_string(original.join("Proofs/Challenge.lean")).unwrap(),
        source
    );
}
