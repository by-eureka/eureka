//! Check the proposed reduction before scheduling a single premise. Only
//! failures in the proof of the root are eligible for a local Beam repair.
use super::{Claim, Sketch};
use crate::swarm::{conditional, job::Seed};
use anyhow::{Context, Result, ensure};
use harness::{
    campaign::{attempts, import_header, plan::Plan},
    storage::pin,
};
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
};
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
struct Rejection {
    rejected: String,
    // Older detectors do not say whether the premise files compiled.
    #[serde(default)]
    candidate: bool,
}

pub(super) struct Reduction<'a> {
    pub claim: Claim<'a>,
    pub hash: &'a str,
    pub decision: &'a Path,
    pub attempt: &'a Path,
    pub output: PathBuf,
}

impl Reduction<'_> {
    /// A proof consisting of one unfinished lemma can pass every logical
    /// check while handing the original problem to a single worker.
    pub(super) fn review_split(&self, sketch: &Sketch) -> Result<Option<String>> {
        if sketch.lemmas.len() != 1 {
            return Ok(None);
        }
        let receipt = conditional::Receipt::read(&self.output)?;
        Ok(receipt.open_alias.map(|name| {
            format!(
                "Lean accepted the proof, but its entire term is the open lemma {name}. \
                 Can different workers tackle the independent mathematical steps? \
                 Give a new split if useful. You may keep the original plan or return \
                 an empty lemma list for direct proof search."
            )
        }))
    }

    /// One repair consumes one of the ordinary planning attempts. A repair
    /// cannot change the premises and must pass the same detector again.
    pub async fn check(
        &self,
        sketch: &mut Sketch,
        solution: &str,
        remaining: &mut u8,
        stop: &CancellationToken,
    ) -> Result<Option<String>> {
        let Some(error) = self.audit("candidate.lean", solution).await? else {
            return Ok(None);
        };
        if !error.candidate || *remaining == 0 || self.claim.runtime.at_limit() {
            return Ok(Some(error.rejected));
        }
        *remaining -= 1;
        ensure!(!stop.is_cancelled(), "planning interrupted");
        let (plan, hash) = Plan::load(self.claim.plan, self.claim.repo)?;
        ensure!(hash == self.hash, "plan changed before proof repair");
        let mut repair = conditional::draft(
            self.claim.repo,
            &plan,
            &hash,
            self.claim.id,
            self.attempt,
            self.claim.runtime.clone(),
        )?;
        repair.seed = Some(Seed::Editable("candidate.lean".into()));
        let worker = repair.attempt.clone();
        let candidate = match repair.execute(stop.child_token()).await {
            Ok((_, evidence)) => evidence.read(self.attempt)?,
            Err(failure) => attempts::last_edit(&worker)?.ok_or(failure)?,
        };
        let text = String::from_utf8(candidate)?;
        if text == solution {
            return Ok(Some(error.rejected));
        }
        // The stored sketch omits the generated import header. Check exactly
        // the bytes a restart will reconstruct, even if the worker edited it.
        let root = plan
            .tasks
            .iter()
            .find(|t| t.id == self.claim.id)
            .context("missing root")?;
        let header = import_header(&root.imports);
        sketch.solution = text.strip_prefix(&header).unwrap_or(&text).to_owned();
        let checked = self
            .audit("repaired.lean", &(header + &sketch.solution))
            .await?;
        Ok(checked.map(|e| e.rejected))
    }

    async fn audit(&self, name: &str, solution: &str) -> Result<Option<Rejection>> {
        let file = self.attempt.join(name);
        pin(&file, solution.as_bytes())?;
        let check = self
            .claim
            .command("speculate")?
            .arg("--expect-plan-sha256")
            .arg(self.hash)
            .arg("--image")
            .arg(&self.claim.runtime.image)
            .arg("--decision")
            .arg(self.decision)
            .arg("--candidate")
            .arg(&file)
            .arg("--output")
            .arg(&self.output)
            .output()
            .await
            .context("check conditional proof")?;
        if check.status.success() {
            return Ok(None);
        }
        // Never copy host stderr into a model request.
        fs::write(file.with_extension("log"), &check.stderr)?;
        let rejection = serde_json::from_slice(&check.stdout).with_context(|| {
            format!(
                "detector failed: {}",
                String::from_utf8_lossy(&check.stderr)
            )
        })?;
        Ok(Some(rejection))
    }
}
