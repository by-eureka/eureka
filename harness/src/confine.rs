//! Attempts and checks as separate users, for a container that cannot start containers.
//!
//! Each attempt and each check runs under a user of its own. That user cannot touch the others'
//! files, its memory can be added up, and one signal ends everything it started. The program in
//! `src/bin/confine.rs` adds the limits on files and sockets.
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::io::Error;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use std::{fs, thread};

/// The image name that selects local attempts instead of Docker containers.
pub const LOCAL: &str = "local";
/// The launcher, under the name that Lake looks up too.
pub const LAUNCHER: &str = "/usr/bin/bwrap";
const ATTEMPT_USERS: u32 = 0x2000_0000;
/// Below this much free memory the largest attempt ends, so that the kernel never has to choose.
static RESERVE: AtomicU64 = AtomicU64::new(3 << 30);
static NEXT: AtomicU32 = AtomicU32::new(0);
/// Below this much free disk space the attempt that holds the most of it ends.
const DISK_RESERVE: u64 = 10 << 30;
/// An attempt that ends for its disk space keeps only files up to this size.
const KEPT: u64 = 1 << 20;
/// The live attempts of this process.
static ATTEMPTS: LazyLock<Mutex<BTreeMap<u32, Attempt>>> = LazyLock::new(|| {
    thread::spawn(watch);
    Mutex::default()
});

#[derive(Clone)]
struct Attempt {
    memory: u64,
    dirs: Vec<PathBuf>,
}

/// A user no other live attempt has. Its memory and what it writes to `dirs` are watched until `release`.
pub fn attempt_user(memory: u64, dirs: &[&Path]) -> u32 {
    let user = ATTEMPT_USERS
        + (std::process::id() % 0x1_0000) * 0x1000
        + NEXT.fetch_add(1, Ordering::Relaxed) % 0x1000;
    let dirs = dirs.iter().map(PathBuf::from).collect();
    ATTEMPTS
        .lock()
        .unwrap()
        .insert(user, Attempt { memory, dirs });
    user
}

/// A process whose attempts matter more than those of others waits longer before it ends one.
pub fn keep_free(bytes: u64) {
    RESERVE.store(bytes, Ordering::Relaxed);
}

pub fn release(user: u32) -> Result<()> {
    ATTEMPTS.lock().unwrap().remove(&user);
    kill_user(user)
}

fn watch() {
    loop {
        thread::sleep(Duration::from_secs(1));
        let attempts = ATTEMPTS.lock().unwrap().clone();
        if attempts.is_empty() {
            continue;
        }
        if let Err(error) = free_disk(&attempts, DISK_RESERVE) {
            eprintln!("{error:#}");
        }
        let limits = attempts.iter().map(|(user, a)| (*user, a.memory)).collect();
        let (Ok(used), Ok(free)) = (user_memory(), free_memory()) else {
            continue;
        };
        for user in over(&limits, &used, free, RESERVE.load(Ordering::Relaxed)) {
            eprintln!(
                "attempt user {user} stopped at {} MiB, {} MiB free",
                used[&user] >> 20,
                free >> 20
            );
            if let Err(error) = kill_user(user) {
                eprintln!("{error:#}");
            }
        }
    }
}

/// If the disk is nearly full, end the attempt that holds the most of it and drop its large files.
fn free_disk(attempts: &BTreeMap<u32, Attempt>, reserve: u64) -> Result<()> {
    let first = attempts.values().next().context("no attempt")?;
    if disk_space(&first.dirs[0])? >= reserve {
        return Ok(());
    }
    let size = |attempt: &Attempt| attempt.dirs.iter().map(|dir| large_files(dir, false)).sum();
    let sizes = attempts.iter().map(|(user, a)| (size(a), user, a));
    if let Some((size, user, attempt)) = sizes.max_by_key(|(size, ..): &(u64, _, _)| *size)
        && size > 0
    {
        eprintln!(
            "attempt user {user} stopped, the disk is full and it holds {} MiB",
            size >> 20
        );
        kill_user(*user)?;
        attempt
            .dirs
            .iter()
            .for_each(|dir| _ = large_files(dir, true));
    }
    Ok(())
}

fn disk_space(path: &Path) -> Result<u64> {
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: a valid path and a buffer of the right type.
    let space = unsafe {
        let mut space = std::mem::zeroed::<libc::statvfs>();
        check(libc::statvfs(path.as_ptr(), &mut space))?;
        space
    };
    Ok(space.f_bavail * space.f_frsize)
}

/// Bytes on disk in files above `KEPT`, without following links. Files can vanish meanwhile.
fn large_files(dir: &Path, remove: bool) -> u64 {
    let mut total = 0;
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            total += large_files(&entry.path(), remove);
        } else if meta.is_file() && meta.blocks() * 512 > KEPT {
            total += meta.blocks() * 512;
            if remove {
                _ = fs::remove_file(entry.path());
            }
        }
    }
    total
}

