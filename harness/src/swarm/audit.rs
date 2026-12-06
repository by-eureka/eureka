//! Compile one release closure, then kernel-replay only its frozen objects in a fresh sandbox.
//! Audit.lean comes from facebookresearch/autoform-bot at 00933ba4744655036f777ce15c14e216bf5b8d8c.
use super::{Plan, Report, Task, candidate_bytes, checkpoint, digest, snapshot};
use anyhow::{Context, Result, ensure};
use clap::Parser;
use harness::{
    runtime,
    sandbox::{Sandbox, SandboxSpec},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use worktrees::{RelPath, read_beneath};

mod impact;
pub(super) mod speculation;

const CHECKER: &str = concat!(
    include_str!("autoform/Audit.lean"),
    "\n",
    include_str!("Statement.lean"),
    "\n",
    include_str!("Observe.lean")
);
const TOOLCHAIN: &str = include_str!("../../../examples/core/lean-toolchain");
const MAX_OBJECT: u64 = 128 << 20;

#[derive(Parser)]
/// Audit a frozen set of Lean modules, their named theorems and their compiled dependencies.
pub struct Audit {
    #[arg(long)]
    repo: PathBuf,
    #[arg(long)]
    plan: PathBuf,
    #[arg(long)]
    run: PathBuf,
    #[arg(long)]
    packages: PathBuf,
    /// Roots to publish, repeated as needed. Defaults to the whole plan.
    #[arg(long)]
    task: Vec<String>,
    /// New directory for the frozen objects, checker inputs and receipt.
    #[arg(long)]
    output: PathBuf,
    /// Independently prepared source decisions to check against individual advertised claims.
    #[arg(long)]
    decision: Vec<PathBuf>,
    /// Return failure if any selected claim lacks a current faithful judgment.
    #[arg(long)]
    require_reviews: bool,
    /// Compare declaration and import evidence with an earlier strict release audit.
    #[arg(long)]
    previous: Option<PathBuf>,
}

fn closure<'a>(plan: &'a Plan, roots: &[String]) -> Result<BTreeMap<String, &'a Task>> {
    let by_id: BTreeMap<_, _> = plan.tasks.iter().map(|t| (t.id.as_str(), t)).collect();
    let mut todo = if roots.is_empty() {
        by_id.keys().map(|id| id.to_string()).collect()
    } else {
        roots.to_vec()
    };
    let mut result = BTreeMap::new();
    while let Some(id) = todo.pop() {
        let t = *by_id
            .get(id.as_str())
            .with_context(|| format!("unknown task {id}"))?;
        if result.insert(id, t).is_none() {
            todo.extend(t.imports.iter().cloned())
        }
    }
    Ok(result)
}

#[derive(Serialize, Deserialize)]
pub(super) struct Observed {
    pub(super) declarations: Vec<Declaration>,
    imports: BTreeMap<String, Vec<String>>,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Declaration {
    pub(super) module: String,
    pub(super) name: String,
    kind: String,
    public: bool,
    universes: Vec<String>,
    axioms: Vec<String>,
    #[serde(rename = "type")]
    pub(super) signature: String,
    pub(super) body: Option<String>,
    pub(super) type_uses: Vec<String>,
    pub(super) body_uses: Vec<String>,
}
fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, bytes)?;
    Ok(())
}
async fn checked(spec: &SandboxSpec, root: &Path, label: &str, argv: &[&str]) -> Result<String> {
    let sandbox = Sandbox::create(spec, label, root).await?;
    let result = sandbox.timed_command(argv, Duration::from_secs(600)).await;
    sandbox.close().await?;
    let log = result?;
    ensure!(
        log.ends_with("--- exit status: 0 ---"),
        "{label} failed: {log}"
    );
    Ok(log)
}
fn spec(packages: PathBuf, image: &str, root: &Path) -> SandboxSpec {
    SandboxSpec {
        image: image.into(),
        packages,
        tapis: None,
        network: "none".into(),
        run_id: format!(
            "swarm-audit-{}",
            root.file_name().unwrap().to_string_lossy()
        ),
        memory_mib: 4096,
        cpus: 2.,
        pids: 256,
        env: runtime::env(),
    }
}
fn module(id: &str) -> String {
    format!("Proofs.Accepted.{id}")
}

