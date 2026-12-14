//! Turn one complete source into a native proof plan. The lock includes the
//! whole declaration file, imported contracts and the source revision.
use super::super::{Swarm, Workers, schedule};
use anyhow::{Context, Result, ensure};
use harness::campaign::{
    Status, closure,
    plan::{self, Plan, Task},
};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tokio_util::sync::CancellationToken;

const TRANSLATE: &str = "Translate the entire LaTeX question into one Lean statement. \
    Preserve the dependencies of choices, cardinalities, uniqueness and all boundary cases. \
    Distinguish at least one witness, exactly one, and a shared witness for all inputs. \
    A yes/no answer can assert the proposition or its full negation. For classification conjecture \
    an explicit answer and state both directions. Define the objects in ordinary Lean and Mathlib. \
    Use no new axioms or metaprograms. Check the definitions with Beam as you go. Leave just the \
    target proof open with by sorry. Stop once it elaborates. Omit proof sketches and speculation.";
const PROVE: &str = "Prove the locked Swarm.proposal using Lean compiler feedback. \
    Keep the statement and definitions fixed. Probe one useful step in Lean early. For a hard \
    goal, check intermediate lemmas separately and save incremental progress. Flag a concrete \
    counterexample or modeling error without changing the claim.";

/// Publish once. A restart can reuse identical bytes but cannot change a target
/// under an existing approval, even if a previous stage was interrupted.
pub(super) fn pin(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("missing parent")?;
    fs::create_dir_all(parent)?;
    if path.try_exists()? {
        ensure!(
            fs::read(path)? == bytes,
            "{} changed, start a new run",
            path.display()
        );
        return Ok(());
    }
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path)?;
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

pub(super) struct Target {
    pub id: String,
    pub plan: PathBuf,
    pub hash: String,
}

impl Target {
    /// A previous proof of a negation retires just its proposed split. Check
    /// the receipt and all saved evidence before resuming the original plan.
    pub fn refuted(&self, repo: &Path, run: &Path) -> Result<bool> {
        let path = run.join("report.json");
        if !path.try_exists()? {
            return Ok(false);
        }
        let (plan, hash) = Plan::load(&self.plan, repo)?;
        ensure!(hash == self.hash, "proof graph changed");
        Ok(harness::campaign::snapshot(&path, &plan, hash)?
            .refuted()
            .is_some())
    }

    /// A supplied decomposition may contain many helpers. Only the root
    /// theorem represents the question, and all work must lead to that root.
    pub fn lock(repo: &Path, dir: &Path, mut plan: Plan, id: String) -> Result<Self> {
        let selected = closure(&plan, std::slice::from_ref(&id))?;
        ensure!(
            selected.len() == plan.tasks.len(),
            "include only the root and its proof imports"
        );
        let root = selected[&id];
        ensure!(
            root.targets().len() == 1,
            "the question needs one complete target"
        );
        ensure!(
            root.sources.len() == 1
                && root.sources[0].lines.is_none()
                && root.sources[0].path.ends_with(".tex")
                && root.claims.is_empty(),
            "the root must cover one full .tex source"
        );
        for task in &mut plan.tasks {
            let contract = task.contract.as_mut().context("missing proof contract")?;
            contract.file = format!("{}.lean", task.id);
            pin(&dir.join(&contract.file), contract.text.as_bytes())?;
        }
        let file = dir.join("plan.json");
        pin(&file, &serde_json::to_vec_pretty(&plan)?)?;
        let (_, hash) = Plan::load(&file, repo)?;
        Ok(Self {
            id,
            plan: file,
            hash,
        })
    }
}

pub(super) struct Problem {
    pub revision: String,
    pub name: String,
    pub id: String,
}

impl Problem {
    pub async fn translate(
        &self,
        repo: &Path,
        dir: &Path,
        workers: &Workers,
        feedback: &str,
        stop: CancellationToken,
    ) -> Result<Option<Target>> {
        let mut task = Task::draft(self.id.clone(), self.name.clone(), TRANSLATE.into());
        task.statement = feedback.into();
        let mut plan = Plan {
            revision: self.revision.clone(),
            profile: plan::Profile {
                library: plan::Library::Mathlib,
                context: "Read the complete question. A sublemma does not answer it.".into(),
            },
            tasks: vec![task],
            coverage: vec![],
        };
        let draft = dir.join("draft");
        let file = draft.join("plan.json");
        pin(&file, &serde_json::to_vec_pretty(&plan)?)?;
        let report = schedule(Swarm::new(repo, &file, &draft, workers), None, stop).await?;
        let record = &report.tasks[&self.id];
        if record.status != Status::Reported {
            return Ok(None);
        }
        let evidence = record.evidence.as_ref().context("no proposed statement")?;
        let bytes = evidence.read(&draft)?;

        let task = Task::draft(self.id.clone(), self.name.clone(), PROVE.into());
        plan.tasks = vec![task.with_contract(String::from_utf8(bytes)?)];
        Target::lock(repo, &dir.join("locked"), plan, self.id.clone()).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swarm::latex::input::Inputs;

    #[test]
    fn a_lock_binds_the_complete_source_and_the_imported_contracts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let repo = dir.path().join("source");
        let file = dir.path().join("problem.tex");
        fs::write(&file, "Prove the following.\nOne equals one.\n")?;
        let inputs = Inputs::capture(&file, &repo)?;
        let draft = |id: &str| Task::draft(id.into(), "problem.tex".into(), "prove".into());
        let mut helper = draft("lemma").with_contract("theorem one : 1 = 1 := by sorry".into());
        helper.contract.as_mut().unwrap().theorems = vec!["one".into()];
        let mut root =
            draft("root").with_contract("theorem Swarm.proposal : 1 = 1 := by sorry".into());
        root.imports.push("lemma".into());
        root.depends_on = root.imports.clone();
        let lock = |path: &str, tasks: Vec<Task>| {
            let plan = Plan {
                revision: inputs.revision.clone(),
                profile: Default::default(),
                tasks,
                coverage: vec![],
            };
            Target::lock(&repo, &dir.path().join(path), plan, "root".into())
        };
        let tasks = || vec![root.clone(), helper.clone()];
        let a = lock("locked", tasks())?;
        assert_eq!(lock("locked", tasks())?.hash, a.hash);
        let mut changed = tasks();
        changed[1]
            .contract
            .as_mut()
            .unwrap()
            .text
            .push_str("\n-- edited");
        assert!(lock("locked", changed).is_err());

        for change in 0..4 {
            let mut invalid = tasks();
            match change {
                0 => invalid[0].sources[0].lines = Some([2, 2]),
                1 => invalid[0].contract = None,
                2 => invalid[0].imports.clear(),
                _ => invalid[0]
                    .contract
                    .as_mut()
                    .unwrap()
                    .theorems
                    .push("extra".into()),
            }
            assert!(lock("invalid", invalid).is_err());
        }

        fs::write(
            dir.path().join("locked/root.lean"),
            "theorem Swarm.proposal : True := by sorry",
        )?;
        assert_ne!(Plan::load(&a.plan, &repo)?.1, a.hash);
        assert!(lock("locked", tasks()).is_err());
        Ok(())
    }
}
