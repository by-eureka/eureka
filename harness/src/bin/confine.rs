//! Runs a command with reduced rights in a container that has no namespaces.
//!
//! First Proof starts a submission with a plain `docker run`, where neither Bubblewrap nor
//! systemd works. This program takes their place there. The image installs it as `bwrap` and
//! as `systemd-run`, so Lake's comparator and our own checks call it with their usual options:
//!
//! - `bwrap` limits files with Landlock and blocks every socket outside `AF_UNIX` with seccomp.
//! - `systemd-run` gives the command its own user, a deadline and a memory limit, and kills
//!   whatever that user still runs at the end.
//!
//! It refuses an option it does not know, and it never runs a command without the limits
//! that the options ask for. Nothing that a confined command starts outlives it, except in an
//! attempt (`--uid`), whose processes the harness ends with the attempt. Unlike Bubblewrap it
//! denies hidden paths instead of covering them, and other processes stay visible in /proc
//! (their memory and environment do not).
use anyhow::{Context, Result, bail, ensure};
use harness::confine::{
    allow_traversal, become_user, check, give, is_root, kill_user, user_memory,
};
use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Error;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

/// What `/` means in a read-only view. Home directories, /tmp, /run, /var and /data are not in it.
const SYSTEM: &[&str] = &[
    "/usr",
    "/lib",
    "/lib64",
    "/bin",
    "/sbin",
    "/etc",
    "/opt",
    "/project",
    "/nix/store",
    "/proc",
];
const DEVICES: &[&str] = &[
    "/dev/null",
    "/dev/zero",
    "/dev/full",
    "/dev/random",
    "/dev/urandom",
];
/// Each check runs as `CHECK_USERS + its launcher's process id`, so no two share a user.
const CHECK_USERS: u32 = 0x1000_0000;
/// No check may own these, or anything around or inside `/data`, `/dev`, `/sys` and `SYSTEM`.
const SHARED: &[&str] = &["/tmp", "/var/tmp", "/home", "/root", "/run"];
const DEFAULT_SECONDS: u64 = 3600;
const DEFAULT_MIB: u64 = 12 * 1024;
/// The kernel kills these processes before the controller if memory runs out.
const OOM_SCORE: &str = "900";

fn main() -> ExitCode {
    let mut args: VecDeque<OsString> = std::env::args_os().collect();
    let name = args.pop_front().unwrap_or_default();
    let result = match Path::new(&name).file_name().and_then(OsStr::to_str) {
        Some("systemd-run") => service(args),
        Some("bwrap") => Jail::parse(args).and_then(Jail::run),
        _ => Err(anyhow::anyhow!(
            "install this program as `bwrap` and `systemd-run`"
        )),
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("confine: {error:#}");
            ExitCode::from(125)
        }
    }
}

fn next(args: &mut VecDeque<OsString>, option: &str) -> Result<OsString> {
    args.pop_front()
        .with_context(|| format!("{option} needs a value"))
}

fn number(value: &OsStr, option: &str) -> Result<u32> {
    value
        .to_str()
        .and_then(|text| text.parse().ok())
        .with_context(|| format!("{option} needs a number"))
}

// ---------------------------------------------------------------- bwrap

#[derive(Default, Debug)]
struct Jail {
    read: Vec<PathBuf>,
    write: Vec<PathBuf>,
    /// (target, name): an empty directory at `name` becomes a link to `target`.
    links: Vec<(PathBuf, PathBuf)>,
    env: Vec<(OsString, OsString)>,
    clear_env: bool,
    /// `--bind / /`: no file rules of its own.
    open: bool,
    offline: bool,
    die_with_parent: bool,
    /// Something asked for a private /tmp.
    scratch: bool,
    /// Other paths that must look empty. This program can only refuse to open them.
    hidden: Vec<PathBuf>,
    dir: Option<PathBuf>,
    user: Option<u32>,
    /// A command of an attempt, whose Lean server has to survive it.
    attempt: bool,
    command: Vec<OsString>,
}