enum Policy<'a> {
    Strict,
    Open(&'a Value),
    Inspect,
}
struct Package {
    sources: BTreeMap<String, Vec<u8>>,
    targets: BTreeMap<String, Vec<String>>,
}
impl Package {
    fn select(selected: &BTreeMap<String, &Task>, run: &Path, report: &Report) -> Result<Self> {
        let mut sources = BTreeMap::new();
        let mut targets = BTreeMap::new();
        let mut seen = BTreeSet::new();
        for (id, t) in selected {
            let r = &report.tasks[id];
            ensure!(
                matches!(
                    (t.contract.is_some(), r.status),
                    (true, super::Status::Verified) | (false, super::Status::Reported)
                ),
                "unfinished release module {id}"
            );
            let ev = r.evidence.as_ref().context("missing evidence")?;
            sources.insert(id.clone(), candidate_bytes(run, &ev.candidate)?);
            for n in t.targets() {
                ensure!(
                    seen.insert(n.clone()),
                    "duplicate advertised declaration {n} in release"
                );
            }
            targets.insert(id.clone(), t.targets());
        }
        Ok(Self { sources, targets })
    }

    async fn check(
        &self,
        plan: &Plan,
        spec: &SandboxSpec,
        frozen: &Path,
        policy: Policy<'_>,
        groups: &[Vec<String>],
    ) -> Result<(Observed, Value)> {
        let build = tempfile::tempdir()?;
        let root = build.path();
        let mut sources = BTreeMap::new();
        for (id, bytes) in &self.sources {
            let path = format!("Proofs/Accepted/{id}.lean");
            publish(&root.join(&path), bytes)?;
            sources.insert(path, digest(bytes));
        }
        let ids: Vec<_> = self.sources.keys().cloned().collect();
        let imports = super::import_header("Accepted", &ids);
        publish(&root.join("Proofs.lean"), imports.as_bytes())?;
        sources.insert("Proofs.lean".into(), digest(imports.as_bytes()));
        publish(
            &root.join("lakefile.toml"),
            plan.profile.lakefile().as_bytes(),
        )?;
        publish(
            &root.join("lake-manifest.json"),
            plan.profile.manifest().as_bytes(),
        )?;
        publish(&root.join("lean-toolchain"), TOOLCHAIN.as_bytes())?;
        runtime::validate_packages(root, &spec.packages)?;
        checked(spec, root, "build", &["lake", "build", "+Proofs"]).await?;

        for (path, hash) in &sources {
            ensure!(
                digest(&read_beneath(root, &RelPath::new(path)?, MAX_OBJECT)?) == *hash,
                "release source {path} changed during build"
            );
        }
        let mut modules = vec![vec!["Proofs".to_owned()]];
        modules.extend(
            ids.iter()
                .map(|id| vec!["Proofs".into(), "Accepted".into(), id.clone()]),
        );
        let mut objects = BTreeMap::new();
        for name in &modules {
            for extension in ["olean", "olean.private", "olean.server"] {
                let file = format!("{}.{extension}", name.join("/"));
                let path = format!(".lake/build/lib/lean/{file}");
                if extension != "olean" && !root.join(&path).try_exists()? {
                    continue;
                }
                let bytes = read_beneath(root, &RelPath::new(&path)?, MAX_OBJECT)
                    .with_context(|| format!("copy compiled module {file}"))?;
                publish(&frozen.join("objects").join(&file), &bytes)?;
                objects.insert(file, digest(&bytes));
            }
        }
        let mut targets = Vec::new();
        for (id, names) in &self.targets {
            for n in names {
                targets.push(json!([
                    n.split('.').collect::<Vec<_>>(),
                    id,
                    "proved",
                    false
                ]));
            }
        }
        checkpoint(&frozen.join("modules.json"), &modules)?;
        checkpoint(&frozen.join("targets.json"), &targets)?;
        let marker = match policy {
            Policy::Strict => "kernel trust clean (",
            Policy::Open(table) => {
                checkpoint(&frozen.join("open.json"), table)?;
                "kernel trust clean except declared open statements ("
            }
            Policy::Inspect => {
                checkpoint(&frozen.join("inspect.json"), &true)?;
                "statement inventory requested"
            }
        };
        checkpoint(&frozen.join("groups.json"), &groups)?;
        publish(&frozen.join("Audit.lean"), CHECKER.as_bytes())?;
        let manifest: Value = serde_json::from_str(plan.profile.manifest())?;
        let mut paths = vec!["/work/objects".to_string()];
        for dep in manifest["packages"]
            .as_array()
            .context("invalid pinned manifest")?
        {
            let name = dep["name"].as_str().context("invalid package name")?;
            paths.push(format!("/work/.lake/packages/{name}/.lake/build/lib/lean"));
        }
        let lean_path = format!("AUTOFORM_AUDIT_LEAN_PATH={}", paths.join(":"));
        let log = checked(
            spec,
            frozen,
            "kernel",
            &[
                "env",
                "-u",
                "LEAN_PATH",
                &lean_path,
                "LEAN_ABORT_ON_PANIC=1",
                "lean",
                "Audit.lean",
            ],
        )
        .await?;
        let success = log
            .lines()
            .find(|line| line.starts_with(marker))
            .context("kernel audit omitted its completion record")?;
        let raw = read_beneath(frozen, &RelPath::new("observed.json")?, MAX_OBJECT)?;
        let raw: Value = serde_json::from_slice(&raw)?;
        let mut observed = Observed {
            declarations: serde_json::from_value(raw["declarations"].clone())?,
            imports: serde_json::from_value::<Vec<(String, Vec<String>)>>(raw["imports"].clone())?
                .into_iter()
                .collect(),
        };
        for d in &mut observed.declarations {
            d.signature = digest(&serde_json::to_vec(&(&d.universes, &d.signature))?);
            d.body = d.body.as_deref().map(|s| digest(s.as_bytes()));
        }
        observed
            .declarations
            .sort_by(|a, b| (&a.module, &a.name).cmp(&(&b.module, &b.name)));
        let by_name = observed.index()?;
        for (id, names) in &self.targets {
            for name in names {
                ensure!(
                    by_name
                        .get(name.as_str())
                        .is_some_and(|d| d.public && d.kind == "theorem" && d.module == module(id)),
                    "advertised theorem {name} absent from expected module {id}"
                );
            }
        }
        checkpoint(&frozen.join("observed.json"), &observed)?;
        let receipt = json!({"schema":1,"kernel":success,"image_id":spec.image,"toolchain":TOOLCHAIN.trim(),
            "library_manifest_sha256":digest(plan.profile.manifest().as_bytes()),"checker_sha256":digest(CHECKER.as_bytes()),
            "open_evidence":log.lines().filter(|l| l.starts_with("conditional:") || l.starts_with("open statement (")).collect::<Vec<_>>(),
            "sources":sources,"objects":objects,"artifact_sha256":digest(&serde_json::to_vec(&objects)?),
            "observed_sha256":digest(&fs::read(frozen.join("observed.json"))?), "targets":self.targets});
        Ok((observed, receipt))
    }
}