/// Attempts over their own limit, or the largest one if the machine runs out.
fn over(
    limits: &BTreeMap<u32, u64>,
    used: &BTreeMap<u32, u64>,
    free: u64,
    reserve: u64,
) -> Vec<u32> {
    let size = |user: &u32| used.get(user).copied().unwrap_or(0);
    let mut over: Vec<u32> = limits
        .iter()
        .filter(|(user, limit)| size(user) > **limit)
        .map(|(user, _)| *user)
        .collect();
    if over.is_empty() && free < reserve {
        over.extend(
            limits
                .keys()
                .copied()
                .max_by_key(size)
                .filter(|user| size(user) > 0),
        );
    }
    over
}

/// Of the machine, or of this container if it has a limit of its own and that leaves less.
fn free_memory() -> Result<u64> {
    let machine = fs::read_to_string("/proc/meminfo")?
        .lines()
        .find_map(|line| kib(line, "MemAvailable:"))
        .context("no MemAvailable in /proc/meminfo")?;
    let read = |name| fs::read_to_string(Path::new("/sys/fs/cgroup").join(name)).ok();
    let container = (|| {
        headroom(
            &read("memory.max")?,
            &read("memory.current")?,
            &read("memory.stat")?,
        )
    })();
    Ok(container.map_or(machine, |free| free.min(machine)))
}

/// What a container can still use. The kernel drops cached files when it needs the space.
fn headroom(max: &str, current: &str, stat: &str) -> Option<u64> {
    let max: u64 = max.trim().parse().ok()?; // "max" is no limit
    let cached: u64 = stat
        .lines()
        .filter_map(|line| {
            let (name, size) = line.split_once(' ')?;
            ["active_file", "inactive_file"]
                .contains(&name)
                .then(|| size.parse::<u64>().ok())?
        })
        .sum();
    let used = current.trim().parse::<u64>().ok()?.saturating_sub(cached);
    Some(max.saturating_sub(used))
}

fn kib(line: &str, name: &str) -> Option<u64> {
    let size = line.strip_prefix(name)?.trim().strip_suffix("kB")?;
    Some(size.trim().parse::<u64>().ok()? << 10)
}

/// Memory of every user's processes that only ends with them. Mapped files do not count.
pub fn user_memory() -> Result<BTreeMap<u32, u64>> {
    let mut total = BTreeMap::new();
    for entry in fs::read_dir("/proc")?.flatten() {
        // A process can end between these calls.
        if entry.file_name().as_bytes()[0].is_ascii_digit()
            && let Ok(meta) = entry.metadata()
            && let Ok(status) = fs::read_to_string(entry.path().join("status"))
        {
            *total.entry(meta.uid()).or_default() += status
                .lines()
                .filter_map(|line| kib(line, "RssAnon:").or_else(|| kib(line, "RssShmem:")))
                .sum::<u64>();
        }
    }
    Ok(total)
}

/// A process of this user signals all of its processes in one call, so none can fork away.
pub fn kill_user(user: u32) -> Result<()> {
    let mut kill = Command::new("/proc/self/exe");
    // SAFETY: system calls only, and the child exits before it would run a program.
    unsafe {
        kill.pre_exec(move || {
            become_user(user)?;
            libc::kill(-1, libc::SIGKILL);
            libc::_exit(0)
        });
    }
    // The child exits without an exec, which reads as success here.
    kill.spawn()
        .with_context(|| format!("stop the processes of user {user}"))?
        .wait()?;
    Ok(())
}

/// Change the owner of a tree without following links out of it.
pub fn give(path: &Path, user: u32) -> Result<()> {
    let change = |path: &Path| {
        std::os::unix::fs::lchown(path, Some(user), Some(user))
            .with_context(|| format!("change the owner of {}", path.display()))
    };
    change(path)?;
    let mut open = vec![path.to_path_buf()];
    while let Some(dir) = open.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            change(&entry.path())?;
            if entry.file_type()?.is_dir() {
                open.push(entry.path());
            }
        }
    }
    Ok(())
}

/// Let other users pass through the parents of `path`. They still cannot list them.
pub fn allow_traversal(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for dir in path.ancestors().skip(1) {
        let mode = fs::metadata(dir)?.permissions().mode();
        if mode & 0o001 == 0 {
            fs::set_permissions(dir, fs::Permissions::from_mode(mode | 0o001))
                .with_context(|| format!("open {} for traversal", dir.display()))?;
        }
    }
    Ok(())
}

pub fn is_root() -> bool {
    // SAFETY: no arguments and no failure.
    unsafe { libc::geteuid() == 0 }
}

pub fn check(result: i32) -> std::io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(Error::last_os_error())
    }
}

