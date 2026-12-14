use crate::{
    beam::Beam,
    sandbox::{Sandbox, SandboxSpec},
    tapis::TapisSpec,
    tools::{Ctx, Role},
    trace::Trace,
};
use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
};
use worktrees::RelPath;

pub async fn context(dir: &Path) -> Ctx {
    let root = dir.join("project");
    let artifacts = dir.join("capture");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&artifacts).unwrap();
    fs::write(
        root.join("Main.lean"),
        "theorem count : 1 + 1 = 2 := by sorry\n",
    )
    .unwrap();
    fs::write(root.join("Helper.lean"), "def helper := 2\n").unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut command = tokio::process::Command::new("python3");
    command.arg(fixtures.join("agent_mcp.py")).arg(dir);
    let beam = Beam::spawn(command, &root).await.unwrap();
    let backend = dir.join("backend.sh");
    std::os::unix::fs::symlink(fixtures.join("agent_files.sh"), &backend).unwrap();
    let sandbox = Sandbox::create(
        &SandboxSpec {
            image: "fixture".into(),
            tapis: Some(TapisSpec {
                backend,
                artifacts: dir.join("pods"),
            }),
            network: "none".into(),
            packages: root.clone(),
            run_id: "unit".into(),
            memory_mib: 64,
            cpus: 1.0,
            pids: 16,
            tools: None,
            env: vec![],
            local: None,
        },
        "lead",
        &root,
    )
    .await
    .unwrap();
    let target = RelPath::new("Main.lean").unwrap();
    Ctx {
        id: "lead".into(),
        role: Role::Lead,
        root,
        proof_files: vec![target.clone(), RelPath::new("Helper.lean").unwrap()],
        target,
        beam: Arc::new(beam),
        sandbox: Arc::new(sandbox),
        trace: Arc::new(Trace::open(&dir.join("trace.jsonl")).unwrap()),
        ending: Mutex::new(None),
        artifacts,
        stop: Default::default(),
    }
}
