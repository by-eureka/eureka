//! Trusted Docker orchestration; agent/verifier containers never get the daemon.
use std::path::Path;
use std::process::Command;

#[derive(Clone, Debug)]
pub struct DockerVerifier {
    pub image: String,
    pub packages_volume: String,
    pub memory_mib: u64,
    pub cpus: f32,
}

pub fn valid_volume(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

pub fn packages_mount(volume: &str, target: &Path) -> std::io::Result<String> {
    if !valid_volume(volume) || target.to_string_lossy().contains([',', '\n', '\r']) {
        return Err(std::io::Error::other("invalid Docker packages mount"));
    }
    Ok(format!(
        "type=volume,source={volume},target={},readonly,volume-nocopy",
        target.display()
    ))
}

pub fn owner_label() -> Option<String> {
    std::env::var("EUREKA_DOCKER_OWNER")
        .ok()
        .filter(|s| valid_volume(s))
        .map(|s| format!("eureka.controller={s}"))
}

impl DockerVerifier {
    pub fn command(
        &self,
        root: &Path,
        reference: Option<&Path>,
        timeout: std::time::Duration,
    ) -> std::io::Result<Command> {
        use std::os::unix::fs::MetadataExt;
        let root = root.canonicalize()?;
        let meta = root.metadata()?;
        if meta.uid() == 0 {
            return Err(std::io::Error::other(
                "Docker verification requires a non-root controller user",
            ));
        }
        std::fs::create_dir_all(root.join(".lake/packages"))?;
        let mut command = Command::new("docker");
        command
            .args([
                "run",
                "--rm",
                "--init",
                "--network",
                "none",
                "--read-only",
                "--cap-drop",
                "ALL",
                "--security-opt",
                "no-new-privileges",
                "--security-opt",
                "seccomp=/opt/eureka/verifier-seccomp.json",
                // Lake uses unprivileged user namespaces. Keep seccomp enabled;
                // allow the namespace operations without granting host capabilities.
                "--security-opt",
                "apparmor=unconfined",
                // Docker's masked proc submounts prevent an unprivileged nested
                // PID namespace from mounting its own procfs. The verifier has no
                // capabilities and uses a non-root UID; Lake creates its own /proc.
                "--security-opt",
                "systempaths=unconfined",
                "--pids-limit",
                "512",
                "--tmpfs",
                "/tmp:rw,size=2g",
            ])
            .args([
                "--memory",
                &format!("{}m", self.memory_mib),
                "--cpus",
                &self.cpus.to_string(),
            ])
            .args(["--user", &format!("{}:{}", meta.uid(), meta.gid())])
            .args(["-e", "HOME=/tmp", "-e", "ELAN_HOME=/opt/elan"]);
        if let Some(label) = owner_label() {
            command.args(["--label", &label]);
        }
        for (source, readonly) in
            std::iter::once((root.as_path(), false)).chain(reference.map(|p| (p, true)))
        {
            let source = source.to_string_lossy();
            if source.contains([',', '\n', '\r']) {
                return Err(std::io::Error::other("unsupported Docker bind path"));
            }
            command.args([
                "--mount",
                &format!(
                    "type=bind,source={source},target={source}{}",
                    if readonly { ",readonly" } else { "" }
                ),
            ]);
        }
        command.arg("--mount").arg(packages_mount(
            &self.packages_volume,
            &root.join(".lake/packages"),
        )?);
        command.arg("--workdir").arg(&root).args([
            "--entrypoint",
            "/usr/bin/timeout",
            &self.image,
            "--signal=KILL",
            "--kill-after=5",
            &timeout.as_secs().max(1).to_string(),
        ]);
        Ok(command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dependencies_cannot_inject_mount_options() {
        assert!(
            packages_mount("eureka-packages-abc", Path::new("/work/.lake/packages"))
                .unwrap()
                .contains("readonly,volume-nocopy")
        );
        assert!(packages_mount("safe,target=/", Path::new("/work")).is_err());
        assert!(packages_mount("safe", Path::new("/work,bind-propagation=shared")).is_err());
    }
}