/// For the child side of a fork only: `kill` and the raw user calls act on the caller.
pub fn become_user(user: u32) -> std::io::Result<()> {
    // SAFETY: these take plain numbers, and the forked child has one thread.
    unsafe {
        check(libc::setgroups(0, std::ptr::null()))?;
        check(libc::setresgid(user, user, user))?;
        check(libc::setresuid(user, user, user))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_watchdog_ends_an_attempt_over_its_limit_or_the_largest_one_when_memory_runs_out() {
        let limits = BTreeMap::from([(1, 10), (2, 10), (3, 10)]);
        let used = BTreeMap::from([(1, 4), (2, 11), (3, 9), (0, 99)]);
        assert_eq!(over(&limits, &used, 3, 3), [2]);
        assert_eq!(over(&limits, &used, 0, 3), [2]);
        let used = BTreeMap::from([(1, 4), (3, 9), (0, 99)]);
        assert_eq!(over(&limits, &used, 3, 3), [0; 0]);
        assert_eq!(over(&limits, &used, 0, 3), [3]);
        // Nothing to gain from an attempt that holds no memory.
        assert_eq!(over(&limits, &BTreeMap::from([(0, 99)]), 0, 3), [0; 0]);
    }

    /// Two processes, as in a run: this one has the workers, and it starts itself again with the audit.
    /// Both take memory as short long before it is.
    #[test]
    #[ignore = "requires root, as in the First Proof image"]
    fn workers_make_room_for_the_audit_of_a_finished_proof() {
        const NAME: &str = "confine::tests::workers_make_room_for_the_audit_of_a_finished_proof";
        const GIB: u64 = 1 << 30;
        let dir = tempfile::tempdir().unwrap();
        let hog = |gib: f64| {
            let user = attempt_user(32 * GIB, &[dir.path()]);
            let code = format!(
                "import time\nheld = []\nfor _ in range({}):\n    held.append(b'1' * (1 << 26))\n    \
                 time.sleep(0.1)\ntime.sleep(8)",
                (gib * 16.) as u32
            );
            let mut hog = Command::new("python3");
            hog.args(["-I", "-c", &code]);
            // SAFETY: system calls only.
            unsafe { hog.pre_exec(move || become_user(user)) };
            hog.spawn().unwrap()
        };
        if let Ok(free) = std::env::var("AUDIT_FREE") {
            keep_free(free.parse::<u64>().unwrap() - 5 * GIB);
            assert!(hog(2.5).wait().unwrap().success(), "the audit ended early");
            return;
        }
        let free = free_memory().unwrap();
        keep_free(free - 3 * GIB);
        let workers = [0.7; 4].map(hog);
        let audit = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", NAME])
            .env("AUDIT_FREE", free.to_string())
            .status()
            .unwrap();
        let ended = workers.map(|mut worker| !worker.wait().unwrap().success());
        keep_free(3 * GIB);
        assert!(audit.success());
        assert!(ended.contains(&true), "memory never ran short");
    }

    #[test]
    fn a_container_limit_counts_without_the_cached_files() {
        let stat = "anon 50\nfile 30\nactive_file 10\ninactive_file 20\n";
        assert_eq!(headroom("100\n", "80\n", stat), Some(50));
        assert_eq!(headroom("100\n", "150\n", stat), Some(0));
        assert_eq!(headroom("max\n", "80\n", stat), None);
    }

    #[test]
    fn a_full_disk_costs_the_largest_attempt_its_large_files() {
        let dir = tempfile::tempdir().unwrap();
        let (small, large) = (dir.path().join("small"), dir.path().join("large"));
        for (root, size) in [(&small, 2), (&large, 3)] {
            fs::create_dir_all(root.join("deep")).unwrap();
            fs::write(root.join("Solution.lean"), "theorem").unwrap();
            fs::write(root.join("deep/a.olean"), vec![1; size * KEPT as usize]).unwrap();
        }
        let link = large.join("link");
        std::os::unix::fs::symlink(small.join("deep/a.olean"), link).unwrap();
        // No process has these users, and only root could become one of them.
        let attempts = [(1 << 30, small.clone()), ((1 << 30) + 1, large.clone())]
            .map(|(user, dir)| {
                (
                    user,
                    Attempt {
                        memory: 0,
                        dirs: vec![dir],
                    },
                )
            })
            .into();
        free_disk(&attempts, 0).unwrap();
        assert!(large_files(&large, false) >= 3 * KEPT);
        if is_root() {
            free_disk(&attempts, u64::MAX).unwrap();
        } else {
            free_disk(&attempts, u64::MAX).unwrap_err();
            assert!(large_files(&large, true) >= 3 * KEPT);
        }
        assert_eq!(large_files(&large, false), 0);
        assert!(large.join("Solution.lean").exists() && small.join("deep/a.olean").exists());
    }

    #[test]
    fn memory_is_added_up_per_user() {
        let me = fs::metadata("/proc/self").unwrap().uid();
        let held = std::hint::black_box(vec![1u8; 4 << 20]);
        assert!(user_memory().unwrap()[&me] > held.len() as u64 / 2);
        assert!(free_memory().unwrap() > 0);
    }
}
