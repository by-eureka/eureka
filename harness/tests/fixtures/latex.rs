//! Run the real swarm CLI against an offline model server.
use anyhow::{Context, Result};
use std::{env, path::Path};
use tokio::process::Command;

pub fn batch(dir: &Path, url: &str) -> Result<Command> {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_harness"));
    cmd.current_dir(repo_root)
        .args(["swarm", "latex", "--run"])
        .arg(dir)
        .args(["--no-bearer-auth", "--logprobs=false", "--base-url", url])
        .args(["--max-turns", "3", "--packages"])
        .arg(env::var_os("HARNESS_PACKAGES").context("set HARNESS_PACKAGES")?)
        .arg("--image")
        .arg(env::var("HARNESS_IMAGE").unwrap_or_else(|_| "eureka-lean:dev".into()))
        .env_remove("DEEPSEEK_API_KEY")
        .env_remove("OPENAI_API_KEY");
    Ok(cmd)
}
