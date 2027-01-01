use super::*;
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::symlink;

struct Project {
    dir: tempfile::TempDir,
    root: PathBuf,
    config: Value,
}

impl Project {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir(&root).unwrap();
        let bin = dir.path().join("tool bin");
        fs::create_dir(&bin).unwrap();
        fs::create_dir(root.join("Proofs")).unwrap();
        for module in ["Challenge", "Solution"] {
            fs::write(
                root.join(format!("Proofs/{module}.lean")),
                "theorem goal : True := trivial\n",
            )
            .unwrap();
        }
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/verifier_tools.sh");
        symlink(&fixture, bin.join("elan")).unwrap();
        symlink(&fixture, bin.join("lean")).unwrap();
        for program in ["lake", "leanexport", "leanchecker"] {
            fs::write(bin.join(program), "").unwrap();
        }
        fs::write(bin.join("version"), "Lean (version 4.35.0, fixture)\n").unwrap();
        fs::write(root.join("lean-toolchain"), "  leanprover/lean4:v4.35.0\n").unwrap();
        fs::write(root.join("lake-manifest.json"), "{}").unwrap();
        let config = json!({"challenge_module":"Proofs.Challenge", "solution_module":"Proofs.Solution",
            "theorem_names":["Math.α"], "definition_names":["Math.seed"], "permitted_axioms":["Quot.sound"],
            "external_kernels":{"extra":["kernel","option"]}});
        let project = Self { dir, root, config };
        project.save();
        project
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn save(&self) {
        fs::write(
            self.root().join("config.json"),
            serde_json::to_vec_pretty(&self.config).unwrap(),
        )
        .unwrap();
    }

    fn verifier(&self) -> anyhow::Result<LeanVerifier> {
        LeanVerifier::from_template_with_elan(self.root(), &self.dir.path().join("tool bin/elan"))
    }
}

#[test]
fn the_manifest_compiler_and_config_define_the_policy_and_selected_reference_exports() {
    let mut project = Project::new();
    let first = project.verifier().unwrap();
    assert_eq!(
        fs::read_to_string(project.root().join("resolved-toolchain")).unwrap(),
        "leanprover/lean4:v4.35.0\n"
    );
    assert_eq!(first.challenge_path(), "Proofs/Challenge.lean");
    assert_eq!(first.lake, project.dir.path().join("tool bin/lake"));
    assert!(!first.separate_reference);
    for name in ["Math.α", "Math.seed", "Quot.sound", "Quot.lift", "Nat.add"] {
        assert!(first.reference_names.iter().any(|n| n == name), "{name}");
    }
    fs::write(
        project.root().join("config.json"),
        project.config.to_string(),
    )
    .unwrap();
    assert_eq!(first.policy_id(), project.verifier().unwrap().policy_id());
    project.config["permitted_axioms"] = json!([]);
    project.save();
    fs::write(
        project.root().join("proof-files.json"),
        r#"["Proofs/Solution.lean"]"#,
    )
    .unwrap();
    let multi = project.verifier().unwrap();
    assert!(multi.separate_reference);
    assert_ne!(first.policy_id(), multi.policy_id());
    assert!(!multi.reference_names.iter().any(|n| n.starts_with("Quot")));
    fs::write(
        project.dir.path().join("tool bin/version"),
        "Lean (version 4.36.0-rc2, fixture)",
    )
    .unwrap();
    assert_ne!(multi.policy_id(), project.verifier().unwrap().policy_id());
}

#[test]
fn invalid_compiler_or_missing_tools_stop_verifier_preparation() {
    for (path, contents, reason) in [
        ("project/lean-toolchain", Some("  "), "empty lean-toolchain"),
        ("project/lake-manifest.json", None, "missing lake-manifest"),
        (
            "project/resolve-error",
            Some("toolchain unavailable"),
            "toolchain unavailable",
        ),
        (
            "tool bin/version",
            Some("Lean (version 4.34.0, fixture)"),
            "requires Lean 4.35",
        ),
        ("tool bin/version-error", Some(""), "requires Lean 4.35"),
        ("tool bin/leanexport", None, "lacks bundled leanexport"),
        ("tool bin/leanchecker", None, "lacks bundled leanchecker"),
    ] {
        let project = Project::new();
        let file = project.dir.path().join(path);
        if let Some(text) = contents {
            fs::write(file, text).unwrap();
        } else {
            fs::remove_file(file).unwrap();
        }
        let error = project.verifier().err().expect("fixture should be refused");
        assert!(error.to_string().contains(reason), "{path}: {error:#}");
    }
}

