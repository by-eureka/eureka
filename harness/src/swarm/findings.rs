//! Agent observations for human review, saved independently of a proof verdict.
use anyhow::{Result, ensure};
use futures::future::BoxFuture;
use harness::{
    beam::ToolSpec,
    tools::{Ctx, Tool},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Mutex};

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Flag {
    path: String,
    line: usize,
    claim: String,
    evidence: String,
    assumptions: String,
}

pub struct Findings {
    task: String,
    revision: String,
    ranges: Vec<(String, [usize; 2])>,
    file: PathBuf,
    flags: Mutex<Vec<Flag>>,
}

impl Findings {
    pub fn new(
        task: String,
        revision: String,
        ranges: Vec<(String, [usize; 2])>,
        file: PathBuf,
    ) -> Self {
        Self {
            task,
            revision,
            ranges,
            file,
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
        ToolSpec {
            name: "flag_finding".into(),
            description: "Record a mathematical or source-correspondence concern for review. Cite an assigned source line and give a concrete witness or supporting Lean declaration.".into(),
            input_schema: json!({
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
            }),
            read_only: false,
        }
    }
    fn call<'a>(&'a self, args: Value, _ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move { self.record(serde_json::from_value(args)?) })
    }
}
