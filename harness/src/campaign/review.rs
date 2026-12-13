//! Receipt format shared by the swarm and the offline detector. A review
//! binds one reader's reconstruction to one statement and one source assignment.
//! Even a faithful decision says nothing about whether the claim has a proof.
use super::plan::digest;
use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Faithful,
    Gap,
    Inconclusive,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Card {
    pub statement_sha256: String,
    pub reader: String,
    pub readback: String,
}

/// A reading made before the reader sees the proposed formalization.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceReading {
    pub source_sha256: String,
    pub reader: String,
    pub statement: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    pub task: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declaration: Option<String>,
    pub source_sha256: String,
    pub source_revision: String,
    pub card: Card,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_reading: Option<SourceReading>,
    pub reviewer: String,
    pub verdict: Verdict,
    pub rationale: String,
}

pub fn fingerprint(v: &Value) -> Result<String> {
    Ok(digest(&serde_json::to_vec(v)?))
}

pub fn validate_text(s: &str) -> Result<()> {
    ensure!(
        !s.trim().is_empty() && s.len() <= 32768,
        "empty or oversized review field"
    );
    Ok(())
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Faithful => "faithful",
            Self::Gap => "gap",
            Self::Inconclusive => "inconclusive",
        }
    }
}

/// The reviewed commit stays in the receipt as provenance. A later commit
/// with identical passages and assignment can reuse the same assessment.
pub fn source_fingerprint(context: &Value) -> Result<String> {
    let mut material = context.clone();
    material
        .as_object_mut()
        .and_then(|o| o.remove("revision"))
        .context("missing source revision")?;
    fingerprint(&material)
}

impl Decision {
    pub fn validate(
        &self,
        task: &str,
        declaration: Option<&str>,
        blind: &Value,
        source_sha256: &str,
        accept: bool,
    ) -> Result<()> {
        ensure!(
            self.source_revision.len() == 40
                && self.source_revision.bytes().all(|c| c.is_ascii_hexdigit()),
            "invalid reviewed revision"
        );
        ensure!(
            self.declaration
                .as_ref()
                .is_none_or(|n| declaration == Some(n.as_str()))
                && self.task == task
                && self.source_sha256 == source_sha256,
            "stale source assessment"
        );
        ensure!(
            self.card.statement_sha256 == fingerprint(blind)?,
            "stale statement read-back"
        );
        for s in [
            &self.card.reader,
            &self.card.readback,
            &self.reviewer,
            &self.rationale,
        ] {
            validate_text(s)?
        }
        ensure!(
            self.card.reader.trim() != self.reviewer.trim(),
            "use a distinct reader and source reviewer"
        );
        if let Some(source) = &self.source_reading {
            validate_text(&source.statement)?;
            validate_text(&source.reader)?;
            ensure!(
                source.source_sha256 == source_sha256,
                "stale source reading"
            );
            ensure!(
                source.reader.trim() != self.reviewer.trim()
                    && source.reader.trim() != self.card.reader.trim(),
                "use an independent source reader"
            );
        }
        if accept {
            ensure!(
                matches!(self.verdict, Verdict::Faithful),
                "acceptance requires a faithful source assessment"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_decision_is_specific_to_the_source_and_the_exact_statement() -> Result<()> {
        let blind = json!({"targets":["Q"],"declarations":[{"name":"Q","type":"x > 0"}]});
        let mut source = json!({"revision":"a".repeat(40),"passages":["x is positive"]});
        let hash = source_fingerprint(&source)?;
        let mut decision = Decision {
            task: "root".into(),
            declaration: Some("Q".into()),
            source_revision: "a".repeat(40),
            source_sha256: hash.clone(),
            card: Card {
                reader: "reader".into(),
                readback: "Strictly greater than zero.".into(),
                statement_sha256: fingerprint(&blind)?,
            },
            source_reading: None,
            reviewer: "reviewer".into(),
            verdict: Verdict::Faithful,
            rationale: "The inequality is strict.".into(),
        };
        source["revision"] = json!("b".repeat(40));
        assert_eq!(hash, source_fingerprint(&source)?);
        decision.validate("root", Some("Q"), &blind, &hash, true)?;
        assert!(
            serde_json::to_value(&decision)?
                .get("source_reading")
                .is_none()
        );
        decision.source_reading = Some(SourceReading {
            reader: "source".into(),
            source_sha256: hash.clone(),
            statement: "x > 0".into(),
        });
        decision.validate("root", Some("Q"), &blind, &hash, true)?;
        for (field, value) in [
            ("source_sha256", "other"),
            ("reader", " reader "),
            ("reader", "reviewer"),
            ("statement", " "),
        ] {
            let mut data = serde_json::to_value(&decision)?;
            data["source_reading"][field] = json!(value);
            let edited: Decision = serde_json::from_value(data)?;
            assert!(
                edited
                    .validate("root", Some("Q"), &blind, &hash, false)
                    .is_err()
            );
        }
        for (task, name) in [("other", Some("Q")), ("root", Some("P")), ("root", None)] {
            assert!(decision.validate(task, name, &blind, &hash, false).is_err());
        }
        source["passages"] = json!(["x is nonnegative"]);
        assert!(
            decision
                .validate(
                    "root",
                    Some("Q"),
                    &blind,
                    &source_fingerprint(&source)?,
                    false
                )
                .is_err()
        );
        let mut edited = blind.clone();
        edited["declarations"][0]["type"] = json!("x ≥ 0");
        assert!(
            decision
                .validate("root", Some("Q"), &edited, &hash, false)
                .is_err()
        );
        for verdict in [Verdict::Gap, Verdict::Inconclusive] {
            decision.verdict = verdict;
            decision.validate("root", Some("Q"), &blind, &hash, false)?;
            assert!(
                decision
                    .validate("root", Some("Q"), &blind, &hash, true)
                    .is_err()
            );
        }
        decision.reviewer = " reader ".into();
        assert!(
            decision
                .validate("root", Some("Q"), &blind, &hash, false)
                .is_err()
        );
        Ok(())
    }
}
