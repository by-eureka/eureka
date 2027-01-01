//! Compile one release closure, then kernel-replay only its frozen objects in a fresh sandbox.
use anyhow::{Context, Result, ensure};
use clap::Parser;
use harness::campaign::{
    Report, Status, checkpoint, closure, import_header, module_file,
    plan::{Library, Plan, Task, digest},
    snapshot,
};
use harness::storage::{StagedDir, private_tempdir};
use harness::{
    confine, runtime,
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

pub(super) mod conditional;
mod impact;

const CHECKER: &str = concat!(
    include_str!("../probes/vendor/Audit.lean"),
    "\n",
    include_str!("../probes/Expression.lean"),
    "\n",
    include_str!("../probes/Statement.lean"),
    "\n",
    include_str!("../probes/Observe.lean")
);
const TOOLCHAIN: &str = include_str!("../../examples/core/lean-toolchain");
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
    /// Planning observation only. The body digest already covers this expression.
    #[serde(default, skip_serializing)]
    alias: Option<String>,
    /// The probe matched this entire proof to the copy in this module,
    /// up to references to structurally identical private definitions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shared_proof: Option<String>,
    pub(super) type_uses: Vec<String>,
    pub(super) body_uses: Vec<String>,
}

impl Declaration {
    fn same_proof(&self, other: &Self) -> bool {
        if self.body.is_none() || other.body.is_none() {
            return false;
        }
        if self.body == other.body {
            return self.body_uses == other.body_uses;
        }
        self.shared_proof.is_some() && self.shared_proof == other.shared_proof
    }
}

fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, bytes)?;
    Ok(())
}

/// Only sandbox diagnostics and declaration checks can be returned to a
/// planner. Host setup failures and filesystem errors stay with the operator.
#[derive(Debug)]
pub(crate) struct Rejection(String);

impl std::fmt::Display for Rejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Rejection {}

/// Generous, because a busy machine with 8 CPUs takes several times as long as an idle one.
const LIMIT: Duration = Duration::from_secs(3600);