impl Audit {
    pub async fn run(self) -> Result<()> {
        let (plan, hash) = Plan::load(&self.plan, &self.repo)?;
        let lock = fs::File::open(self.run.join("swarm.lock"))?;
        lock.try_lock_shared().context("coordinator active")?;
        let report = snapshot(&self.run.join("report.json"), &plan, hash.clone())?;
        let selected = closure(&plan, &self.task)?;
        let package = Package::select(&selected, &self.run, &report)?;
        ensure!(!self.output.try_exists()?, "output already exists");
        let parent = self
            .output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let temp = tempfile::tempdir_in(parent)?;
        let spec = spec(
            self.packages.canonicalize()?,
            report.image_id.as_deref().context("missing image")?,
            temp.path(),
        );
        let groups: Vec<_> = package
            .targets
            .values()
            .flatten()
            .map(|n| vec![n.clone()])
            .collect();
        let (observed, mut receipt) = package
            .check(&plan, &spec, temp.path(), Policy::Strict, &groups)
            .await?;
        let packets = blind_packets(temp.path(), &plan, &groups)?;
        let blind: BTreeMap<_, _> = groups
            .iter()
            .zip(packets)
            .map(|(names, p)| (names[0].as_str(), p))
            .collect();
        let baseline = Package::contracts(&selected);
        if !baseline.sources.is_empty() {
            let temp_baseline = tempfile::tempdir()?;
            let table = baseline.open_rows(&plan, &baseline.targets.keys().cloned().collect());
            let (expected, _) = baseline
                .check(
                    &plan,
                    &spec,
                    temp_baseline.path(),
                    Policy::Open(&table),
                    &[],
                )
                .await?;
            observed.assert_statements(&expected, baseline.targets.values().flatten())?;
            receipt["baseline_targets"] = json!(baseline.targets);
        }
        let sources = super::assessment::source_hashes(&self.repo, &plan, &selected)?;
        receipt["claim_source_sha256"] = json!(sources);
        if let Some(previous) = &self.previous {
            receipt["impact"] = impact::compare(previous, &observed, &receipt)?;
        }
        let reviews = super::assessment::summarize(&sources, &blind, &selected, &self.decision)?;
        let mut unclassified = Vec::new();
        let mut graph = BTreeMap::new();
        for (id, t) in &selected {
            let owner = module(id);
            for name in &t.supporting {
                ensure!(
                    observed
                        .declarations
                        .iter()
                        .any(|d| d.name == *name && d.module == owner),
                    "supporting declaration {name} absent from {id}"
                );
            }
            unclassified.extend(
                observed
                    .declarations
                    .iter()
                    .filter(|d| {
                        d.public
                            && d.kind == "theorem"
                            && d.module == owner
                            && !t.supporting.contains(&d.name)
                            && !package.targets[id].contains(&d.name)
                    })
                    .map(|d| json!({"task":id,"name":d.name})),
            );
            let used = observed.imports[&owner]
                .iter()
                .filter_map(|m| m.strip_prefix("Proofs.Accepted."))
                .collect::<BTreeSet<_>>();
            let declared = t
                .imports
                .iter()
                .map(String::as_str)
                .collect::<BTreeSet<_>>();
            graph.insert(id,json!({"declared":declared,"observed":used,"unexpected":used.difference(&declared).collect::<Vec<_>>(),"unused":declared.difference(&used).collect::<Vec<_>>() }));
        }
        let faithful = reviews
            .values()
            .flat_map(|claims| claims.values())
            .all(|v| v == "faithful");
        receipt["plan_sha256"] = json!(hash);
        receipt["revision"] = json!(plan.revision);
        receipt["claim_reviews"] = json!(reviews);
        receipt["all_claims_faithful"] = json!(faithful);
        receipt["unclassified_public_theorems"] = json!(unclassified);
        receipt["imports"] = json!(graph);
        let planned: BTreeMap<_, _> = plan
            .tasks
            .iter()
            .map(|t| (&t.id, t.targets().len()))
            .collect();
        receipt["coverage"]=json!(plan.coverage.iter().map(|area|{
            let claims:Vec<_>=area.obligations.iter().filter_map(|id|reviews.get(id)).flat_map(|r|r.values()).collect();
            let planned_claims:usize=area.obligations.iter().map(|id|planned[id]).sum();
            let unfinished:Vec<_>=area.obligations.iter().filter(|id|!report.tasks[*id].status.complete()).collect();
            json!({"area":area.area,"disposition":area.disposition,"rationale":area.rationale,"obligations":area.obligations,
                "planned_claims":planned_claims,"unfinished_tasks":unfinished,
                "selected_claims":claims.len(),"faithful":claims.iter().filter(|v|v.as_str()=="faithful").count()})
        }).collect::<Vec<_>>());
        checkpoint(&temp.path().join("audit.json"), &receipt)?;
        fs::create_dir(&self.output)?;
        fs::rename(temp.path(), &self.output)?;
        println!(
            "{}; {} advertised claims; {}",
            receipt["kernel"].as_str().unwrap(),
            package.targets.values().map(Vec::len).sum::<usize>(),
            self.output.display()
        );
        ensure!(
            !self.require_reviews || faithful,
            "release has outstanding source reviews"
        );
        Ok(())
    }
}

