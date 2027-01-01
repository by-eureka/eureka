use super::*;
use serde_json::json;
use std::{fs, os::unix::fs::symlink};
use tempfile::{TempDir, tempdir};

fn manifest(root: &Path, packages: serde_json::Value) {
    fs::write(
        root.join("lake-manifest.json"),
        json!({"packages": packages}).to_string(),
    )
    .unwrap();
}

fn git(root: &Path, args: &[&str]) -> String {
    let result = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

fn checkout(root: &Path) -> String {
    fs::create_dir_all(root).unwrap();
    git(root, &["init", "-q"]);
    git(
        root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "fixture",
        ],
    );
    git(root, &["rev-parse", "HEAD"])
}

#[test]
fn prepared_git_and_local_packages_match_the_manifest() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let packages = root.join("dependencies");
    let head = checkout(&packages.join("Mathlib"));
    fs::create_dir(packages.join("Local")).unwrap();
    let entries = |revision: &str| json!([{"name":"Local","type":"path"}, {"name":"Mathlib","type":"git","rev":revision}]);
    manifest(root, entries(&head));
    validate_packages(root, &packages).unwrap();
    git(
        &packages.join("Mathlib"),
        &[
            "worktree",
            "add",
            "--detach",
            packages.join("Linked").to_str().unwrap(),
            "HEAD",
        ],
    );
    manifest(root, json!([{"name":"Linked","type":"git","rev":head}]));
    validate_packages(root, &packages).unwrap();
    manifest(root, entries("different-revision"));
    assert!(
        validate_packages(root, &packages)
            .unwrap_err()
            .to_string()
            .contains("Mathlib does not match")
    );
}

#[test]
fn lake_requires_the_exact_origin_even_when_the_revision_matches() {
    let root = tempdir().unwrap();
    let package = root.path().join("Mathlib");
    let head = checkout(&package);
    let url = "https://example.invalid/mathlib";
    manifest(
        root.path(),
        json!([{"name":"Mathlib","type":"git","rev":head,"url":url}]),
    );
    let check = || validate_packages(root.path(), root.path());
    assert!(check().is_err());
    let other = format!("{url}.git");
    git(&package, &["remote", "add", "origin", &other]);
    let error = check().unwrap_err().to_string();
    assert!(error.contains("Mathlib") && error.contains("origin"));
    assert!(!error.contains(url));
    assert_eq!(git(&package, &["remote", "get-url", "origin"]), other);
    git(&package, &["remote", "set-url", "origin", url]);
    check().unwrap();
}

#[test]
fn a_prepared_package_must_have_its_own_checkout() {
    let tmp = tempdir().unwrap();
    let head = checkout(tmp.path());
    let packages = tmp.path().join("dependencies");
    fs::create_dir_all(packages.join("Mathlib")).unwrap();
    manifest(
        tmp.path(),
        json!([{"name":"Mathlib","type":"git","rev":head}]),
    );
    assert!(
        validate_packages(tmp.path(), &packages).is_err(),
        "an enclosing checkout cannot satisfy the package pin"
    );
}

#[test]
fn invalid_manifests_identify_the_unusable_entry_before_launch() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    assert!(validate_packages(root, root).is_err());
    fs::write(root.join("lake-manifest.json"), "{").unwrap();
    assert!(validate_packages(root, root).is_err());
    fs::create_dir(root.join("Beam")).unwrap();
    for (packages, message) in [
        (json!({}), "must be an array"),
        (json!([{}]), "without a name"),
        (json!([{"name":""}]), "invalid package name"),
        (json!([{"name":"."}]), "invalid package name"),
        (json!([{"name":".."}]), "invalid package name"),
        (json!([{"name":"a/b"}]), "invalid package name"),
        (json!([{"name":"a\\b"}]), "invalid package name"),
        (json!([{"name":"Absent"}]), "Absent is missing"),
        (json!([{"name":"Beam","type":"git"}]), "without a revision"),
    ] {
        manifest(root, packages);
        assert!(
            validate_packages(root, root)
                .unwrap_err()
                .to_string()
                .contains(message),
            "{message}"
        );
    }
    manifest(root, json!([]));
    validate_packages(root, root).unwrap();
}

struct ImageTools(TempDir);

impl ImageTools {
    fn new() -> Self {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let executable =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/image_probe.sh");
        for tool in ["docker", "elan"] {
            symlink(&executable, root.join(tool)).unwrap();
        }
        fs::write(root.join("lean-toolchain"), "leanprover/lean4:v4.35.0\n").unwrap();
        fs::write(
            root.join("docker.image.out"),
            format!("sha256:{}\n", "9".repeat(64)),
        )
        .unwrap();
        for file in ["elan.run.out", "docker.run.out"] {
            fs::write(root.join(file), format!("{}\n", "a".repeat(40))).unwrap();
        }
        Self(tmp)
    }

    async fn validate(&self) -> Result<String> {
        let root = self.0.path();
        validate_image_with(
            "runtime:dev",
            root,
            &root.join("docker"),
            &root.join("elan"),
        )
        .await
    }
}