impl Jail {
    fn parse(mut args: VecDeque<OsString>) -> Result<Self> {
        let mut jail = Self::default();
        while let Some(first) = args.front() {
            let option = first.to_str().context("options are UTF-8")?.to_owned();
            if !option.starts_with("--") {
                break;
            }
            args.pop_front();
            match option.as_str() {
                "--" => break,
                "--ro-bind" | "--ro-bind-try" | "--bind" | "--dev-bind" => {
                    let source = PathBuf::from(next(&mut args, &option)?);
                    let name = PathBuf::from(next(&mut args, &option)?);
                    if option == "--ro-bind-try" && !source.exists() {
                        continue;
                    }
                    let target = source
                        .canonicalize()
                        .with_context(|| format!("no {}", source.display()))?;
                    if name.canonicalize().ok().as_deref() != Some(&target) {
                        ensure!(
                            option == "--ro-bind",
                            "cannot show {} at {}",
                            source.display(),
                            name.display()
                        );
                        jail.links.push((target.clone(), name));
                    }
                    match option.as_str() {
                        "--bind" if target == Path::new("/") => jail.open = true,
                        "--dev-bind" => ensure!(target == Path::new("/dev"), "only /dev"),
                        "--bind" => jail.write.push(target),
                        _ if target == Path::new("/") => {
                            jail.read.extend(SYSTEM.iter().map(PathBuf::from));
                        }
                        _ => jail.read.push(target),
                    }
                }
                "--tmpfs" => {
                    let name = PathBuf::from(next(&mut args, &option)?);
                    if name == Path::new("/tmp") {
                        jail.scratch = true;
                    } else {
                        // This program cannot close again what is open below it already.
                        let below = |open: &PathBuf| open.starts_with(&name);
                        ensure!(
                            !jail.read.iter().chain(&jail.write).any(below),
                            "cannot empty {}",
                            name.display()
                        );
                        jail.hidden.push(name);
                    }
                }
                // /dev always means `DEVICES`, and /proc is the container's.
                "--dev" | "--proc" | "--dir" => {
                    next(&mut args, &option)?;
                }
                "--clearenv" => jail.clear_env = true,
                "--setenv" => {
                    let name = next(&mut args, &option)?;
                    jail.env.push((name, next(&mut args, &option)?));
                }
                "--chdir" => jail.dir = Some(next(&mut args, &option)?.into()),
                "--unshare-all" => jail.offline = true,
                // Stricter than asked. Lake offers its dependency step a network, but every
                // dependency is in the image already.
                "--share-net" => {}
                "--uid" => {
                    jail.user = Some(number(&next(&mut args, &option)?, &option)?);
                    jail.attempt = true;
                }
                "--die-with-parent" => jail.die_with_parent = true,
                // The image has the merged /usr that callers set up with this.
                "--symlink" => {
                    let target = Path::new("/").join(next(&mut args, &option)?);
                    let name = PathBuf::from(next(&mut args, &option)?);
                    ensure!(
                        target.canonicalize()? == name.canonicalize()?,
                        "{} is not {}",
                        name.display(),
                        target.display()
                    );
                }
                // Not enforced. Callers bound the size of each file and the run time themselves.
                "--size" => {
                    next(&mut args, &option)?;
                }
                // Not needed. Nothing here has a terminal to protect.
                "--new-session" => {}
                _ => bail!("unsupported bwrap option {option}"),
            }
        }
        jail.command = args.into();
        ensure!(!jail.command.is_empty(), "no command");
        ensure!(
            !(jail.open && jail.offline),
            "--bind / / cannot be combined with --unshare-all"
        );
        for name in &jail.hidden {
            let target = name.canonicalize().unwrap_or_else(|_| name.clone());
            let mut open = jail.read.iter().chain(&jail.write);
            ensure!(
                !jail.open && !open.any(|open| target.starts_with(open)),
                "cannot empty {}",
                name.display()
            );
        }
        Ok(jail)
    }