impl Package {
    fn contracts(selected: &BTreeMap<String, &Task>) -> Self {
        let mut sources = BTreeMap::new();
        let mut targets = BTreeMap::new();
        for (id, t) in selected {
            if let Some(c) = &t.contract {
                sources.insert(
                    id.clone(),
                    format!("{}{}", super::import_header("Accepted", &t.imports), c.text)
                        .into_bytes(),
                );
                targets.insert(id.clone(), t.targets());
            }
        }
        Self { sources, targets }
    }
    fn open_rows(&self, plan: &Plan, open: &BTreeSet<String>) -> Value {
        let mut rows = Vec::new();
        for (id, targets) in &self.targets {
            let mut todo = vec![id.clone()];
            let mut seen = BTreeSet::new();
            let mut allowed = Vec::new();
            while let Some(dep) = todo.pop() {
                if !seen.insert(dep.clone()) {
                    continue;
                }
                if open.contains(&dep) {
                    allowed.extend(
                        self.targets[&dep]
                            .iter()
                            .map(|n| n.split('.').collect::<Vec<_>>()),
                    );
                }
                todo.extend(
                    plan.tasks
                        .iter()
                        .find(|t| t.id == dep)
                        .unwrap()
                        .imports
                        .iter()
                        .cloned(),
                );
            }
            for n in targets {
                rows.push(json!([
                    n.split('.').collect::<Vec<_>>(),
                    id,
                    open.contains(id),
                    allowed,
                    if open.contains(id) {
                        "stated"
                    } else {
                        "proved"
                    },
                    false
                ]));
            }
        }
        json!(rows)
    }
}
impl Observed {
    fn index(&self) -> Result<BTreeMap<&str, &Declaration>> {
        let mut index = BTreeMap::new();
        for d in &self.declarations {
            ensure!(
                index.insert(d.name.as_str(), d).is_none(),
                "ambiguous declaration {} in release",
                d.name
            );
        }
        Ok(index)
    }
    fn assert_statements<'a>(
        &self,
        baseline: &Observed,
        names: impl IntoIterator<Item = &'a String>,
    ) -> Result<()> {
        let actual = self.index()?;
        let original = baseline.index()?;
        let mut todo: Vec<_> = names
            .into_iter()
            .map(|n| (n.as_str(), n.as_str()))
            .collect();
        let mut seen = BTreeSet::new();
        while let Some((name, n)) = todo.pop() {
            if !seen.insert(n) {
                continue;
            }
            let Some(base) = original.get(n) else {
                ensure!(
                    !actual.contains_key(n),
                    "contract {name}: library constant {n} changed ownership"
                );
                continue;
            };
            let d = actual
                .get(n)
                .with_context(|| format!("contract {name}: missing definition {n}"))?;
            ensure!(
                base.module == d.module
                    && base.kind == d.kind
                    && base.signature == d.signature
                    && base.type_uses == d.type_uses,
                "contract {name}: elaborated type or declaration kind changed at {n}"
            );
            todo.extend(base.type_uses.iter().map(|n| (name, n.as_str())));
            if base.kind != "theorem" {
                ensure!(
                    base.body == d.body,
                    "contract {name}: definition body changed at {n}"
                );
                todo.extend(base.body_uses.iter().map(|n| (name, n.as_str())));
            }
        }
        Ok(())
    }
}

