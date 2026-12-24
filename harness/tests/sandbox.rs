//! Isolation properties of an attempt sandbox, asserted from inside it.
//! Requires HARNESS_IMAGE naming the built runtime image:
//!
//! HARNESS_IMAGE=eureka-lean:dev cargo test --test sandbox -- --ignored --nocapture

use harness::sandbox::{Sandbox, SandboxSpec, WORK, prune};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::process::Command;

struct Fixture {
    dir: PathBuf,
    network: String,
    image: String,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let image = std::env::var("HARNESS_IMAGE").expect("set HARNESS_IMAGE");
        let have_image = Command::new("docker")
            .args(["image", "inspect", &image])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        assert!(have_image, "runtime image {image} unavailable");
        let id = format!("sandbox-test-{tag}-{}", std::process::id());
        let dir = std::env::temp_dir().join(&id);
        std::fs::create_dir_all(dir.join("root")).unwrap();
        std::fs::create_dir_all(dir.join("packages")).unwrap();
        std::fs::write(dir.join("packages/marker"), "ro").unwrap();
        let ok = Command::new("docker")
            .args(["network", "create", "--internal", &id])
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "create test network");
        Self {
            dir,
            network: id,
            image,
        }
    }

    fn spec(&self) -> SandboxSpec {
        SandboxSpec {
            image: self.image.clone(),
            tapis: None,
            network: self.network.clone(),
            packages: self.dir.join("packages"),
            run_id: self.network.clone(),
            memory_mib: 512,
            cpus: 1.0,
            pids: 64,
            tools: None,
            env: vec![("HARNESS_TEST_VAR".into(), "visible".into())],
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // Clean up even if the test panicked before close.
        if let Ok(output) = Command::new("docker")
            .args([
                "ps",
                "-aq",
                "--filter",
                &format!("label=harness.run={}", self.network),
            ])
            .output()
        {
            let ids = String::from_utf8_lossy(&output.stdout);
            if !ids.trim().is_empty() {
                let _ = Command::new("docker")
                    .args(["rm", "-f"])
                    .args(ids.split_whitespace())
                    .output();
            }
        }
        let _ = Command::new("docker")
            .args(["network", "rm", &self.network])
            .output();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn sh(sandbox: &Sandbox, script: &str) -> (bool, String) {
    let out = sandbox
        .command("bash", &["-c", script])
        .output()
        .await
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).trim().to_owned(),
    )
}