#[test]
fn invalid_declarations_modules_and_kernel_configurations_fail_before_compiler_resolution() {
    for (field, value, reason) in [
        (
            "theorem_names",
            json!([]),
            "at least one theorem or definition",
        ),
        ("definition_names", json!([" "]), "empty declaration name"),
        ("permitted_axioms", json!([""]), "empty declaration name"),
        ("challenge_module", json!("Proofs.Solution"), "must differ"),
        (
            "solution_module",
            json!("Proofs..Solution"),
            "invalid module path",
        ),
        (
            "challenge_module",
            json!("Proofs/Challenge"),
            "invalid module path",
        ),
        ("solution_module", json!("Missing"), "missing module"),
        (
            "external_kernels",
            json!({"k":[]}),
            "kernel command must not be empty",
        ),
        (
            "external_kernels",
            json!({"k":[""]}),
            "kernel command must not be empty",
        ),
        (
            "unknown_option",
            json!(true),
            "invalid verification config.json",
        ),
    ] {
        let mut p = Project::new();
        p.config["definition_names"] = json!([]);
        p.config[field] = value;
        p.save();
        let error = p.verifier().err().unwrap();
        assert!(error.to_string().contains(reason), "{field}: {error:#}");
        assert!(!p.root().join("resolved-toolchain").exists());
    }
}

#[test]
fn preparing_a_refutation_changes_only_the_generated_project_and_declared_target() {
    let p = Project::new();
    fs::create_dir(p.root().join(".beam")).unwrap();
    fs::write(p.root().join(".beam/session"), "private session").unwrap();
    let original = fs::read(p.root().join("config.json")).unwrap();
    let scratch = refutation_template(p.root(), None).unwrap();
    let root = scratch.path().join("project");
    let read = |file: &str| fs::read_to_string(root.join(file)).unwrap();
    let config: Value = serde_json::from_str(&read("config.json")).unwrap();
    assert_eq!(
        config["theorem_names"],
        json!(["EurekaRefutation.refutation"])
    );
    assert_eq!(config["definition_names"], json!([]));
    assert_eq!(config["external_kernels"], p.config["external_kernels"]);
    assert_eq!(config["permitted_axioms"], p.config["permitted_axioms"]);
    let targets: Value = serde_json::from_str(&read("proof-files.json")).unwrap();
    assert_eq!(targets, json!(["Proofs/EurekaRefutationSolution.lean"]));
    let source = read("Proofs/EurekaRefutationChallenge.lean");
    assert_eq!(source, read("Proofs/EurekaRefutationSolution.lean"));
    assert!(
        source.contains("import «Proofs».«Challenge»")
            && source.contains("¬ (type_of% @_root_.«Math».«α»)")
    );
    assert!(!root.join(".beam").exists());
    assert_eq!(original, fs::read(p.root().join("config.json")).unwrap());
    assert!(
        !p.root()
            .join("Proofs/EurekaRefutationSolution.lean")
            .exists()
    );
}