    fn run(mut self) -> Result<u8> {
        // Nothing runs as root in here. A check already has its own user by now.
        if is_root() && self.user.is_none() {
            ensure!(!self.open, "--bind / / as root would not limit anything");
            self.user = Some(CHECK_USERS + std::process::id());
        }
        for (target, name) in &self.links {
            if name.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                fs::remove_dir(name).with_context(|| format!("{} is not empty", name.display()))?;
            }
            std::os::unix::fs::symlink(target, name)
                .with_context(|| format!("link {}", name.display()))?;
        }
        ensure!(self.user.is_none() || is_root(), "--uid needs root");
        let scratch = self
            .scratch
            .then(|| {
                tempfile::Builder::new()
                    .prefix("confine-")
                    .tempdir_in("/tmp")
            })
            .transpose()
            .context("private /tmp")?;
        if let (Some(dir), Some(user)) = (&scratch, self.user) {
            std::os::unix::fs::lchown(dir.path(), Some(user), Some(user))?;
        }
        let mut command = Command::new(&self.command[0]);
        command.args(&self.command[1..]);
        if self.clear_env {
            command.env_clear();
        }
        command.envs(self.env.iter().map(|(k, v)| (k, v)));
        // Paths under /tmp mean the private directory, unless the caller opened them by name.
        // The rest of the real /tmp stays closed.
        let private = |path: &Path| {
            if self
                .read
                .iter()
                .chain(&self.write)
                .any(|open| path.starts_with(open))
            {
                return None;
            }
            let rest = path.strip_prefix("/tmp").ok()?;
            Some(scratch.as_ref()?.path().join(rest))
        };
        if let Some(dir) = &scratch {
            command.env("TMPDIR", dir.path());
            for (name, value) in &self.env {
                if name == "HOME"
                    && let Some(home) = private(Path::new(value))
                {
                    fs::create_dir_all(&home)?;
                    if let Some(user) = self.user {
                        std::os::unix::fs::lchown(&home, Some(user), Some(user))?;
                    }
                    command.env("HOME", home);
                }
            }
        }
        if let Some(dir) = &self.dir {
            command.current_dir(private(dir).unwrap_or_else(|| dir.clone()));
        }
        let rules = (!self.open)
            .then(|| self.rules(scratch.as_ref().map(|dir| dir.path())))
            .transpose()?;
        let filter = self.offline.then(offline_filter);
        let supervised = !self.open && !self.attempt;
        let (user, die) = (self.user, self.die_with_parent || supervised);
        // SAFETY: the closure makes system calls only. It allocates nothing after fork.
        unsafe {
            command.pre_exec(move || {
                if let Some(user) = user {
                    become_user(user)?;
                }
                if die {
                    die_with_parent()?;
                }
                check(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0))?;
                if let Some(filter) = &filter {
                    let program = libc::sock_fprog {
                        len: filter.len() as u16,
                        filter: filter.as_ptr().cast_mut(),
                    };
                    check(libc::prctl(
                        libc::PR_SET_SECCOMP,
                        libc::SECCOMP_MODE_FILTER,
                        &program,
                    ))?;
                }
                if let Some(rules) = &rules {
                    check(
                        libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0)
                            as i32,
                    )?;
                }
                Ok(())
            });
        }
        if !supervised {
            return Err(command.exec()).with_context(|| format!("start {:?}", self.command[0]));
        }
        // What the command leaves behind becomes a child of this process and ends with it. It
        // could otherwise change a build before the next step reads it, or hold the caller's
        // pipes open until the deadline.
        // SAFETY: plain numbers only.
        check(unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) })?;
        let status = command
            .status()
            .with_context(|| format!("start {:?}", self.command[0]));
        end_children()?;
        Ok(exit_code(status?))
    }

    /// Landlock rules: read `read`, write `write` and the private /tmp, nothing else.
    fn rules(&self, scratch: Option<&Path>) -> Result<OwnedFd> {
        let abi = landlock_abi()?;
        const READ: u64 = 0b1101; // execute, read a file, list a directory
        const DEVICE: u64 = 0b0110 | 1 << 14 | 1 << 15; // read, write, truncate, ioctl
        const FILE: u64 = 0b0111 | 1 << 14 | 1 << 15; // the rights that apply to a single file
        let all: u64 = ((1 << 15) - 1) | if abi >= 5 { 1 << 15 } else { 0 };
        // Rules for files, for TCP (bind and connect), and for signals and abstract sockets outside.
        let handled: [u64; 3] = [
            all,
            if self.offline { 0b11 } else { 0 },
            if abi >= 6 { 0b11 } else { 0 },
        ];
        let size = if abi >= 6 { 24 } else { 16 };
        // SAFETY: `handled` is the kernel's landlock_ruleset_attr, and `size` its length for this ABI.
        let fd = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                handled.as_ptr(),
                size as usize,
                0,
            )
        };
        ensure!(fd >= 0, "Landlock: {}", Error::last_os_error());
        // SAFETY: the kernel just returned this descriptor to us.
        let rules = unsafe { OwnedFd::from_raw_fd(fd as i32) };
        let allow = |path: &Path, rights: u64| -> Result<()> {
            let file = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
                .open(path)
                .with_context(|| format!("open {}", path.display()))?;
            let rights = rights & all & if file.metadata()?.is_dir() { all } else { FILE };
            let mut rule = [0u8; 12]; // packed: u64 rights, i32 descriptor
            rule[..8].copy_from_slice(&rights.to_ne_bytes());
            rule[8..].copy_from_slice(&file.as_raw_fd().to_ne_bytes());
            // SAFETY: rule type 1 is LANDLOCK_RULE_PATH_BENEATH with exactly this layout.
            let added = unsafe {
                libc::syscall(
                    libc::SYS_landlock_add_rule,
                    rules.as_raw_fd(),
                    1,
                    rule.as_ptr(),
                    0,
                )
            };
            ensure!(
                added == 0,
                "Landlock: {}: {}",
                path.display(),
                Error::last_os_error()
            );
            Ok(())
        };
        for path in &self.read {
            if path.exists() {
                allow(path, READ)?;
            }
        }
        for path in DEVICES {
            allow(Path::new(path), DEVICE)?;
        }
        for path in self.write.iter().map(PathBuf::as_path).chain(scratch) {
            allow(path, all)?;
        }
        Ok(rules)
    }
}