async fn checked(spec: &SandboxSpec, root: &Path, label: &str, argv: &[&str]) -> Result<String> {
    let sandbox = Sandbox::create(spec, label, root).await?;
    let result = sandbox.timed_command(argv, LIMIT).await;
    sandbox.close().await?;
    let log = result?;
    if log.ends_with("--- exit status: 1 ---") {
        anyhow::bail!(Rejection(format!("{label} failed: {log}")));
    }
    ensure!(
        log.ends_with("--- exit status: 0 ---"),
        "{label} failed: {log}"
    );
    Ok(log)
}
fn spec(packages: PathBuf, image: &str, root: &Path, library: Library) -> SandboxSpec {
    SandboxSpec {
        image: image.into(),
        packages,
        tapis: None,
        tools: None,
        network: "none".into(),
        run_id: format!(
            "swarm-audit-{}",
            root.file_name().unwrap().to_string_lossy()
        ),
        // Replay checks every module of the proof in one process, on top of the
        // library. A proof with computed certificates needed 13.3 GiB, more than any
        // of its workers. This is only a limit, and here a finished proof is at stake.
        memory_mib: match library {
            Library::Core => 4096,
            Library::Mathlib | Library::TauCeti => 32 * 1024,
        },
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
                    (true, Status::Verified) | (false, Status::Reported)
                ),
                "unfinished release module {id}"
            );
            let ev = r.evidence.as_ref().context("missing evidence")?;
            sources.insert(id.clone(), ev.read(run)?);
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

    /// Reconstruct the portable Lake project from the same in-memory sources
    /// used for verification. The build sandbox cannot add files to the export.
    fn write_project(&self, plan: &Plan, root: &Path) -> Result<BTreeMap<String, String>> {
        let mut sources = BTreeMap::new();
        for (id, bytes) in &self.sources {
            let path = module_file(id);
            publish(&root.join(&path), bytes)?;
            sources.insert(path, digest(bytes));
        }
        let ids: Vec<_> = self.sources.keys().cloned().collect();
        let imports = import_header(&ids);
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
        Ok(sources)
    }

    async fn check(
        &self,
        plan: &Plan,
        spec: &SandboxSpec,
        frozen: &Path,
        policy: Policy<'_>,
        groups: &[Vec<String>],
    ) -> Result<(Observed, Value)> {
        let build = private_tempdir()?;
        let root = build.path();
        let sources = self.write_project(plan, root)?;
        let ids: Vec<_> = self.sources.keys().cloned().collect();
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
        // Relative to the project, which has another path in each kind of sandbox.
        let mut paths = vec!["objects".to_string()];
        for dep in manifest["packages"]
            .as_array()
            .context("invalid pinned manifest")?
        {
            let name = dep["name"].as_str().context("invalid package name")?;
            paths.push(format!(".lake/packages/{name}/.lake/build/lib/lean"));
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
        let raw = read_beneath(frozen, &RelPath::new("observed.json")?, MAX_OBJECT)
            .context("read kernel observations")?;
        let observed = Observed::from_probe(&raw)?;
        observed
            .check_targets(&self.targets)
            .map_err(|e| Rejection(e.to_string()))?;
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
        // When memory runs out, proof attempts should end before this does.
        confine::keep_free(1 << 30);
        let (plan, hash) = Plan::load(&self.plan, &self.repo)?;
        let lock = fs::File::open(self.run.join("swarm.lock"))?;
        lock.try_lock_shared().context("coordinator active")?;
        let report = snapshot(&self.run.join("report.json"), &plan, hash.clone())?;
        let selected = closure(&plan, &self.task)?;
        let package = Package::select(&selected, &self.run, &report)?;
        let temp = StagedDir::new(&self.output)?;
        let spec = spec(
            self.packages.canonicalize()?,
            report.image_id.as_deref().context("missing image")?,
            temp.path(),
            plan.profile.library,
        );
        // One audit can take up half of a small machine, so local ones wait for each other.
        let mut _turn = None;
        if spec.image == confine::LOCAL {
            let lock = fs::File::create(std::env::temp_dir().join("eureka-audit.lock"))?;
            lock.lock()?;
            _turn = Some(lock);
        }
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
            let temp_baseline = private_tempdir()?;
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
            let used = observed.task_imports(id)?;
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
        let exported = package.write_project(&plan, &temp.path().join("project"))?;
        ensure!(
            json!(exported) == receipt["sources"],
            "exported sources differ from audited inputs"
        );
        checkpoint(&temp.path().join("audit.json"), &receipt)?;
        temp.publish()?;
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
            if let Some(reference) = t.contract_source() {
                sources.insert(id.clone(), reference.into_bytes());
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
    fn task_imports(&self, id: &str) -> Result<BTreeSet<&str>> {
        Ok(self
            .imports
            .get(&module(id))
            .with_context(|| format!("missing import inventory for {id}"))?
            .iter()
            .filter_map(|name| name.strip_prefix("Proofs.Accepted."))
            .collect())
    }

    /// The probe emits imports as pairs. Deserialize the potentially large
    /// proof tables directly instead of building a second JSON tree.
    fn from_probe(bytes: &[u8]) -> Result<Self> {
        #[derive(Deserialize)]
        struct Inventory {
            declarations: Vec<Declaration>,
            imports: Vec<(String, Vec<String>)>,
        }
        let Inventory {
            mut declarations,
            imports,
        } = serde_json::from_slice(bytes)?;
        for d in &mut declarations {
            d.signature = digest(&serde_json::to_vec(&(&d.universes, &d.signature))?);
            d.body = d.body.as_deref().map(|s| digest(s.as_bytes()));
        }
        declarations.sort_by(|a, b| (&a.module, &a.name).cmp(&(&b.module, &b.name)));
        Ok(Self {
            declarations,
            imports: imports.into_iter().collect(),
        })
    }

    fn check_targets(&self, targets: &BTreeMap<String, Vec<String>>) -> Result<()> {
        let by_name = self.index()?;
        let advertised: BTreeSet<_> = targets.values().flatten().collect();
        let mut owners = BTreeSet::new();
        for d in &self.declarations {
            ensure!(
                !advertised.contains(&d.name) || owners.insert(&d.name),
                "multiple owners for advertised theorem {}",
                d.name
            );
        }
        for (id, names) in targets {
            for name in names {
                ensure!(
                    by_name
                        .get(name.as_str())
                        .is_some_and(|d| d.public && d.kind == "theorem" && d.module == module(id)),
                    "advertised theorem {name} absent from expected module {id}"
                );
            }
        }
        Ok(())
    }

    fn index(&self) -> Result<BTreeMap<&str, &Declaration>> {
        let mut index = BTreeMap::new();
        for d in &self.declarations {
            if let Some(previous) = index.insert(d.name.as_str(), d) {
                // Lean generates the same equation theorem in independent
                // importers. Keep every observation and all its axiom edges.
                // Private names may differ only with a common proof witness.
                ensure!(
                    previous.module != d.module
                        && previous.kind == "theorem"
                        && d.kind == "theorem"
                        && previous.universes == d.universes
                        && previous.signature == d.signature
                        && previous.same_proof(d)
                        && previous.public == d.public
                        && previous.axioms == d.axioms
                        && previous.type_uses == d.type_uses,
                    "ambiguous declaration {} in release ({} and {})",
                    d.name,
                    previous.module,
                    d.module
                );
            }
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
    let mut packets: Vec<Value> = serde_json::from_slice(
        &read_beneath(root, &RelPath::new("blind.json")?, MAX_OBJECT)
            .context("read blind statement packets")?,
    )?;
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

/// Only the full packet is fingerprinted. The second rendering is a
/// reading aid produced on request, never an input to a kernel check.
pub(super) struct Statement {
    pub blind: Value,
    pub compact: Value,
}

impl Package {
    async fn statement(
        &self,
        plan: &Plan,
        spec: &SandboxSpec,
        root: &Path,
        policy: Policy<'_>,
        names: Vec<String>,
    ) -> Result<Statement> {
        let groups = [names];
        publish(&root.join("compact.json"), b"")?;
        self.check(plan, spec, root, policy, &groups).await?;
        let blind = blind_packets(root, plan, &groups)?.remove(0);
        let compact: Value = serde_json::from_slice(&read_beneath(
            root,
            &RelPath::new("compact.json")?,
            MAX_OBJECT,
        )?)?;
        ensure!(
            compact["targets"] == blind["targets"],
            "different reading target"
        );
        Ok(Statement { blind, compact })
    }
}

/// Extract a statement before any prover exists. Only the declared theorem
/// bodies may be open. The kernel also checks the definitions they depend on.
pub(super) async fn proposal(
    plan: &Plan,
    task: &Task,
    packages: &Path,
    image: &str,
    names: Vec<String>,
) -> Result<Statement> {
    ensure!(task.contract.is_some(), "a proposal needs a contract");
    let selected = closure(plan, std::slice::from_ref(&task.id))?;
    let package = Package::contracts(&selected);
    let open = package.open_rows(plan, &selected.keys().cloned().collect());
    let temp = private_tempdir()?;
    publish(&temp.path().join("lean-toolchain"), TOOLCHAIN.as_bytes())?;
    let image = runtime::validate_image(image, temp.path()).await?;
    let spec = spec(
        packages.canonicalize()?,
        &image,
        temp.path(),
        plan.profile.library,
    );
    package
        .statement(plan, &spec, temp.path(), Policy::Open(&open), names)
        .await
}

pub(super) async fn readback(
    plan: &Plan,
    task: &Task,
    report: &Report,
    run: &Path,
    packages: &Path,
    names: Vec<String>,
    accept: bool,
) -> Result<Statement> {
    let selected = closure(plan, std::slice::from_ref(&task.id))?;
    let mut package = if task.contract.is_some() {
        ensure!(
            report.tasks[&task.id].status == Status::Verified,
            "unverified contract"
        );
        Package::contracts(&selected)
    } else {
        Package::select(&selected, run, report)?
    };
    package.targets.insert(task.id.clone(), names.clone());
    let temp = private_tempdir()?;
    let spec = spec(
        packages.canonicalize()?,
        report.image_id.as_deref().context("missing pinned image")?,
        temp.path(),
        plan.profile.library,
    );
    let policy = if accept && task.contract.is_none() {
        Policy::Strict
    } else {
        Policy::Inspect
    };
    package
        .statement(plan, &spec, temp.path(), policy, names)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declaration(owner: &str, name: &str) -> Value {
        json!({
            "module": module(owner), "name": name, "kind":"theorem",
            "public":true, "universes":[], "axioms":[], "type":"True",
            "body":"True.intro", "type_uses":["True"], "body_uses":["True.intro"]
        })
    }

    fn observe(declarations: &[Value]) -> Result<Observed> {
        Observed::from_probe(&serde_json::to_vec(
            &json!({"declarations":declarations,"imports":[]}),
        )?)
    }

    #[test]
    fn a_revised_proof_keeps_definitions_and_worker_prerequisites() -> Result<()> {
        let open = BTreeSet::from(["aux", "form", "step", "old"].map(String::from));
        let mut plan = Plan {
            revision: "a".repeat(40),
            tasks: open
                .iter()
                .map(|id| Task::draft(id.clone(), "q.tex".into(), id.clone()))
                .collect(),
            coverage: vec![],
            profile: Default::default(),
        };
        let step = plan.tasks.iter_mut().find(|t| t.id == "step").unwrap();
        step.imports.push("aux".into());
        let mut helper = declaration("root", "privateHelper");
        helper["type_uses"] = json!(["pairing"]);
        helper["body_uses"] = json!(["estimate"]);
        let inventory = observe(&[
            helper,
            declaration("step", "estimate"),
            declaration("form", "pairing"),
            declaration("old", "discarded"),
        ])?;
        assert_eq!(inventory.unused_premises(&plan, "root", &open)?, ["old"]);
        Ok(())
    }

    #[test]
    fn identical_generated_theorems_may_repeat_but_targets_need_one_owner() -> Result<()> {
        let left = declaration("left", "helper.eq_1");
        let right = declaration("right", "helper.eq_1");
        let proof = declaration("right", "answer");
        let inventory = observe(&[left.clone(), right.clone(), proof])?;
        let targets = BTreeMap::from([("right".into(), vec!["answer".into()])]);
        inventory.check_targets(&targets)?;
        assert_eq!(inventory.declarations.len(), 3);
        assert_eq!(inventory.index()?.len(), 2);
        let copies = BTreeMap::from([("right".into(), vec!["helper.eq_1".into()])]);
        assert!(inventory.check_targets(&copies).is_err());
        for (field, value) in [
            ("module", json!(module("left"))),
            ("kind", json!("definition")),
            ("type", json!("False")),
            ("body", json!("different")),
            ("body", Value::Null),
            ("axioms", json!(["sorryAx"])),
            ("universes", json!(["u"])),
            ("public", json!(false)),
            ("type_uses", json!(["other"])),
            ("body_uses", json!(["other"])),
        ] {
            let mut changed = right.clone();
            changed[field] = value;
            assert!(
                observe(&[left.clone(), changed])?.index().is_err(),
                "{field}"
            );
        }
        Ok(())
    }

    #[test]
    fn an_import_change_on_either_copy_affects_a_shared_theorem() -> Result<()> {
        let mut inventory = observe(&[
            declaration("left", "helper.eq_1"),
            declaration("right", "helper.eq_1"),
        ])?;
        let dir = private_tempdir()?;
        let data = serde_json::to_vec(&inventory)?;
        let receipt = json!({
            "kernel":"kernel trust clean (2 declarations)",
            "observed_sha256":digest(&data),
            "claim_source_sha256":{}
        });
        fs::write(dir.path().join("observed.json"), data)?;
        checkpoint(&dir.path().join("audit.json"), &receipt)?;
        for id in ["left", "right"] {
            inventory.imports = BTreeMap::from([(module(id), vec!["Extra".into()])]);
            let impact = impact::compare(dir.path(), &inventory, &receipt)?;
            assert_eq!(impact["reread_statement"], json!(["helper.eq_1"]));
        }
        Ok(())
    }

    #[test]
    fn changing_a_transitive_definition_invalidates_an_unchanged_theorem() -> Result<()> {
        let mut theorem = declaration("root", "claim");
        theorem["type_uses"] = json!(["wrapper"]);
        let mut wrapper = declaration("root", "wrapper");
        wrapper["kind"] = json!("definition");
        wrapper["body_uses"] = json!(["predicate"]);
        let mut predicate = declaration("root", "predicate");
        predicate["kind"] = json!("definition");
        let reference = observe(&[theorem.clone(), wrapper.clone(), predicate.clone()])?;
        let names = ["claim".to_owned()];
        theorem["body"] = json!("a new proof");
        observe(&[theorem.clone(), wrapper.clone(), predicate.clone()])?
            .assert_statements(&reference, &names)?;
        predicate["body"] = json!("a different predicate");
        let candidate = observe(&[theorem, wrapper, predicate])?;
        assert!(candidate.assert_statements(&reference, &names).is_err());
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires a Docker dev image in HARNESS_IMAGE"]
    async fn duplicate_proofs_may_use_matching_private_helpers_only() -> Result<()> {
        let plan = Plan {
            revision: "a".repeat(40),
            profile: Default::default(),
            tasks: vec![],
            coverage: vec![],
        };
        let packages = private_tempdir()?;
        let image = std::env::var("HARNESS_IMAGE")?;
        let source = |id: &str, n: &str, eq: &str, proof: &str| {
            format!(
                "private def splitNat : Nat := {n}\n\
                 private def splitArg : Nat := splitNat\n\
                 private theorem splitEq : splitArg = splitArg := {eq}\n\
                 theorem shared.eq_def : ∃ x : Nat, x = x := ⟨{proof}, splitEq⟩\n\
                 theorem {id} : ∃ x : Nat, x = x := shared.eq_def\n"
            )
            .into_bytes()
        };
        for (n, eq, proof, ok) in [
            ("0", "rfl", "splitArg", true),
            ("1", "rfl", "splitArg", false),
            ("0", "Eq.refl _", "splitArg", false),
            ("0", "rfl", "splitArg + 0", false),
        ] {
            let package = Package {
                sources: BTreeMap::from([
                    ("left".into(), source("left", "0", "rfl", "splitArg")),
                    ("right".into(), source("right", n, eq, proof)),
                ]),
                targets: ["left", "right"].map(|s| (s.into(), vec![s.into()])).into(),
            };
            let dir = private_tempdir()?;
            let spec = spec(
                packages.path().to_owned(),
                &image,
                dir.path(),
                Library::Core,
            );
            let result = package
                .check(&plan, &spec, dir.path(), Policy::Strict, &[])
                .await;
            if ok {
                let (observed, _) = result?;
                let copies: Vec<_> = observed
                    .declarations
                    .iter()
                    .filter(|d| d.name == "shared.eq_def")
                    .collect();
                assert_eq!(copies.len(), 2);
                assert_ne!(copies[0].body, copies[1].body);
                assert_ne!(copies[0].body_uses, copies[1].body_uses);
                assert!(copies[0].shared_proof.is_some());
                assert_eq!(copies[0].shared_proof, copies[1].shared_proof);
            } else {
                let err = result.err().context("accepted different proof terms")?;
                assert!(
                    err.to_string()
                        .contains("ambiguous declaration shared.eq_def"),
                    "{err:#}"
                );
            }
        }
        Ok(())
    }

    // Lean proves the equation of the overlapping pattern from a private
    // equation of the matcher, which mentions a private helper of its own.
    #[tokio::test]
    #[ignore = "requires a Docker dev image in HARNESS_IMAGE"]
    async fn workers_may_unfold_the_same_definition() -> Result<()> {
        let plan = Plan {
            revision: "a".repeat(40),
            profile: Default::default(),
            tasks: vec![],
            coverage: vec![],
        };
        let worker = |id: &str, n: &str| {
            format!(
                "import Proofs.Accepted.«base»\n\
                 theorem {id} (l : List Nat) (h : l ≠ []) : endsAt {n} (0 :: l) = endsAt {n} l := by\n  \
                 simp [endsAt, h]\n"
            )
            .into_bytes()
        };
        let base = "def endsAt (t : Nat) : List Nat → Prop\n  \
                    | [] => False\n  | [x] => x = t\n  | _ :: rest => endsAt t rest\n\
                    theorem base : endsAt 0 [0] := rfl\n";
        let package = Package {
            sources: BTreeMap::from([
                ("base".into(), base.into()),
                ("left".into(), worker("left", "1")),
                ("right".into(), worker("right", "2")),
            ]),
            targets: ["base", "left", "right"]
                .map(|s| (s.into(), vec![s.into()]))
                .into(),
        };
        let packages = private_tempdir()?;
        let dir = private_tempdir()?;
        let image = std::env::var("HARNESS_IMAGE")?;
        let spec = spec(
            packages.path().to_owned(),
            &image,
            dir.path(),
            Library::Core,
        );
        let (observed, _) = package
            .check(&plan, &spec, dir.path(), Policy::Strict, &[])
            .await?;
        let copies = observed
            .declarations
            .iter()
            .filter(|d| d.name == "endsAt.eq_3");
        assert_eq!(copies.count(), 2);
        Ok(())
    }
}