#[test]
fn a_refutation_rechecks_imported_theorems_but_cannot_negate_them() {
    let mut p = Project::new();
    p.config["theorem_names"] = json!(["Math.α", "support"]);
    p.save();
    crate::proof_files::Manifest::WithImports {
        files: vec!["Proofs/Solution.lean".into()],
        contracts: vec!["Proofs/Support.lean".into()],
        imported_theorems: vec!["support".into()],
    }
    .write(p.root())
    .unwrap();
    assert!(refutation_template(p.root(), Some("support")).is_err());
    let scratch = refutation_template(p.root(), None).unwrap();
    let root = scratch.path().join("project");
    let config: Value =
        serde_json::from_slice(&fs::read(root.join("config.json")).unwrap()).unwrap();
    assert_eq!(
        config["theorem_names"],
        json!(["EurekaRefutation.refutation", "support"])
    );
    let challenge = fs::read_to_string(root.join("Proofs/EurekaRefutationChallenge.lean")).unwrap();
    assert!(challenge.contains("¬ (type_of% @_root_.«Math».«α»)"));
}

#[test]
fn refutations_require_one_unambiguous_theorem_and_preserve_existing_modules() {
    let mut p = Project::new();
    p.config["theorem_names"] = json!(["one", "two"]);
    p.save();
    assert!(
        refutation_template(p.root(), None)
            .unwrap_err()
            .to_string()
            .contains("select one")
    );
    assert!(
        refutation_template(p.root(), Some("absent"))
            .unwrap_err()
            .to_string()
            .contains("unknown configured theorem")
    );
    let scratch = refutation_template(p.root(), Some("two")).unwrap();
    let source = fs::read_to_string(
        scratch
            .path()
            .join("project/Proofs/EurekaRefutationSolution.lean"),
    )
    .unwrap();
    assert!(source.contains("@_root_.«two»") && !source.contains("@_root_.«one»"));
    let existing = p.root().join("Proofs/EurekaRefutationSolution.lean");
    fs::write(&existing, "existing theorem").unwrap();
    assert!(
        refutation_template(p.root(), Some("two"))
            .unwrap_err()
            .to_string()
            .contains("module collision")
    );
    assert_eq!(fs::read_to_string(existing).unwrap(), "existing theorem");
    for name in ["two..parts", "unbalanced«quote", "two\nlines"] {
        p.config["theorem_names"] = json!([name]);
        p.save();
        let error = refutation_template(p.root(), None).unwrap_err();
        assert!(
            error.to_string().contains("unsupported quoted Lean name"),
            "{error:#}"
        );
    }
}

fn process_verifier(p: &Project) -> LeanVerifier {
    let bin = p.dir.path().join("tool bin");
    let mut v = p.verifier().unwrap();
    v.systemd_run = bin.join("systemd-run");
    symlink(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/verifier_process.py"),
        &v.systemd_run,
    )
    .unwrap();
    v.timeout = Duration::from_secs(33);
    v
}

fn process_fixture(
    p: &Project,
    multiple: bool,
    deps: bool,
) -> (std::sync::Arc<LeanVerifier>, Pool) {
    if multiple {
        fs::write(
            p.root().join("proof-files.json"),
            r#"["Proofs/Solution.lean"]"#,
        )
        .unwrap();
    }
    let mut v = process_verifier(p);
    if deps {
        let packages = p.dir.path().join("read only packages");
        fs::create_dir(&packages).unwrap();
        v.deps = Some(packages);
    }
    let v = std::sync::Arc::new(v);
    let pool = Pool::create(
        p.root(),
        p.dir.path(),
        worktrees::Options::default(),
        v.clone(),
    )
    .unwrap();
    (v, pool)
}

