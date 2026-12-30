use super::*;
use harness::campaign::review::{Decision, source_fingerprint};

/// The marker is attached only after the premise files and original
/// statement have passed the audit. Host failures never reach the model.
#[derive(Debug)]
struct CandidateCheck;

impl std::fmt::Display for CandidateCheck {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.write_str("checking the proposed proof")
    }
}

impl Observed {
    /// A revised proof can leave whole branches of the old plan behind.
    /// Keep a module if any root declaration uses even one of its definitions,
    /// plus every prerequisite its worker can see. The rest are candidates
    /// for removal only. Elaboration may still need their notation or tactics.
    pub(super) fn unused_premises(
        &self,
        plan: &Plan,
        root: &str,
        open: &BTreeSet<String>,
    ) -> Result<Vec<String>> {
        let owner = module(root);
        let names: BTreeSet<_> = self
            .declarations
            .iter()
            .filter(|d| d.module == owner)
            .flat_map(|d| d.type_uses.iter().chain(&d.body_uses))
            .collect();
        let used: BTreeSet<_> = self
            .declarations
            .iter()
            .filter(|d| names.contains(&d.name))
            .map(|d| &d.module)
            .collect();
        let roots: Vec<_> = open
            .iter()
            .filter(|id| used.contains(&module(id)))
            .cloned()
            .collect();
        // An empty list selects the whole plan. Keep direct proofs on their
        // own path instead of converting a split into one here.
        let required = closure(plan, &roots)?;
        Ok(open
            .iter()
            .filter(|id| !required.contains_key(*id))
            .cloned()
            .collect())
    }

    /// A joint build sees every premise. Each worker receives only its
    /// declared prerequisites and their imports. Compare compiled module
    /// names so aliases, quoted identifiers and comments need no parser.
    fn check_worker_imports(&self, plan: &Plan, premises: &BTreeSet<String>) -> Result<()> {
        let mut missing = BTreeMap::new();
        for id in premises {
            let available = closure(plan, std::slice::from_ref(id))?;
            let absent: Vec<_> = self
                .task_imports(id)?
                .into_iter()
                .filter(|name| !available.contains_key(*name))
                .collect();
            if !absent.is_empty() {
                missing.insert(id, absent);
            }
        }
        if !missing.is_empty() {
            anyhow::bail!(Rejection(format!(
                "These lemmas import files unavailable to their workers: {}. \
                 Add the missing task IDs to each lemma's imports or remove the Lean imports.",
                json!(missing)
            )));
        }
        Ok(())
    }
}

#[derive(Parser)]
/// Check which named open contracts a saved draft uses.
pub struct Speculate {
    #[arg(long)]
    repo: PathBuf,
    #[arg(long)]
    plan: PathBuf,
    #[arg(long)]
    task: String,
    /// Saved candidate to check.
    #[arg(long)]
    candidate: PathBuf,
    /// New directory for the conditional receipt and candidate.
    #[arg(long)]
    output: PathBuf,
    #[arg(long)]
    packages: PathBuf,
    #[arg(long, default_value = "eureka-lean:dev")]
    image: String,
    /// Reject a changed plan when handing off a freshly drafted candidate.
    #[arg(long)]
    expect_plan_sha256: Option<String>,
    /// Require the root to retain this reviewed statement after adding imports.
    #[arg(long)]
    decision: Option<PathBuf>,
}

impl Speculate {
    pub async fn run(self) -> Result<()> {
        let planning = self.decision.is_some();
        let result = self.check().await;
        if planning
            && let Err(e) = &result
            && let Some(rejection) = e.downcast_ref::<Rejection>()
        {
            println!(
                "{}",
                json!({"rejected":rejection.to_string(), "candidate":e.is::<CandidateCheck>()})
            );
        }
        result
    }

