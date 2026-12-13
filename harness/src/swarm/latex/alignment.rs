//! Source correspondence is a fallible judgment, independent of proof verification.
use anyhow::{Result, ensure};
use futures::future::BoxFuture;
use harness::{
    beam::ToolSpec,
    campaign::review::Verdict,
    tools::{Ctx, Ending, Tool},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Finding {
    lines: [usize; 2],
    #[serde(default)]
    declaration: Option<String>,
    verdict: Verdict,
    evidence: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Alignment {
    findings: Vec<Finding>,
}

impl Alignment {
    pub fn verdict(&self) -> Verdict {
        use Verdict::*;
        self.findings
            .iter()
            .fold(Faithful, |result, f| match (result, f.verdict) {
                (Gap, _) | (_, Gap) => Gap,
                (Inconclusive, _) | (_, Inconclusive) => Inconclusive,
                _ => Faithful,
            })
    }

    pub fn rationale(&self) -> String {
        self.findings
            .iter()
            .map(|f| {
                format!(
                    "Lines {}–{} · {} · {}\n{}",
                    f.lines[0],
                    f.lines[1],
                    f.declaration.as_deref().unwrap_or("unmapped"),
                    f.verdict.label(),
                    f.evidence
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

/// The reviewer chooses the relevant mathematical distinctions. The controller
/// checks that references resolve and that a positive review covers the target.
pub(super) struct RecordAlignment {
    pub lines: usize,
    pub declarations: BTreeSet<String>,
    pub target: String,
}

impl RecordAlignment {
    pub fn validate(&self, alignment: &Alignment) -> Result<()> {
        ensure!(
            !alignment.findings.is_empty(),
            "give a correspondence or an uncertainty"
        );
        for f in &alignment.findings {
            let [lo, hi] = f.lines;
            ensure!(
                (1..=self.lines).contains(&lo) && (lo..=self.lines).contains(&hi),
                "cite source lines within 1..={}",
                self.lines
            );
            ensure!(
                !f.evidence.trim().is_empty(),
                "explain the connection or the gap"
            );
            if let Some(name) = &f.declaration {
                ensure!(
                    self.declarations.contains(name),
                    "unknown declaration {name}"
                );
            } else {
                ensure!(
                    f.verdict != Verdict::Faithful,
                    "a match needs a Lean declaration"
                );
            }
        }
        ensure!(
            alignment.verdict() != Verdict::Faithful
                || alignment
                    .findings
                    .iter()
                    .any(|f| f.declaration.as_ref() == Some(&self.target)),
            "address {}",
            self.target
        );
        ensure!(
            alignment.rationale().len() <= 32768,
            "condense the review to 32768 bytes"
        );
        Ok(())
    }
}

impl Tool for RecordAlignment {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "finish_report".into(),
            description: "Finish the comparison. Report the relevant matches, gaps or uncertainties. Cite inclusive, one-based source line ranges. A match must name the Lean declaration. A gap or uncertainty can stand alone.".into(),
            input_schema: json!({
                "type":"object",
                "properties":{"findings":{"type":"array","minItems":1,"items":{
                    "type":"object",
                    "properties":{
                        "lines":{"type":"array","minItems":2,"maxItems":2,
                            "items":{"type":"integer","minimum":1,"maximum":self.lines}},
                        "declaration":{"type":"string","enum":self.declarations},
                        "verdict":{"type":"string","enum":["faithful","gap","inconclusive"]},
                        "evidence":{"type":"string","minLength":1}
                    },
                    "required":["lines","verdict","evidence"],
                    "additionalProperties":false
                }}},
                "required":["findings"],"additionalProperties":false
            }),
            read_only: false,
        }
    }

    fn call<'a>(&'a self, args: Value, ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let alignment: Alignment = serde_json::from_value(args)?;
            self.validate(&alignment)?;
            let note = serde_json::to_string(&alignment)?;
            *ctx.ending.lock().unwrap() = Some(Ending::Report(note));
            Ok("reported".into())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool() -> RecordAlignment {
        RecordAlignment {
            lines: 5,
            target: "Main".into(),
            declarations: BTreeSet::from(["Main".into(), "Aux".into()]),
        }
    }

    #[test]
    fn a_single_mismatch_or_uncertainty_blocks_search() -> Result<()> {
        for status in [Verdict::Gap, Verdict::Inconclusive] {
            let recorder = tool();
            let review = serde_json::from_value(json!({"findings":[
                {"lines":[1,2],"declaration":"Main","verdict":"faithful","evidence":"Same domain"},
                {"lines":[3,5],"verdict":status,"evidence":"The dependence on n is unclear"}
            ]}))?;
            recorder.validate(&review)?;
            assert_eq!(review.verdict(), status);
        }
        Ok(())
    }

    #[test]
    fn positive_findings_must_resolve_to_the_source_and_target() -> Result<()> {
        let matched = json!({"lines":[1,2],"declaration":"Main","verdict":"faithful","evidence":"The bound precedes n"});
        let tool = tool();
        for (key, value) in [
            ("lines", json!([2, 1])),
            ("lines", json!([0, 1])),
            ("lines", json!([5, 6])),
            ("declaration", json!("Aux")),
            ("declaration", json!("Absent")),
            ("evidence", json!(" ")),
        ] {
            let mut invalid = matched.clone();
            invalid[key] = value;
            assert!(
                tool.validate(&serde_json::from_value(json!({"findings":[invalid]}))?)
                    .is_err()
            );
        }
        assert!(tool.validate(&Alignment { findings: vec![] }).is_err());
        let review = serde_json::from_value(json!({"findings":[matched]}))?;
        tool.validate(&review)?;
        assert_eq!(review.verdict(), Verdict::Faithful);
        Ok(())
    }
}