fn landlock_abi() -> Result<i64> {
    // SAFETY: flag 1 asks for the version and takes no attributes.
    let abi = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, 0usize, 0usize, 1) };
    // Version 4 (Linux 6.7) is the first with TCP rules.
    ensure!(
        abi >= 4,
        "this kernel has no Landlock with TCP rules, so nothing can run safely"
    );
    Ok(abi)
}

/// Refuses every socket family but `AF_UNIX`, for UDP and raw sockets too, and io_uring, which
/// opens sockets without the `socket` call.
fn offline_filter() -> Vec<libc::sock_filter> {
    const LOAD: u16 = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
    const EQUAL: u16 = (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16;
    const AT_LEAST: u16 = (libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K) as u16;
    const RETURN: u16 = (libc::BPF_RET | libc::BPF_K) as u16;
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xC000_003E;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xC000_00B7;
    const DENY: u32 = libc::SECCOMP_RET_ERRNO | libc::EACCES as u32;
    let op = |code, jt, jf, k| libc::sock_filter { code, jt, jf, k };
    vec![
        op(LOAD, 0, 0, 4), // architecture
        op(EQUAL, 1, 0, ARCH),
        op(RETURN, 0, 0, libc::SECCOMP_RET_KILL_PROCESS),
        op(LOAD, 0, 0, 0), // system call
        // x86-64 has every call a second time from here on, for the x32 ABI. The names below
        // would not match those.
        op(AT_LEAST, 6, 0, 0x4000_0000),
        op(EQUAL, 5, 0, libc::SYS_io_uring_setup as u32),
        op(EQUAL, 0, 3, libc::SYS_socket as u32),
        op(LOAD, 0, 0, 16), // the family
        op(EQUAL, 1, 0, libc::AF_UNIX as u32),
        op(RETURN, 0, 0, DENY),
        op(RETURN, 0, 0, libc::SECCOMP_RET_ALLOW),
        op(RETURN, 0, 0, DENY),
    ]
}

/// Kill the children of this process, and theirs as they arrive, until none is left.
fn end_children() -> Result<()> {
    let me = std::process::id().to_string();
    loop {
        for entry in fs::read_dir("/proc")?.flatten() {
            // "pid (name) state parent ...", where the name can hold anything.
            if let Ok(stat) = fs::read_to_string(entry.path().join("stat"))
                && let Some((_, rest)) = stat.rsplit_once(')')
                && rest.split_whitespace().nth(1) == Some(&me)
                && let Some(pid) = entry.file_name().to_str().and_then(|pid| pid.parse().ok())
            {
                // SAFETY: a child stays ours, and its number taken, until the wait below.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        }
        // SAFETY: no status wanted.
        if unsafe { libc::waitpid(-1, std::ptr::null_mut(), 0) } < 0 {
            return Ok(());
        }
    }
}

// ---------------------------------------------------------------- systemd-run

fn service(mut args: VecDeque<OsString>) -> Result<u8> {
    let (mut seconds, mut limit) = (DEFAULT_SECONDS, DEFAULT_MIB << 20);
    let (mut path, mut dir) = (std::env::var_os("PATH"), None);
    while let Some(first) = args.front() {
        let option = first.to_str().context("options are UTF-8")?.to_owned();
        if !option.starts_with('-') {
            break;
        }
        args.pop_front();
        match option.as_str() {
            "--" => break,
            "--user"
            | "--wait"
            | "--pipe"
            | "--quiet"
            | "--collect"
            | "--expand-environment=no" => {}
            "--working-directory" => {
                let name = PathBuf::from(next(&mut args, &option)?);
                dir = Some(
                    name.canonicalize()
                        .with_context(|| format!("no {}", name.display()))?,
                );
            }
            _ => {
                if let Some(value) = option.strip_prefix("-EPATH=") {
                    path = Some(value.into());
                } else if let Some(value) = option.strip_prefix("--property=RuntimeMaxSec=") {
                    seconds = value.parse().context("RuntimeMaxSec")?;
                } else if let Some(value) = option.strip_prefix("--property=MemoryMax=") {
                    let gib = value.strip_suffix('G').context("MemoryMax in G")?;
                    limit = gib.parse::<u64>().context("MemoryMax")? << 30;
                } else {
                    bail!("unsupported systemd-run option {option}");
                }
            }
        }
    }
    let command: Vec<OsString> = args.into();
    ensure!(!command.is_empty(), "no command");
    ensure!(
        is_root(),
        "systemd-run needs root, to give each check its own user"
    );
    landlock_abi()?;
    // The trees this command may change: its directory, or what its own jail may write.
    let mut trees: Vec<PathBuf> = dir.iter().cloned().collect();
    if dir.is_none() && Path::new(&command[0]).file_name() == Some(OsStr::new("bwrap")) {
        trees = Jail::parse(command[1..].iter().cloned().collect())?.write;
    }
    for tree in &trees {
        ensure!(
            !shared(tree),
            "{} is not a check's own directory",
            tree.display()
        );
    }
    let user = CHECK_USERS + std::process::id();
    for tree in &trees {
        give(tree, user)?;
        // The controller keeps its stores to itself, and this tree can be inside one.
        allow_traversal(tree)?;
    }
    let result = supervise(&command, path, dir.as_deref(), user, seconds, limit);
    let killed = kill_user(user);
    for tree in &trees {
        give(tree, 0)?;
    }
    killed?;
    result
}

/// Whether a check that owned `tree` could change what others rely on.
fn shared(tree: &Path) -> bool {
    let closed = SYSTEM.iter().chain(&["/data", "/dev", "/sys"]);
    closed.map(Path::new).any(|path| overlap(path, tree))
        || SHARED.iter().any(|path| Path::new(path).starts_with(tree))
}

fn overlap(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn supervise(
    command: &[OsString],
    path: Option<OsString>,
    dir: Option<&Path>,
    user: u32,
    seconds: u64,
    limit: u64,
) -> Result<u8> {
    // SAFETY: plain signal-set calls on a local set.
    let signals = unsafe {
        let mut set = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for signal in [libc::SIGCHLD, libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaddset(&mut set, signal);
        }
        check(libc::sigprocmask(
            libc::SIG_BLOCK,
            &set,
            std::ptr::null_mut(),
        ))?;
        set
    };
    let mut child = Command::new(&command[0]);
    child
        .args(&command[1..])
        .env_clear()
        .env("HOME", "/nonexistent")
        .env("LANG", "C.UTF-8")
        .envs(path.map(|path| ("PATH", path)))
        .envs(std::env::var_os("ELAN_HOME").map(|home| ("ELAN_HOME", home)));
    if let Some(dir) = dir {
        child.current_dir(dir);
    }
    // SAFETY: the closure makes system calls only. It allocates nothing after fork.
    unsafe {
        child.pre_exec(move || {
            check(libc::sigprocmask(
                libc::SIG_UNBLOCK,
                &signals,
                std::ptr::null_mut(),
            ))?;
            raise_oom_score()?;
            become_user(user)?;
            check(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0))?;
            die_with_parent()
        });
    }
    let mut child = child
        .spawn()
        .with_context(|| format!("start {:?}", command[0]))?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(exit_code(status));
        }
        if start.elapsed() > Duration::from_secs(seconds) {
            eprintln!("confine: stopped after {seconds} s (timeout)");
            return Ok(124);
        }
        let used = user_memory()?.get(&user).copied().unwrap_or(0);
        if used > limit {
            eprintln!("confine: stopped at {} MiB (memory limit)", used >> 20);
            return Ok(137);
        }
        let wait = libc::timespec {
            tv_sec: 0,
            tv_nsec: 250_000_000,
        };
        // SAFETY: both pointers are to live local values.
        match unsafe { libc::sigtimedwait(&signals, std::ptr::null_mut(), &wait) } {
            libc::SIGTERM | libc::SIGINT | libc::SIGHUP => bail!("stopped by a signal"),
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- shared

/// A change of user clears this setting, so call it afterwards.
fn die_with_parent() -> std::io::Result<()> {
    // SAFETY: plain numbers only.
    unsafe { check(libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0)) }
}

fn raise_oom_score() -> std::io::Result<()> {
    const PATH: &std::ffi::CStr = c"/proc/self/oom_score_adj";
    // SAFETY: a constant path and buffer, and the descriptor closes at exec.
    unsafe {
        let fd = libc::open(PATH.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
        if fd < 0 || libc::write(fd, OOM_SCORE.as_ptr().cast(), OOM_SCORE.len()) < 0 {
            return Err(Error::last_os_error());
        }
    }
    Ok(())
}

fn exit_code(status: std::process::ExitStatus) -> u8 {
    match (status.code(), status.signal()) {
        (Some(code), _) => code as u8,
        (_, Some(signal)) => 128 + signal as u8,
        _ => 125,
    }
}