fn invocations(p: &Project) -> Vec<Value> {
    fs::read_to_string(p.dir.path().join("tool bin/invocations"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn failed_or_empty_exports_can_be_retried_before_parallel_leads_share_one_reference() {
    let p = Project::new();
    let (v, pool) = process_fixture(&p, true, true);
    let mode = p.dir.path().join("tool bin/mode");
    let cached = pool.store().join("challenge.ndjson");
    for (value, reason) in [
        ("build-error", "reference build unavailable"),
        ("empty", "empty"),
    ] {
        fs::write(&mode, value).unwrap();
        let err = v
            .prepare(&pool)
            .expect_err("an unusable export must not be published");
        assert!(err.to_string().contains(reason), "{err}");
        assert!(!cached.exists());
    }
    fs::write(&mode, "accept").unwrap();
    fs::create_dir(&cached).unwrap();
    let unrelated_file = cached.join("keep");
    fs::write(&unrelated_file, "keep this file").unwrap();
    assert!(v.prepare(&pool).is_err());
    assert_eq!(
        fs::read_to_string(&unrelated_file).unwrap(),
        "keep this file"
    );
    fs::remove_file(&unrelated_file).unwrap();
    fs::remove_dir(&cached).unwrap();
    fs::write(&cached, b"").unwrap(); // A pre-existing empty reference must also be rebuilt.
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            start.wait();
            v.prepare(&pool).unwrap()
        });
        start.wait();
        v.prepare(&pool).unwrap();
    });
    assert_eq!(fs::read(&cached).unwrap(), b"{\"fixture\":\"reference\"}\n");
    let log = invocations(&p);
    assert_eq!(
        log.len(),
        4,
        "the two successful callers must share one export"
    );
    for entry in log {
        assert_eq!(entry["challenge"], "theorem goal : True := trivial\n");
        let args = entry["args"].as_array().unwrap();
        assert!(args.contains(&json!("--property=RuntimeMaxSec=33")));
        assert!(args.contains(&json!("Math.α")) && args.contains(&json!("Math.seed")));
        let deps = json!(v.deps.as_ref().unwrap());
        assert!(
            args.windows(2)
                .any(|a| a == [json!("--ro-bind"), deps.clone()])
        );
    }
    for entry in fs::read_dir(pool.store()).unwrap() {
        assert!(
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".reference-")
        );
    }
}

#[test]
fn multi_file_rust_pool_exports_a_reference_without_a_proof_manifest() {
    let p = Project::new();
    let helper = worktrees::RelPath::new("Proofs/Helper.lean").unwrap();
    fs::write(
        p.root().join(helper.as_str()),
        "theorem helper : True := trivial\n",
    )
    .unwrap();
    let v = std::sync::Arc::new(process_verifier(&p));
    assert!(!v.separate_reference);
    fs::write(p.dir.path().join("tool bin/mode"), "accept").unwrap();
    let pool = Pool::create(
        p.root(),
        p.dir.path(),
        worktrees::Options {
            additional_targets: [helper].into(),
            ..Default::default()
        },
        v,
    )
    .unwrap();
    let task = pool
        .task(worktrees::RelPath::new("Proofs/Solution.lean").unwrap())
        .unwrap();
    let verdict = task
        .attempt("two files")
        .unwrap()
        .freeze()
        .unwrap()
        .verify()
        .unwrap();
    assert_eq!(verdict.report(), "Your solution is okay!");
    let log = invocations(&p);
    assert_eq!(log.len(), 2);
    assert_eq!(log[0]["challenge"], "theorem goal : True := trivial\n");
    let reference = pool.store().join("challenge.ndjson");
    assert_eq!(
        fs::read(&reference).unwrap(),
        b"{\"fixture\":\"reference\"}\n"
    );
    let args = log[1]["args"].as_array().unwrap();
    assert!(
        args.windows(2)
            .any(|a| a == [json!("--challenge-from-export"), json!(reference)])
    );
}

#[test]
fn a_swarm_proof_with_a_partial_helper_is_rejected_before_the_comparator_runs() {
    use worktrees::{Error, RelPath};
    let p = Project::new();
    let mut v = process_verifier(&p);
    v.for_release = true;
    fs::write(p.dir.path().join("tool bin/mode"), "accept").unwrap();
    let options = worktrees::Options::default();
    let pool = Pool::create(p.root(), p.dir.path(), options, std::sync::Arc::new(v)).unwrap();
    let task = pool
        .task(RelPath::new("Proofs/Solution.lean").unwrap())
        .unwrap();
    let proof = "theorem goal : True := trivial\n";
    let verify = |name: &str, text: &str| {
        let mut attempt = task.attempt(name).unwrap();
        attempt.write(text.as_bytes()).unwrap();
        attempt.freeze().unwrap().verify()
    };
    let helper = "partial def search (n : Nat) : Nat := search (n + 1)";
    let Err(Error::Rejected(report)) = verify("helper", &format!("{proof}\n{helper}\n")) else {
        panic!("expected a rejection")
    };
    assert!(report.starts_with(&format!("Proofs/Solution.lean:3: `{helper}`")));
    assert!(!p.dir.path().join("tool bin/invocations").exists());
    assert!(verify("clean", proof).is_ok());
}