#[tokio::test]
#[ignore = "requires Docker and HARNESS_IMAGE"]
async fn mathematical_experiments_share_only_the_call_budget() -> anyhow::Result<()> {
    use harness::agent::research::Experiments;
    use serde_json::json;
    use tokio_util::sync::CancellationToken;

    let tmp = tempfile::tempdir()?;
    let probe = Experiments::new(
        Default::default(),
        std::env::var("HARNESS_IMAGE")?,
        tmp.path().to_owned(),
        2048,
        1.,
        2.try_into()?,
    );
    let stop = CancellationToken::new();
    let check = |code: &str| probe.run(json!({"code":code}), &stop);
    assert!(check(" ").await.is_err());
    let first = check(
        r#"
#eval IO.FS.writeFile "marker" "scratch"
#eval 123 * 456
"#,
    )
    .await?;
    assert!(first.starts_with("Lean experiments remaining: 1\n"));
    assert!(
        first.contains("56088") && first.ends_with("--- exit status: 0 ---"),
        "{first}"
    );
    let second = check(
        r#"
#eval System.FilePath.pathExists "marker"
#check Nat.add_comm
#check noSuchLemma
"#,
    )
    .await?;
    assert!(second.starts_with("Lean experiments remaining: 0\n"));
    assert!(second.lines().any(|line| line == "false"), "{second}");
    assert!(
        second.contains("Nat.add_comm") && second.ends_with("--- exit status: 1 ---"),
        "{second}"
    );
    assert!(
        check("#eval 7")
            .await
            .unwrap_err()
            .to_string()
            .contains("no Lean experiments")
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires Docker and HARNESS_IMAGE"]
async fn timed_out_lean_experiment_leaves_the_same_worker_usable() -> anyhow::Result<()> {
    use harness::{
        beam::Beam,
        runtime,
        tools::{BeamTool, Ctx, LeanCheck, Role, Tool},
        trace::Trace,
    };
    use serde_json::{Value, json};
    use std::{
        fs,
        sync::{Arc, Mutex},
    };
    use worktrees::RelPath;

    let fixture = Fixture::new("probe");
    let root = fixture.dir.join("root");
    let template = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/core");
    for name in ["lean-toolchain", "lakefile.toml", "lake-manifest.json"] {
        fs::copy(template.join(name), root.join(name))?;
    }
    let source = "def answer := 37\nexample : answer = 37 := by rfl\n";
    fs::write(root.join("Main.lean"), source)?;
    let spec = SandboxSpec {
        env: runtime::env(),
        memory_mib: 2048,
        pids: 256,
        ..fixture.spec()
    };
    let sandbox = Arc::new(Sandbox::create(&spec, "test", &root).await?);
    let beam = Beam::spawn(runtime::mcp(&sandbox), WORK).await?;
    let target = RelPath::new("Main.lean")?;
    let ctx = Ctx {
        id: "probe".into(),
        role: Role::Lead,
        peer: None,
        root: root.clone(),
        target: target.clone(),
        proof_files: vec![target],
        beam: Arc::new(beam),
        sandbox: sandbox.clone(),
        trace: Arc::new(Trace::open(&fixture.dir.join("calls.jsonl"))?),
        ending: Mutex::new(None),
        artifacts: fixture.dir.clone(),
        stop: Default::default(),
    };
    let check = |args| LeanCheck.call(args, &ctx);
    let warm = check(json!({"text":"#eval answer"})).await?;
    assert!(warm.contains("37"), "{warm}");
    let slow = check(json!({"text":"#eval IO.sleep 30000","timeout_seconds":1})).await?;
    assert_eq!(
        serde_json::from_str::<Value>(&slow)?[0]["timed_out"],
        true,
        "{slow}"
    );
    assert!(!ctx.stop.is_cancelled());
    let next = check(json!({"text":"#eval answer + 5"})).await?;
    assert!(next.contains("42"), "{next}");
    let file = ctx
        .beam
        .call("lean_update", &json!({"path":"Main.lean"}))
        .await?;
    let version = serde_json::from_str::<Value>(&file)?["version"].clone();
    let probe = ctx
        .beam
        .tools()
        .iter()
        .find(|s| s.name == "lean_run_at")
        .unwrap();
    let direct = BeamTool(probe.clone())
        .call(
            json!({
                "text":"#eval IO.sleep 30000", "timeout_seconds":1,
                "path":"Main.lean", "line":1, "character":0, "version":version,
            }),
            &ctx,
        )
        .await?;
    assert_eq!(
        serde_json::from_str::<Value>(&direct)?["timed_out"],
        true,
        "{direct}"
    );
    let next = check(json!({"text":"#eval answer + 6"})).await?;
    assert!(next.contains("43"), "{next}");
    assert_eq!(fs::read_to_string(root.join("Main.lean"))?, source);
    // Compiled code never looks for a cancellation, so only a reset stops it.
    let endless = "partial def spin (n : Nat) : IO Nat := spin (n + 1)\n#eval spin 0\n";
    fs::write(root.join("Main.lean"), format!("{source}{endless}"))?;
    let spec = ctx.beam.tools().iter().find(|s| s.name == "lean_sync");
    let sync = BeamTool(spec.unwrap().clone());
    let args = json!({"path":"Main.lean", "timeout_seconds":5});
    let slow = sync.call(args.clone(), &ctx).await?;
    assert!(slow.contains("timed_out"), "{slow}");
    fs::write(root.join("Main.lean"), source)?;
    let repaired = sync.call(args, &ctx).await?;
    assert!(!repaired.contains("timed_out"), "{repaired}");
    let next = check(json!({"text":"#eval answer + 7"})).await?;
    assert!(next.contains("44"), "{next}");
    drop(ctx);
    sandbox.close().await
}

#[tokio::test]
#[ignore = "requires Docker and HARNESS_IMAGE"]
async fn sandbox_isolates_the_attempt() {
    let f = Fixture::new("isolation");
    let root = f.dir.join("root");
    let sandbox = Sandbox::create(&f.spec(), "agent-1/0-test", &root)
        .await
        .unwrap();

    let (_, caps) = sh(&sandbox, "grep ^CapEff /proc/self/status").await;
    assert!(caps.ends_with("0000000000000000"), "{caps}");
    let (_, privs) = sh(&sandbox, "grep ^NoNewPrivs /proc/self/status").await;
    assert_eq!(privs, "NoNewPrivs:\t1");

    let uid = std::fs::metadata(&root).unwrap().uid();
    // The sandbox runs as our uid, so the harness can read what it writes.
    let (_, id) = sh(&sandbox, "id -u").await;
    assert_eq!(id, uid.to_string());

    let (ok, _) = sh(
        &sandbox,
        &format!("echo hi > {WORK}/note && cat {WORK}/note"),
    )
    .await;
    assert!(ok, "attempt root is writable");
    assert_eq!(std::fs::read_to_string(root.join("note")).unwrap(), "hi\n");
    assert_eq!(std::fs::metadata(root.join("note")).unwrap().uid(), uid);

    let (ok, _) = sh(&sandbox, &format!("touch {WORK}/.lake/packages/x")).await;
    // Packages are shared by every attempt: readable, never writable.
    assert!(!ok, "packages are read-only");
    let (_, marker) = sh(&sandbox, &format!("cat {WORK}/.lake/packages/marker")).await;
    assert_eq!(marker, "ro");
    let path = worktrees::RelPath::new(".lake/packages/marker").unwrap();
    let bytes = sandbox.read_file(&root, &path, 2).await.unwrap();
    assert_eq!(bytes, marker.as_bytes());
    assert!(sandbox.write_file(&root, &path, b"x").await.is_err());

    let (ok, _) = sh(&sandbox, "touch /usr/x").await;
    assert!(!ok, "root filesystem is read-only");
    // The image can have a home of the same name, so look for a file only the host has.
    let source = env!("CARGO_MANIFEST_DIR");
    assert!(std::path::Path::new(source).join("Cargo.toml").is_file());
    let (ok, _) = sh(&sandbox, &format!("ls {source}/Cargo.toml")).await;
    assert!(!ok, "host files are invisible");
    let (ok, _) = sh(&sandbox, "timeout 3 bash -c 'echo > /dev/tcp/1.1.1.1/53'").await;
    assert!(!ok, "no internet");
    let (_, var) = sh(&sandbox, "echo $HARNESS_TEST_VAR").await;
    assert_eq!(var, "visible");

    let name = sandbox.name().to_owned();
    sandbox.close().await.unwrap();
    let listed = Command::new("docker")
        .args(["ps", "-aq", "--filter", &format!("name={name}")])
        .output()
        .unwrap();
    assert!(listed.stdout.is_empty(), "container removed");
}

#[tokio::test]
#[ignore = "requires Docker and HARNESS_IMAGE"]
async fn prune_removes_every_container_of_a_run() {
    // Two sandboxes dropped without close. Prune finds both, then nothing.
    let f = Fixture::new("prune");
    let root = f.dir.join("root");
    let spec = f.spec();
    let _a = Sandbox::create(&spec, "a", &root).await.unwrap();
    let _b = Sandbox::create(&spec, "b", &root).await.unwrap();
    assert_eq!(prune(&spec.run_id).await.unwrap(), 2);
    assert_eq!(prune(&spec.run_id).await.unwrap(), 0);
}

#[tokio::test]
#[ignore = "requires Docker and HARNESS_IMAGE"]
async fn shell_timeout_kills_descendants_and_bounds_output() {
    let f = Fixture::new("timeout");
    let root = f.dir.join("root");
    let sandbox = Sandbox::create(&f.spec(), "timeout", &root).await.unwrap();
    // A TERM-resistant grandchild must receive the timeout's group KILL.
    let output = sandbox
        .shell(
            "bash -c 'trap \"\" TERM; sleep 300' & echo $! > child.pid; wait",
            std::time::Duration::from_secs(1),
        )
        .await
        .unwrap();
    assert!(
        output.contains("exit status: 137") || output.contains("exit status: 124"),
        "{output}"
    );
    let (_, alive) = sh(
        &sandbox,
        "ps -eo stat,args | awk '/sleep 300/ && !/awk/ && $1 !~ /^Z/ {print}'",
    )
    .await;
    assert!(alive.is_empty(), "descendant survived timeout: {alive}");
    let output = sandbox
        .shell(
            "python3 -c 'print(\"x\" * 10000000)'",
            std::time::Duration::from_secs(10),
        )
        .await
        .unwrap();
    assert!(output.len() < 70_000, "unbounded shell output");
    assert!(output.contains("bytes omitted"));
    sandbox.close().await.unwrap();
}
