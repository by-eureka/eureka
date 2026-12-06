//! Portable source review packets and accounting across all attempts in a stopped run.
use super::{
    Plan, Report, Status, Task, candidate_bytes, checkpoint, digest, import_header,
    imported_modules, retry_candidate, snapshot,
};
use anyhow::{Context, Result, ensure};
use clap::Parser;
use harness::responses::Usage;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

/// Export a reviewable Lean project for each finished assignment and account for retries.
#[derive(Parser)]
pub struct Review {
    #[arg(long)]
    repo: PathBuf,
    #[arg(long)]
    plan: PathBuf,
    #[arg(long)]
    run: PathBuf,
    /// New directory for the index and projects. No model or Docker required.
    #[arg(long)]
    output: PathBuf,
    /// Independently replay reported models and unfinished saved drafts with the pinned, sandboxed Lake checker.
    #[arg(long)]
    check_models: bool,
    /// Pinned, prepared Lake packages for Mathlib draft replays.
    #[arg(long, requires = "check_models")]
    packages: Option<PathBuf>,
    /// Maximum simultaneous replays (one systemd service per project).
    #[arg(long, default_value_t = 2, requires = "check_models")]
    jobs: usize,
}

#[derive(Debug, Deserialize, Serialize)]
struct Attempt {
    turns: usize,
    usage: Usage,
    termination: String,
    status: String,
}

#[derive(Default, Serialize)]
struct Totals {
    attempts: usize,
    retry_attempts: usize,
    by_role: BTreeMap<String, BTreeMap<String, Usage>>,
    missing_receipts: usize,
    turns: usize,
    usage: Usage,
    terminations: BTreeMap<String, usize>,
    verified_contracts: usize,
    verified_theorems: usize,
    reported_models: usize,
    unfinished_tasks: usize,
}

fn directories(path: &Path) -> Result<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        ensure!(
            entry.file_type()?.is_dir(),
            "unexpected entry {}",
            entry.path().display()
        );
        dirs.push(entry.path());
    }
    dirs.sort();
    Ok(dirs)
}

fn worker_dir(attempt: &Path, store: &str) -> Result<Option<PathBuf>> {
    let path = attempt.join(store);
    if !path.try_exists()? {
        return Ok(None);
    }
    let pools = directories(&path)?;
    ensure!(pools.len() <= 1, "multiple pools for one swarm attempt");
    Ok(pools
        .first()
        .map(|p| p.join("attempts"))
        .filter(|p| p.is_dir()))
}

pub(super) fn failed_to_start(run: &Path, record: &super::Record) -> Result<bool> {
    let Some(attempt) = &record.attempt else {
        return Ok(false);
    };
    let Some(workers) = worker_dir(&run.join(attempt), "store")? else {
        return Ok(false);
    };
    let path = workers.join("attempt-000001/result.json");
    if !path.try_exists()? {
        return Ok(false);
    }
    let result: Attempt = serde_json::from_slice(&fs::read(path)?)?;
    Ok(result.termination == "startup_error" && result.turns == 0)
}

#[derive(Default, Serialize)]
struct AttemptHistory {
    workers: BTreeMap<String, Option<Attempt>>,
    recovery: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    findings: Option<serde_json::Value>,
}
type Histories = BTreeMap<String, BTreeMap<String, AttemptHistory>>;

