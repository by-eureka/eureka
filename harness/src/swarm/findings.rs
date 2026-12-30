//! Agent observations for human review, saved independently of a proof verdict.
use anyhow::{Result, ensure};
use futures::future::BoxFuture;
use harness::{
    beam::ToolSpec,
    campaign::{Record, Status, candidate_bytes, plan::Task},
    tools::{Ctx, Ending, Tool},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};
use worktrees::{RelPath, read_beneath};

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Flag {
    path: String,
    line: usize,
    claim: String,
    evidence: String,
    assumptions: String,
    // Untagged observations stay advisory. Keep their serialized form stable
    // because a translator can include these bytes in a pinned retry plan.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    counterexample: bool,
}

/// Only the contents go to workers. The path is for the operator's receipt.
pub(super) struct Notes {
    pub path: PathBuf,
    pub flags: Vec<Flag>,
}

/// Recover the exact witness a challenger was asked to test. An independent
/// search on a stalled proof has no such witness and can resume normally.
pub(super) fn disputed(run: &Path, record: &Record) -> Result<Option<Vec<Flag>>> {
    if record.status != Status::Inconclusive || !record.refuting {
        return Ok(None);
    }
    let Some(attempt) = &record.attempt else {
        return Ok(None);
    };
    let file = attempt.join("template/concern.json");
    if !run.join(&file).try_exists()? {
        return Ok(None);
    }
    let flags: Vec<Flag> = serde_json::from_slice(&candidate_bytes(run, &file)?)?;
    ensure!(
        !flags.is_empty() && flags.iter().all(|f| f.counterexample),
        "invalid challenge observations"
    );
    Ok(Some(flags))
}

impl Notes {
    /// A witness against one choice of vertex need not refute an existence
    /// theorem. Only the prover can ask us to test the assigned claim here.
    pub(super) fn counterexamples(mut self) -> Option<Vec<Flag>> {
        self.flags.retain(|flag| flag.counterexample);
        (!self.flags.is_empty()).then_some(self.flags)
    }
}

/// A previous worker can suggest a counterexample. Only the independently
/// checked negation can establish one. Never send a host error to a worker.
pub(super) fn previous(
    run: &Path,
    record: &Record,
    task: &Task,
    revision: &str,
) -> Result<Option<Notes>> {
    let Some(attempt) = &record.attempt else {
        return Ok(None);
    };
    let file = attempt.join("findings.json");
    if !run.join(&file).try_exists()? {
        return Ok(None);
    }
    let path = RelPath::new(
        file.to_str()
            .ok_or_else(|| anyhow::anyhow!("invalid findings path"))?,
    )?;
    let bytes = read_beneath(run, &path, 1 << 20)?;
    let issue: Value = serde_json::from_slice(&bytes)?;
    ensure!(
        issue["task"] == task.id
            && issue["revision"] == revision
            && issue["status"] == "needs_review",
        "finding does not match the assigned task"
    );
    let flags: Vec<Flag> = serde_json::from_value(issue["findings"].clone())?;
    ensure!(!flags.is_empty(), "empty findings");
    Ok(Some(Notes {
        path: run.join(file),
        flags,
    }))
}

pub struct Findings {
    task: String,
    revision: String,
    ranges: Vec<(String, [usize; 2])>,
    file: PathBuf,
    can_challenge: bool,
    flags: Mutex<Vec<Flag>>,
}

impl Findings {
    pub fn new(
        task: String,
        revision: String,
        ranges: Vec<(String, [usize; 2])>,
        file: PathBuf,
        can_challenge: bool,
    ) -> Self {
        Self {
            task,
            revision,
            ranges,
            file,
            can_challenge,
            flags: Mutex::default(),
        }
    }

    fn record(&self, flag: Flag) -> Result<String> {
        ensure!(
            self.ranges
                .iter()
                .any(|(path, [lo, hi])| path == &flag.path && (*lo..=*hi).contains(&flag.line)),
            "use the original Git path and one-based line from source.txt; assigned ranges: {:?}",
            self.ranges
        );
        ensure!(
            [&flag.claim, &flag.evidence, &flag.assumptions]
                .into_iter()
                .all(|s| !s.trim().is_empty() && s.len() <= 2048),
            "claim, evidence and assumptions must each be 1 to 2048 bytes"
        );
        let mut flags = self.flags.lock().unwrap();
        if flags.contains(&flag) {
            return Ok("already recorded".into());
        }
        ensure!(flags.len() < 8, "task finding limit reached");
        flags.push(flag);
        let queue = json!({"task":self.task,"revision": self.revision,"status":"needs_review","findings":*flags});
        if let Err(error) =
            harness::trace::artifact(&self.file, &serde_json::to_vec_pretty(&queue)?)
        {
            flags.pop();
            return Err(error);
        }
        Ok("recorded for review".into())
    }
}

impl Tool for Findings {
    fn spec(&self) -> ToolSpec {
        let paths: std::collections::BTreeSet<_> =
            self.ranges.iter().map(|(path, _)| path).collect();
        let mut schema = json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "enum": paths},
                "line": {"type": "integer", "minimum": 1},
                "claim": {"type": "string"},
                "evidence": {"type": "string"},
                "assumptions": {"type": "string"}
            },
            "required": ["path", "line", "claim", "evidence", "assumptions"],
            "additionalProperties": false
        });
        if self.can_challenge {
            schema["properties"]["counterexample"] = json!({
                "type": "boolean",
                "description": "True ends this attempt and requests a separate check of a counterexample to the exact Lean target. Omit for observations about the source, a proof strategy or a stronger statement."
            });
        }
        ToolSpec {
            name: "flag_finding".into(),
            description: "Record a mathematical or source-correspondence concern for review. Cite an assigned source line and give a concrete witness or supporting Lean declaration.".into(),
            input_schema: schema,
            read_only: false,
        }
    }
    fn call<'a>(&'a self, args: Value, ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let flag: Flag = serde_json::from_value(args)?;
            let challenge = flag.counterexample;
            ensure!(
                !challenge || self.can_challenge,
                "omit counterexample for this assignment"
            );
            // Keep working if the witness failed validation or could not be saved.
            let result = self.record(flag)?;
            if challenge {
                *ctx.ending.lock().unwrap() = Some(Ending::Abstain);
            }
            Ok(result)
        })
    }
}