fn blind_packets(root: &Path, plan: &Plan, groups: &[Vec<String>]) -> Result<Vec<Value>> {
    let mut packets: Vec<Value> = serde_json::from_slice(&read_beneath(
        root,
        &RelPath::new("blind.json")?,
        MAX_OBJECT,
    )?)?;
    ensure!(
        packets.len() == groups.len(),
        "incomplete statement inventory"
    );
    for (packet, names) in packets.iter_mut().zip(groups) {
        ensure!(
            packet["targets"] == json!(names)
                && packet["declarations"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty()),
            "incomplete statement extraction"
        );
        packet["lean_toolchain"] = json!(TOOLCHAIN.trim());
        packet["library_manifest_sha256"] = json!(digest(plan.profile.manifest().as_bytes()));
    }
    Ok(packets)
}
pub(super) async fn readback(
    plan: &Plan,
    task: &Task,
    report: &Report,
    run: &Path,
    packages: &Path,
    names: Vec<String>,
    accept: bool,
) -> Result<Value> {
    let selected = closure(plan, std::slice::from_ref(&task.id))?;
    let mut package = if task.contract.is_some() {
        ensure!(
            report.tasks[&task.id].status == super::Status::Verified,
            "unverified contract"
        );
        Package::contracts(&selected)
    } else {
        Package::select(&selected, run, report)?
    };
    package.targets.insert(task.id.clone(), names.clone());
    let temp = tempfile::tempdir()?;
    let spec = spec(
        packages.canonicalize()?,
        report.image_id.as_deref().context("missing pinned image")?,
        temp.path(),
    );
    let groups = [names];
    let policy = if accept && task.contract.is_none() {
        Policy::Strict
    } else {
        Policy::Inspect
    };
    package
        .check(plan, &spec, temp.path(), policy, &groups)
        .await?;
    Ok(blind_packets(temp.path(), plan, &groups)?.remove(0))
}