fn histories(run: &Path, report: &Report, totals: &mut Totals) -> Result<Histories> {
    let mut histories: Histories = report
        .tasks
        .keys()
        .map(|id| (id.clone(), BTreeMap::new()))
        .collect();
    for path in directories(&run.join("attempts"))? {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .context("invalid attempt name")?;
        let (id, _) = name
            .rsplit_once('-')
            .context("unrecognized attempt directory")?;
        let attempts = histories.get_mut(id).context("attempt outside plan")?;
        let mut history = AttemptHistory::default();
        let flags = path.join("findings.json");
        if flags.try_exists()? {
            history.findings = Some(serde_json::from_slice(&fs::read(flags)?)?);
        }
        if let Some(folder) = worker_dir(&path, "recovery")? {
            let file = folder.join("reverification/result.json");
            if file.try_exists()? {
                let value: serde_json::Value = serde_json::from_slice(&fs::read(file)?)?;
                history.recovery = Some(
                    value["status"]
                        .as_str()
                        .context("invalid recovery receipt")?
                        .to_owned(),
                );
            }
        }
        if let Some(folder) = worker_dir(&path, "store")? {
            for worker in directories(&folder)? {
                let id = worker
                    .file_name()
                    .and_then(|s| s.to_str())
                    .context("invalid worker directory")?;
                let mut receipt = None;
                let result = worker.join("result.json");
                if result.try_exists()? {
                    let r: Attempt = serde_json::from_slice(&fs::read(result)?)?;
                    let route = worker.join("routing.json");
                    let model = if route.try_exists()? {
                        let v: serde_json::Value = serde_json::from_slice(&fs::read(route)?)?;
                        v["model"]
                            .as_str()
                            .context("invalid routing receipt")?
                            .to_string()
                    } else {
                        "unrecorded".to_owned()
                    };
                    let role = if id == "attempt-000001" {
                        "lead"
                    } else {
                        "helper"
                    };
                    totals
                        .by_role
                        .entry(role.to_owned())
                        .or_default()
                        .entry(model)
                        .or_default()
                        .add(&r.usage);
                    totals.turns += r.turns;
                    totals.usage.add(&r.usage);
                    *totals
                        .terminations
                        .entry(r.termination.clone())
                        .or_default() += 1;
                    receipt = Some(r);
                } else {
                    totals.missing_receipts += 1;
                }
                history.workers.insert(id.to_owned(), receipt);
            }
        }
        if history.workers.is_empty() && history.recovery.as_deref() != Some("verified") {
            totals.missing_receipts += 1;
        }
        totals.attempts += 1;
        totals.retry_attempts += usize::from(!attempts.is_empty());
        attempts.insert(name.to_owned(), history);
    }
    Ok(histories)
}

// Hash an unambiguous, sorted inventory. A previous review only applies if the
// prompt, pinned excerpts, imports, toolchain, targets and candidate still match.
pub(super) fn packet(
    out: &Path,
    run: &Path,
    repo: &Path,
    plan: &Plan,
    task: &Task,
    report: &Report,
    candidate: &Path,
) -> Result<String> {
    let dir = out.join(&task.id);
    fs::create_dir(&dir)?;
    let mut hashes = BTreeMap::new();
    let mut put = |name: &str, bytes: &[u8]| -> Result<()> {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, bytes)?;
        hashes.insert(name.to_owned(), digest(bytes));
        Ok(())
    };
    let mut source = String::new();
    for s in &task.sources {
        source.push_str(&s.excerpt(repo, &plan.revision)?.0);
    }
    put("source.txt", source.as_bytes())?;
    if !task.claims.is_empty() {
        put(
            "claims.txt",
            task.claim_context(repo, &plan.revision)?.as_bytes(),
        )?;
    }
    let mut observations = String::new();
    for obs in &task.observations {
        observations.push_str(&obs.excerpt(repo, &plan.revision)?.0);
    }
    put("observations.txt", observations.as_bytes())?;
    put(
        "statements.txt",
        super::statement_context(task, plan).as_bytes(),
    )?;
    put("assignment.json", &serde_json::to_vec_pretty(task)?)?;
    put("Proofs/Solution.lean", &candidate_bytes(run, candidate)?)?;
    for import in imported_modules(task, plan, report)? {
        put(
            &format!("Proofs/Accepted/{}.lean", import.id),
            &candidate_bytes(run, &import.evidence.candidate)?,
        )?;
        put(
            &format!("Proofs/Reference/{}.lean", import.id),
            import.reference.as_bytes(),
        )?;
    }
    if let Some(c) = &task.contract {
        let reference = format!("{}{}", import_header("Reference", &task.imports), c.text);
        put("Proofs/Challenge.lean", reference.as_bytes())?;
    }
    let names = task.targets();
    // Anchor each proof term, including its original universe parameters, in the
    // root exported by Lake. A type check alone does not reference its proof.
    let mut root = String::from("import Proofs.Solution\n");
    for (index, name) in names.iter().enumerate() {
        let name = harness::verify::quoted_name(name)?;
        use std::fmt::Write;
        writeln!(root, "#check (show Prop from type_of% @{name})")?;
        writeln!(
            root,
            "set_option linter.defProp false in\ndef EurekaReplay.target{index} := @{name}"
        )?;
    }
    put("Proofs.lean", root.as_bytes())?;
    let lakefile = plan
        .profile
        .lakefile()
        .replace(
            "[[lean_lib]]",
            "defaultTargets = [\"Proofs\"]\n\n[[lean_lib]]",
        )
        .replace(
            "name = \"Proofs\"",
            "name = \"Proofs\"\nroots = [\"Proofs\"]\nglobs = [\"Proofs\"]",
        );
    put("lakefile.toml", lakefile.as_bytes())?;
    put(
        "lean-toolchain",
        include_bytes!("../../../examples/core/lean-toolchain"),
    )?;
    put("lake-manifest.json", plan.profile.manifest().as_bytes())?;
    let hash = digest(&serde_json::to_vec(&hashes)?);
    checkpoint(
        &dir.join("packet.json"),
        &json!({"sha256":hash,"files":hashes,"targets":names}),
    )?;
    Ok(hash)
}

