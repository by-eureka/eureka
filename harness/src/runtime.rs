//! Beam's native MCP runtime, isolated in one container per attempt.
//! The image contains a complete Lean SDK with a qualified Beam installation.

use crate::sandbox::Sandbox;
use anyhow::{Context, Result, ensure};
use std::{path::Path, process::Command};

pub const MCP: &str = "/opt/lean/bin/lean-beam-mcp";

pub fn env() -> Vec<(String, String)> {
    vec![
        (
            "PATH".into(),
            "/opt/lean/bin:/usr/local/bin:/usr/bin:/bin".into(),
        ),
        ("BEAM_SESSION_ROOT".into(), "/work/.beam".into()),
        ("ELAN_HOME".into(), "/opt/elan".into()),
    ]
}

pub fn mcp(sandbox: &Sandbox) -> tokio::process::Command {
    sandbox.command(MCP, &[])
}

/// Check the trusted dependency snapshot before creating attempts or spending tokens.
pub fn validate_packages(template: &Path, packages: &Path) -> Result<()> {
    validate_package_manifest(
        &std::fs::read(template.join("lake-manifest.json"))?,
        packages,
    )
}

/// Swarm profiles embed the same manifest that a standalone project puts on disk.
pub fn validate_package_manifest(manifest: &[u8], packages: &Path) -> Result<()> {
    let manifest: serde_json::Value = serde_json::from_slice(manifest)?;
    let entries = manifest["packages"]
        .as_array()
        .context("manifest packages must be an array")?;
    for entry in entries {
        let name = entry["name"].as_str().context("package without a name")?;
        ensure!(
            !name.is_empty() && !name.contains(['/', '\\']) && name != "." && name != "..",
            "invalid package name: {name}"
        );
        let path = packages.join(name);
        ensure!(
            path.is_dir(),
            "prepared package {name} is missing from {}. Check --packages and the selected library",
            packages.display()
        );
        if entry["type"] == "git" {
            let expected = entry["rev"]
                .as_str()
                .context("git package without a revision")?;
            // A directory inside another checkout can inherit its HEAD. A package
            // worktree has an empty prefix, including when its .git is a file.
            let output = Command::new("git")
                .arg("-C")
                .arg(&path)
                .args(["rev-parse", "--show-prefix", "HEAD"])
                .output()?;
            ensure!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout)
                        .lines()
                        .eq(["", expected]),
                "prepared package {name} does not match manifest revision {expected}; extract matching packages"
            );
            // Lake updates origin even at the right revision. A .git suffix
            // alone can trigger a write to the read-only packages mount.
            // Relative paths are resolved inside the workspace by Lake.
            if let Some(url) = entry["url"].as_str().filter(|s| s.contains("://")) {
                let remote = Command::new("git")
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .arg("-C")
                    .arg(&path)
                    .args(["remote", "get-url", "origin"])
                    .output()?;
                ensure!(
                    remote.status.success() && remote.stdout.trim_ascii_end() == url.as_bytes(),
                    "prepared package {name} has a different origin than the Lake manifest. \
                     Choose the --packages directory for this library"
                );
            }
        }
    }
    Ok(())
}

/// Resolve controller tools before provisioning pods. Only an internal Docker
/// network can carry retrieval traffic. Use the inspected IDs for every helper.
pub async fn controller_tools(
    image: &str,
    network: &str,
    docker: &Path,
) -> Result<(String, String)> {
    let image_id = tokio::process::Command::new(docker)
        .args(["image", "inspect", "--format={{.Id}}", "--", image])
        .output()
        .await?;
    let network_id = tokio::process::Command::new(docker)
        .args([
            "network",
            "inspect",
            "--format={{if .Internal}}{{.Id}}{{end}}",
            "--",
            network,
        ])
        .output()
        .await?;
    ensure!(
        image_id.status.success() && !image_id.stdout.trim_ascii().is_empty(),
        "cannot inspect tools image {image}"
    );
    ensure!(
        network_id.status.success() && !network_id.stdout.trim_ascii().is_empty(),
        "expected an internal Docker network for controller tools: {network}"
    );
    Ok((
        String::from_utf8(image_id.stdout)?.trim().to_owned(),
        String::from_utf8(network_id.stdout)?.trim().to_owned(),
    ))
}

/// Resolve the image to an immutable ID and compare its compiler to the verifier's.
/// Called once per run. Verification-only runs never start Docker. The image `local` is this
/// machine, which then has the image's compiler at the same path.
pub async fn validate_image(image: &str, template: &Path) -> Result<String> {
    validate_image_with(image, template, Path::new("docker"), Path::new("elan")).await
}

fn verifier_compiler(toolchain: &str, elan: &Path) -> Result<Vec<u8>> {
    let output = Command::new(elan)
        .args(["run", toolchain, "lean", "--githash"])
        .output()?;
    ensure!(
        output.status.success() && !output.stdout.trim_ascii().is_empty(),
        "cannot read verifier's Lean compiler identity"
    );
    Ok(output.stdout)
}

async fn validate_image_with(
    image: &str,
    template: &Path,
    docker: &Path,
    elan: &Path,
) -> Result<String> {
    ensure!(!image.trim().is_empty(), "missing runtime image name");
    let toolchain = std::fs::read_to_string(template.join("lean-toolchain"))?;
    let toolchain = toolchain.trim();
    if image == crate::confine::LOCAL {
        let actual = Command::new("/opt/lean/bin/lean")
            .arg("--githash")
            .output()?;
        ensure!(
            actual.status.success() && actual.stdout == verifier_compiler(toolchain, elan)?,
            "/opt/lean differs from template {toolchain}"
        );
        return Ok(image.to_owned());
    }
    let output = tokio::process::Command::new(docker)
        .args(["image", "inspect", "--format={{.Id}}", image])
        .output()
        .await?;
    ensure!(
        output.status.success(),
        "cannot inspect runtime image {image}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let image_id = String::from_utf8(output.stdout)?.trim().to_owned();
    ensure!(
        !image_id.is_empty(),
        "runtime image {image} has no image ID"
    );
    let expected = verifier_compiler(toolchain, elan)?;
    let actual = tokio::process::Command::new(docker)
        .args([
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
            &image_id,
            "--githash",
        ])
        .output()
        .await?;
    ensure!(
        actual.status.success() && actual.stdout == expected,
        "runtime image compiler differs from template {toolchain}; rebuild the image for this toolchain"
    );
    Ok(image_id)
}

#[cfg(test)]
#[path = "../tests/unit/runtime.rs"]
mod tests;
