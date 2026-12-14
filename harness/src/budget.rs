//! One output-token allowance shared by parallel model clients. The batch
//! lock excludes other writers. Reserve before sending the request so a
//! crash, a broken stream or cancellation cannot spend the same tokens twice.
use crate::campaign::checkpoint;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::sync::watch;

#[derive(Debug, thiserror::Error)]
#[error("proof output token budget exhausted")]
pub struct Exhausted;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Balance {
    limit: u64,
    /// Includes reservations that were never settled.
    charged: u64,
    reported: u64,
    #[serde(skip)]
    pending: usize,
}

#[derive(Clone, Debug)]
pub struct OutputBudget(Arc<Shared>);

#[derive(Debug)]
struct Shared {
    path: PathBuf,
    balance: Mutex<Balance>,
    changed: watch::Sender<()>,
}

impl OutputBudget {
    /// Resuming without the option preserves a previous limit. An operator
    /// can raise it explicitly, without resetting usage.
    pub fn open(path: PathBuf, limit: Option<u64>) -> Result<Option<Self>> {
        let balance = if path.try_exists()? {
            let mut old: Balance = serde_json::from_slice(&fs::read(&path)?)?;
            ensure!(
                old.reported <= old.charged && old.charged <= old.limit,
                "invalid proof budget"
            );
            if let Some(limit) = limit {
                ensure!(limit >= old.limit, "cannot reduce an existing proof budget");
                old.limit = limit;
            }
            old
        } else if let Some(limit) = limit {
            Balance {
                limit,
                charged: 0,
                reported: 0,
                pending: 0,
            }
        } else {
            return Ok(None);
        };
        checkpoint(&path, &balance)?;
        Ok(Some(Self(Arc::new(Shared {
            path,
            balance: Mutex::new(balance),
            changed: watch::channel(()).0,
        }))))
    }

    pub fn exhausted(&self) -> bool {
        let state = self.0.balance.lock().unwrap();
        state.pending == 0 && state.charged == state.limit
    }

    pub(crate) async fn authorize(&self, body: &mut Cow<'_, Value>) -> Result<Reservation<'_>> {
        let maximum = body["max_output_tokens"]
            .as_u64()
            .context("missing output cap")?;
        let permit = self.reserve(maximum).await?;
        if permit.tokens < maximum {
            body.to_mut()["max_output_tokens"] = permit.tokens.into();
        }
        Ok(permit)
    }

    async fn reserve(&self, maximum: u64) -> Result<Reservation<'_>> {
        ensure!(maximum > 0, "empty request budget");
        let mut changed = self.0.changed.subscribe();
        loop {
            {
                let mut state = self.0.balance.lock().unwrap();
                let available = state.limit - state.charged;
                // Another worker may return most of its reservation. Wait
                // for it before issuing a needlessly truncated final turn.
                if available >= maximum || state.pending == 0 {
                    let tokens = maximum.min(available);
                    if tokens == 0 {
                        return Err(Exhausted.into());
                    }
                    let mut next = *state;
                    next.charged += tokens;
                    next.pending += 1;
                    checkpoint(&self.0.path, &next)?;
                    *state = next;
                    return Ok(Reservation {
                        shared: &self.0,
                        tokens,
                    });
                }
            }
            changed.changed().await?;
        }
    }
}

pub(crate) struct Reservation<'a> {
    shared: &'a Shared,
    pub tokens: u64,
}

impl Reservation<'_> {
    pub fn finish(self, response: Option<&Value>) -> Result<()> {
        if let Some(tokens) = response.and_then(|r| r["usage"]["output_tokens"].as_u64()) {
            self.settle(tokens)?;
        }
        Ok(())
    }

    pub fn settle(self, used: u64) -> Result<()> {
        ensure!(
            used <= self.tokens,
            "provider exceeded requested output limit"
        );
        let mut state = self.shared.balance.lock().unwrap();
        let mut next = *state;
        next.charged -= self.tokens - used;
        next.reported += used;
        checkpoint(&self.shared.path, &next)?;
        *state = next;
        Ok(())
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.shared.balance.lock().unwrap().pending -= 1;
        self.shared.changed.send_replace(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn parallel_workers_share_unused_output_and_interrupted_reservations_stay_spent()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("proof-budget.json");
        assert!(OutputBudget::open(path.clone(), None)?.is_none());
        let account = OutputBudget::open(path.clone(), Some(100))?.unwrap();
        let first = account.reserve(60).await?;
        let second = account.reserve(35).await?;
        let next = account.reserve(45);
        tokio::pin!(next);
        assert!(futures::poll!(&mut next).is_pending());
        first.settle(12)?;
        let third = next.await?;
        assert_eq!(third.tokens, 45);
        drop(second);
        third.settle(30)?;
        let last = account.reserve(100).await?;
        assert_eq!(last.tokens, 23);
        assert!(!account.exhausted());
        drop(last);
        assert!(account.exhausted());
        let resumed = OutputBudget::open(path.clone(), None)?.unwrap();
        assert!(resumed.reserve(1).await.err().unwrap().is::<Exhausted>());
        assert!(OutputBudget::open(path.clone(), Some(90)).is_err());
        let raised = OutputBudget::open(path.clone(), Some(120))?.unwrap();
        assert!(raised.reserve(21).await?.settle(21).is_err());
        let state: Balance = serde_json::from_slice(&fs::read(path)?)?;
        assert_eq!((state.charged, state.reported), (120, 42));
        Ok(())
    }
}
