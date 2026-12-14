//! Rebuild a bounded record from retired runs on the path to the current
//! proof. Neither task IDs nor imports in this record authorize proof reuse.
use super::{Premise, Reason, Retired, Status};
use anyhow::Result;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct History {
    entries: Vec<(Premise, usize)>,
}

impl History {
    // Limit only the extra context. The last split, including all its
    // counterexamples, is always presented in full.
    const BYTES: usize = 64 * 1024;

    pub(super) fn remember(&mut self, split: &Retired) -> Result<()> {
        for task in split.premises() {
            let refuted = split.source.report.tasks[&task.id].status == Status::Refuted;
            let stalled = matches!(&split.reason, Reason::Exhausted(ids) if ids.contains(&task.id));
            if refuted || stalled {
                self.push(split.premise(task)?)?;
            }
        }
        Ok(())
    }

    fn push(&mut self, premise: Premise) -> Result<()> {
        let size = serde_json::to_vec(&premise)?.len() + 1;
        if size > Self::BYTES {
            return Ok(());
        }
        self.entries.retain(|(old, _)| old != &premise);
        // Newest first within each class. A series of timeouts should
        // never evict a checked counterexample.
        let index = if premise.status == Status::Refuted {
            0
        } else {
            self.entries
                .partition_point(|(old, _)| old.status == Status::Refuted)
        };
        self.entries.insert(index, (premise, size));
        let mut left = Self::BYTES;
        self.entries.retain(|(_, n)| {
            if *n > left {
                return false;
            }
            left -= n;
            true
        });
        Ok(())
    }

    pub(super) fn include_in(&self, packet: &mut Value) {
        if self.entries.is_empty() {
            return;
        }
        let examples: Vec<_> = self.entries.iter().map(|(p, _)| p).collect();
        packet["earlier_attempts"] = json!({
            "lemmas": examples,
            "context": "These IDs are local to older splits. Compare the statements even if names changed. \
                A refuted lemma has a checked negation. Failure means the prover ran out of turns. \
                Only verified lemmas in the latest split are available for reuse."
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn premise(id: &str, proof: Option<&str>) -> Premise {
        Premise {
            id: id.into(),
            lean: format!("theorem {id} : False := by sorry"),
            imports: Vec::new(),
            status: if proof.is_some() {
                Status::Refuted
            } else {
                Status::Failed
            },
            proof_of_negation: proof.map(String::from),
        }
    }

    #[test]
    fn earlier_context_prefers_complete_counterexamples_to_repeated_stalls() -> Result<()> {
        let mut history = History::default();
        let proof = "theorem counterexample : ¬ False := id";
        history.push(premise("old", Some(proof)))?;
        history.push(premise("stalled", None))?;
        history.push(premise("stalled", None))?;
        history.push(premise("oversized", Some(&" ".repeat(History::BYTES))))?;
        let mut big = premise("other", None);
        big.lean = " ".repeat(History::BYTES - 100);
        history.push(big)?;
        let mut packet = json!({});
        history.include_in(&mut packet);
        let lemmas = &packet["earlier_attempts"]["lemmas"];
        assert_eq!(lemmas.as_array().unwrap().len(), 2);
        assert_eq!(lemmas[0]["proof_of_negation"], proof);
        assert_eq!(lemmas[1]["id"], "stalled");
        assert!(lemmas[1].get("proof_of_negation").is_none());
        Ok(())
    }
}