#[tokio::test]
async fn compiler_probe_uses_the_inspected_image_and_the_templates_own_lean() {
    let tools = ImageTools::new();
    let root = tools.0.path();
    let image = tools.validate().await.unwrap();
    assert_eq!(image, format!("sha256:{}", "9".repeat(64)));
    let args = |file: &str| {
        fs::read_to_string(root.join(file))
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        args("docker.image.args"),
        ["image", "inspect", "--format={{.Id}}", "runtime:dev"]
    );
    assert_eq!(
        args("elan.run.args"),
        ["run", "leanprover/lean4:v4.35.0", "lean", "--githash"]
    );
    assert_eq!(
        args("docker.run.args"),
        [
            "run",
            "--rm",
            "--network",
            "none",
            "--read-only",
            "--cap-drop",
            "ALL",
            "--security-opt",
            "no-new-privileges",
            "--entrypoint",
            "/opt/lean/bin/lean",
            &image,
            "--githash"
        ]
    );
}

#[tokio::test]
async fn missing_or_mismatched_compilers_fail_before_the_agent_starts() {
    for (file, message) in [
        ("docker.image.fail", "cannot inspect runtime image"),
        ("elan.run.fail", "cannot read verifier"),
        ("docker.run.fail", "runtime image compiler differs"),
        ("docker.run.out", "runtime image compiler differs"),
    ] {
        let tools = ImageTools::new();
        fs::write(tools.0.path().join(file), "other-revision").unwrap();
        let error = tools.validate().await.unwrap_err();
        assert!(error.to_string().contains(message), "{file}: {error:#}");
    }
    let tools = ImageTools::new();
    fs::remove_file(tools.0.path().join("lean-toolchain")).unwrap();
    assert!(tools.validate().await.is_err());
    assert!(!tools.0.path().join("elan.run.args").exists());
}

#[tokio::test]
async fn empty_image_identity_stops_before_probing_the_compiler() {
    let tools = ImageTools::new();
    fs::write(tools.0.path().join("docker.image.out"), "\n").unwrap();
    assert!(tools.validate().await.is_err(), "empty Docker image ID");
    assert!(!tools.0.path().join("elan.run.args").exists());
}

#[tokio::test]
async fn empty_compiler_identities_do_not_match() {
    let tools = ImageTools::new();
    for file in ["elan.run.out", "docker.run.out"] {
        fs::write(tools.0.path().join(file), "\n").unwrap();
    }
    assert!(
        tools.validate().await.is_err(),
        "a blank compiler identity cannot qualify an image"
    );
    assert!(!tools.0.path().join("docker.run.args").exists());
}

#[test]
fn runtime_environment_points_beam_at_the_attempt_workspace_and_image_sdk() {
    let vars = env()
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(vars["BEAM_SESSION_ROOT"], "/work/.beam");
    assert_eq!(vars["ELAN_HOME"], "/opt/elan");
    assert_eq!(vars["PATH"].split(':').next(), Some("/opt/lean/bin"));
    assert_eq!(vars.len(), 3);
}

#[tokio::test]
async fn missing_image_name_fails_at_the_public_entry_point() {
    let root = tempdir().unwrap();
    let err = validate_image("  ", root.path()).await.unwrap_err();
    assert_eq!(err.to_string(), "missing runtime image name");
}

#[tokio::test]
async fn an_unavailable_cli_or_malformed_inspection_result_stops_the_probe() {
    for tool in ["docker", "elan"] {
        let tools = ImageTools::new();
        fs::remove_file(tools.0.path().join(tool)).unwrap();
        assert!(tools.validate().await.is_err());
        assert!(!tools.0.path().join("docker.run.args").exists());
    }
    let tools = ImageTools::new();
    fs::write(tools.0.path().join("docker.image.out"), [0xff]).unwrap();
    assert!(tools.validate().await.is_err());
    assert!(!tools.0.path().join("elan.run.args").exists());
}

#[tokio::test]
async fn controller_tools_pin_the_client_and_reject_external_or_missing_networks() {
    let tools = ImageTools::new();
    let root = tools.0.path();
    let docker = root.join("docker");
    let inspect = || controller_tools("client", "agents", &docker);
    fs::write(root.join("docker.network.out"), "internal-id\n").unwrap();
    let (image, network) = inspect().await.unwrap();
    assert_eq!(image, format!("sha256:{}", "9".repeat(64)));
    assert_eq!(network, "internal-id");
    let args = fs::read_to_string(root.join("docker.network.args")).unwrap();
    assert_eq!(
        args.lines().collect::<Vec<_>>(),
        [
            "network",
            "inspect",
            "--format={{if .Internal}}{{.Id}}{{end}}",
            "--",
            "agents"
        ]
    );
    for value in ["\n", ""] {
        fs::write(root.join("docker.network.out"), value).unwrap();
        assert!(
            inspect()
                .await
                .unwrap_err()
                .to_string()
                .contains("internal Docker network")
        );
    }
    fs::write(root.join("docker.network.fail"), "").unwrap();
    assert!(inspect().await.is_err());
    for name in ["docker.image.out", "docker.image.fail"] {
        fs::write(root.join(name), "").unwrap();
        assert!(
            inspect()
                .await
                .unwrap_err()
                .to_string()
                .contains("tools image")
        );
    }
}