#[derive(Serialize)]
pub(super) struct Replay {
    pub(super) accepted: bool,
    exit_code: Option<i32>,
}

// This mode checks the submitted module under Lean's standard axioms. Only the
// separate comparator path can certify a proposal against an operator's contract.
fn replay(project: &Path, lake: &Path, packages: Option<&Path>) -> Result<Replay> {
    let log = fs::File::create(project.join("replay.log"))?;
    let mut command = std::process::Command::new("systemd-run");
    command
        .args([
            "--user",
            "--wait",
            "--pipe",
            "--quiet",
            "--collect",
            "--expand-environment=no",
            "--property=RuntimeMaxSec=600",
            "--property=MemoryMax=6G",
            "--working-directory",
        ])
        .arg(project.canonicalize()?)
        .args([
            "--",
            "env",
            "-u",
            "LAKE_CHECK_EXPORT",
            "-u",
            "COMPARATOR_BWRAP",
        ]);
    if let Some(packages) = packages {
        harness::runtime::validate_packages(project, packages)?;
        let dest = project.canonicalize()?.join(".lake/packages");
        fs::create_dir_all(&dest)?;
        command
            .args([
                "bwrap",
                "--die-with-parent",
                "--bind",
                "/",
                "/",
                "--dev-bind",
                "/dev",
                "/dev",
                "--ro-bind",
            ])
            .arg(packages)
            .arg(dest)
            .arg("--");
    }
    let result = command
        .arg(lake)
        .arg("check")
        .stdout(log.try_clone()?)
        .stderr(log)
        .status()
        .context("start sandboxed Lake replay")?;
    let built = project.join(".lake");
    if built.try_exists()? {
        fs::remove_dir_all(built)?;
    }
    Ok(Replay {
        accepted: result.success(),
        exit_code: result.code(),
    })
}

pub(super) fn check_projects(
    projects: &[PathBuf],
    jobs: usize,
    packages: Option<&Path>,
) -> Result<BTreeMap<String, Replay>> {
    if projects.is_empty() {
        return Ok(BTreeMap::new());
    }
    let lookup = std::process::Command::new("elan")
        .args(["which", "lake"])
        .env(
            "ELAN_TOOLCHAIN",
            include_str!("../../../examples/core/lean-toolchain").trim(),
        )
        .output()
        .context("resolve the pinned Lean toolchain")?;
    ensure!(
        lookup.status.success(),
        "could not resolve the pinned Lake executable"
    );
    let lake = PathBuf::from(std::str::from_utf8(&lookup.stdout)?.trim());
    ensure!(
        lake.is_absolute() && lake.is_file(),
        "invalid Lake executable"
    );
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut workers = Vec::new();
        for _ in 0..jobs.min(projects.len()) {
            workers.push(scope.spawn(|| -> Result<Vec<_>> {
                let mut results = Vec::new();
                while let Some(p) =
                    projects.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let id = p.file_name().unwrap().to_string_lossy().into_owned();
                    let result =
                        replay(p, &lake, packages).with_context(|| format!("replay {id}"))?;
                    eprintln!(
                        "{id}: {}",
                        if result.accepted {
                            "kernel accepted"
                        } else {
                            "replay failed"
                        }
                    );
                    results.push((id, result));
                }
                Ok(results)
            }));
        }
        let mut results = BTreeMap::new();
        for worker in workers {
            results.extend(
                worker
                    .join()
                    .map_err(|_| anyhow::anyhow!("replay worker panicked"))??,
            );
        }
        Ok(results)
    })
}

