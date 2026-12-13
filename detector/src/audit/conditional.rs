use super::*;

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
}

impl Speculate {
    pub async fn run(self) -> Result<()> {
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
        let temp = tempfile::tempdir()?;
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
        let parent = self
            .output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        ensure!(!self.output.try_exists()?, "output already exists");
        let result = tempfile::tempdir_in(parent)?;
        let baseline_dir = tempfile::tempdir()?;
        let baseline_table = package.open_rows(&plan, &selected.keys().cloned().collect());
        let (baseline, _) = package
            .check(
                &plan,
                &spec,
                baseline_dir.path(),
                Policy::Open(&baseline_table),
                &[],
            )
            .await?;
        package.sources.insert(self.task.clone(), candidate.clone());
        let table = package.open_rows(&plan, &open);
        let (observed, mut evidence) = package
            .check(&plan, &spec, result.path(), Policy::Open(&table), &[])
            .await?;
        observed.assert_statements(&baseline, &task.targets())?;
        publish(&result.path().join("candidate.lean"), &candidate)?;
        evidence["status"] = json!("conditional");
        evidence["task"] = json!(self.task);
        evidence["plan_sha256"] = json!(hash);
        evidence["candidate_sha256"] = json!(digest(&candidate));
        evidence["assumed_tasks"] = json!(open);
        checkpoint(&result.path().join("conditional.json"), &evidence)?;
        fs::create_dir(&self.output)?;
        fs::rename(result.path(), &self.output)?;
        println!(
            "conditional draft {} at {}",
            self.task,
            self.output.display()
        );
        Ok(())
    }
}