    async fn check(self) -> Result<()> {
        let (plan, hash) = Plan::load(&self.plan, &self.repo)?;
        if let Some(expected) = self.expect_plan_sha256 {
            ensure!(hash == expected, "plan changed during conditional drafting");
        }
        let selected = closure(&plan, std::slice::from_ref(&self.task))?;
        let task = selected[&self.task];
        ensure!(
            task.contract.is_some() && !task.imports.is_empty(),
            "conditional work requires a contract with named proof imports"
        );
        let mut package = Package::contracts(&selected);
        let open: BTreeSet<_> = selected
            .keys()
            .filter(|id| **id != self.task)
            .cloned()
            .collect();
        let temp = private_tempdir()?;
        let root = temp.path();
        publish(&root.join("lean-toolchain"), TOOLCHAIN.as_bytes())?;
        let image = runtime::validate_image(&self.image, root).await?;
        let spec = spec(
            self.packages.canonicalize()?,
            &image,
            root,
            plan.profile.library,
        );
        let candidate = {
            let file = self.candidate;
            let parent = file
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            read_beneath(
                parent,
                &RelPath::new(
                    file.file_name()
                        .and_then(|n| n.to_str())
                        .context("invalid candidate path")?,
                )?,
                harness::proof_files::MAX_FILE,
            )?
        };
        let result = StagedDir::new(&self.output)?;
        let baseline_dir = private_tempdir()?;
        let baseline_table = package.open_rows(&plan, &selected.keys().cloned().collect());
        let targets = task.targets();
        let groups = if self.decision.is_some() {
            std::slice::from_ref(&targets)
        } else {
            &[]
        };
        let (baseline, _) = package
            .check(
                &plan,
                &spec,
                baseline_dir.path(),
                Policy::Open(&baseline_table),
                groups,
            )
            .await?;
        baseline.check_worker_imports(&plan, &open)?;
        if let Some(path) = &self.decision {
            let [name] = targets.as_slice() else {
                anyhow::bail!("a source decision needs a single root theorem");
            };
            let packets = blind_packets(baseline_dir.path(), &plan, groups)?;
            let source = crate::assessment::source_context(&self.repo, &plan, task, Some(name))?;
            let decision: Decision = serde_json::from_slice(&fs::read(path)?)?;
            decision
                .validate(
                    &task.id,
                    Some(name),
                    &packets[0],
                    &source_fingerprint(&source)?,
                    true,
                )
                .map_err(|e| {
                    Rejection(format!(
                        "Preserve the reviewed question and elaborated theorem: {e}"
                    ))
                })?;
        }
        package.sources.insert(self.task.clone(), candidate.clone());
        let table = package.open_rows(&plan, &open);
        let (observed, mut evidence) = package
            .check(&plan, &spec, result.path(), Policy::Open(&table), &[])
            .await
            .context(CandidateCheck)?;
        observed
            .assert_statements(&baseline, &targets)
            .map_err(|e| Rejection(e.to_string()))
            .context(CandidateCheck)?;
        publish(&result.path().join("candidate.lean"), &candidate)?;
        evidence["status"] = json!("conditional");
        evidence["task"] = json!(self.task);
        evidence["plan_sha256"] = json!(hash);
        evidence["candidate_sha256"] = json!(digest(&candidate));
        // A planner may have proved a lemma using only its prerequisites.
        // Direct holes need a worker. Transitive ones disappear when the
        // imports close. Both paths still require ordinary comparator replay.
        if self.decision.is_some() {
            // check_targets has checked ownership of every name in this table.
            let declarations = observed.index()?;
            let supplied = |name: &String| {
                !declarations[name.as_str()]
                    .body_uses
                    .iter()
                    .any(|n| n == "sorryAx")
            };
            let replay: Vec<_> = open
                .iter()
                .filter(|id| package.targets[*id].iter().all(supplied))
                .collect();
            if let Some(name) = &declarations[targets[0].as_str()].alias
                && open.iter().any(|id| package.targets[id].contains(name))
                && !supplied(name)
            {
                evidence["open_alias"] = json!(name);
            }
            evidence["replay_imports"] = json!(replay);
            evidence["unused_premises"] =
                json!(observed.unused_premises(&plan, &self.task, &open)?);
        }
        evidence["assumed_tasks"] = json!(open);
        checkpoint(&result.path().join("conditional.json"), &evidence)?;
        result.publish()?;
        println!(
            "conditional draft {} at {}",
            self.task,
            self.output.display()
        );
        Ok(())
    }
}