impl Review {
    pub fn write(self) -> Result<()> {
        ensure!(self.jobs > 0, "--jobs must be positive");
        let (plan, hash) = Plan::load(&self.plan.canonicalize()?, &self.repo)?;
        let lock = fs::File::open(self.run.join("swarm.lock"))?;
        lock.try_lock_shared()
            .context("pause the coordinator before exporting review packets")?;
        let report_path = self.run.join("report.json");
        ensure!(report_path.is_file(), "missing swarm report");
        let report = snapshot(&report_path, &plan, hash)?;
        ensure!(!self.output.try_exists()?, "output already exists");
        let parent = self
            .output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let scratch = tempfile::tempdir_in(parent)?;
        let mut totals = Totals::default();
        let history = histories(&self.run, &report, &mut totals)?;
        let mut tasks = BTreeMap::new();
        let mut projects = Vec::new();
        for task in &plan.tasks {
            let record = &report.tasks[&task.id];
            match record.status {
                Status::Reported => totals.reported_models += 1,
                Status::Verified => {
                    totals.verified_contracts += 1;
                    totals.verified_theorems += task
                        .contract
                        .as_ref()
                        .context("verified task lacks contract")?
                        .theorems
                        .len();
                }
                _ => totals.unfinished_tasks += 1,
            }
            let candidate = if record.status.complete() {
                Some(
                    record
                        .evidence
                        .as_ref()
                        .context("missing evidence")?
                        .candidate
                        .clone(),
                )
            } else if task.contract.is_none() {
                retry_candidate(&self.run, record)?
            } else {
                None
            };
            let hash = if let Some(path) = candidate {
                if self.check_models && task.contract.is_none() {
                    projects.push(scratch.path().join(&task.id));
                }
                Some(packet(
                    scratch.path(),
                    &self.run,
                    &self.repo,
                    &plan,
                    task,
                    &report,
                    &path,
                )?)
            } else {
                None
            };
            tasks.insert(
                &task.id,
                json!({"status":record.status,"packet_sha256":hash,"attempts":history[&task.id]}),
            );
        }
        let packages = self
            .packages
            .as_ref()
            .map(|p| p.canonicalize())
            .transpose()?;
        ensure!(
            projects.is_empty()
                || plan.profile.library == super::plan::Library::Core
                || packages.is_some(),
            "Mathlib draft replay needs --packages pointing to the pinned dependencies"
        );
        let replays = check_projects(&projects, self.jobs, packages.as_deref())?;
        let accepted = replays.values().filter(|r| r.accepted).count();
        checkpoint(
            &scratch.path().join("index.json"),
            &json!({
                "schema":1,"revision":report.revision,"plan_sha256":report.plan_sha256,"image_id":report.image_id,
                "totals":totals,"tasks":tasks,"module_replays":replays
            }),
        )?;
        // Reserve the destination exclusively; publish only the completed tree.
        fs::DirBuilder::new().mode(0o700).create(&self.output)?;
        fs::rename(scratch.path(), &self.output)?;
        println!("review index {}", self.output.join("index.json").display());
        ensure!(
            accepted == replays.len(),
            "{} module replay(s) failed; see the index and replay logs",
            replays.len() - accepted
        );
        Ok(())
    }
}