#[test]
fn frozen_sources_and_the_trusted_reference_reach_the_comparator_as_separate_inputs() {
    use worktrees::{Error, RelPath};
    for (multiple, with_deps) in [(false, false), (true, false), (true, true)] {
        let p = Project::new();
        let (v, pool) = process_fixture(&p, multiple, with_deps);
        let mode = p.dir.path().join("tool bin/mode");
        fs::write(&mode, "accept").unwrap();
        v.prepare(&pool).unwrap();
        let task = pool
            .task(RelPath::new("Proofs/Solution.lean").unwrap())
            .unwrap();
        let mut attempt = task.attempt("one").unwrap();
        attempt
            .write(b"theorem candidate : True := trivial\n")
            .unwrap();
        let frozen = attempt.freeze().unwrap();
        let ok = frozen.clone().verify().unwrap();
        assert_eq!(ok.report(), "Your solution is okay!");
        fs::write(&mode, "reject").unwrap();
        assert!(matches!(frozen.clone().verify(), Err(Error::Rejected(_))));
        fs::write(&mode, "unavailable").unwrap();
        assert!(matches!(frozen.verify(), Err(Error::VerifierFailed(_))));
        let log = invocations(&p);
        let checks: Vec<_> = log
            .iter()
            .filter(|e| e.get("candidate").is_some())
            .collect();
        assert_eq!(checks.len(), 3);
        assert_eq!(log.len(), if multiple { 4 } else { 3 });
        if multiple {
            let export = &log[0];
            assert_eq!(export["challenge"], "theorem goal : True := trivial\n");
            let args = export["args"].as_array().unwrap();
            assert_eq!(
                args.windows(3).any(|a| {
                    a[0] == "--ro-bind"
                        && a[2]
                            .as_str()
                            .is_some_and(|p| p.ends_with("/.lake/packages"))
                }),
                with_deps
            );
        }
        for checked in checks {
            assert_eq!(
                checked["candidate"],
                "theorem candidate : True := trivial\n"
            );
            let args = checked["args"].as_array().unwrap();
            assert!(
                args.windows(3)
                    .any(|a| a == [json!("comparator"), json!("--config"), json!("config.json")])
            );
            let reference = json!(pool.store().join("challenge.ndjson"));
            assert_eq!(
                args.windows(2)
                    .any(|a| a == [json!("--challenge-from-export"), reference.clone()]),
                multiple
            );
        }
    }
}

#[test]
fn bounded_verifier_reports_preserve_the_verdict_and_complete_unicode_characters() {
    assert_eq!(tail("  accepted \n", 20), "accepted");
    let report = "trace 🧮\nrejected";
    let suffix = "🧮\nrejected";
    for skipped_bytes in 1..4 {
        assert_eq!(tail(report, suffix.len() - skipped_bytes), "rejected");
    }
    assert_eq!(tail(report, suffix.len()), suffix);
    assert_eq!(tail(report, 0), "");
}

#[test]
fn invalid_template_files_stop_public_setup_and_leave_the_original_project_intact() {
    let p = Project::new();
    fs::write(p.root().join("lean-toolchain"), " ").unwrap();
    let error = LeanVerifier::from_template(p.root()).err().unwrap();
    assert_eq!(error.to_string(), "empty lean-toolchain");
    fs::create_dir(p.root().join("proof-files.json")).unwrap();
    let error = refutation_template(p.root(), None).unwrap_err();
    assert!(error.to_string().contains("proof-files.json"));
    assert!(p.root().join("proof-files.json").is_dir());
    assert!(
        !p.root()
            .join("Proofs/EurekaRefutationChallenge.lean")
            .exists()
    );
}
