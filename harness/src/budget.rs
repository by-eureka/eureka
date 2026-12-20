//! One output-token allowance shared by parallel model clients. The batch
//! lock excludes other writers. Reserve before sending the request so a
//! crash, a broken stream or cancellation cannot spend the same tokens twice.
use crate::campaign::checkpoint;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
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
pub struct OutputBudget {
    shared: Arc<Shared>,
    /// A restricted client leaves this many tokens for later work. All
    /// reservations and settlements still use the same persistent account.
    keep: u64,
}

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
        Ok(Some(Self {
            shared: Arc::new(Shared {
                path,
                balance: Mutex::new(balance),
                changed: watch::channel(()).0,
            }),
            keep: 0,
        }))
    }

    /// A view can only narrow its parent's allowance. This does not create
    /// a reservation or lock out other clients while the view is idle.
    pub fn preserving(&self, tokens: u64) -> Self {
        Self {
            shared: self.shared.clone(),
            keep: self.keep.saturating_add(tokens),
        }
    }

    fn available(&self, state: &Balance) -> u64 {
        (state.limit - state.charged).saturating_sub(self.keep)
    }

    pub fn remaining(&self) -> u64 {
        self.available(&self.shared.balance.lock().unwrap())
    }

    pub fn exhausted(&self) -> bool {
        let state = self.shared.balance.lock().unwrap();
        state.pending == 0 && self.available(&state) == 0
    }

    pub(crate) async fn reserve(&self, maximum: u64) -> Result<Reservation<'_>> {
        ensure!(maximum > 0, "empty request budget");
        let mut changed = self.shared.changed.subscribe();
        loop {
            {
                let mut state = self.shared.balance.lock().unwrap();
                let available = self.available(&state);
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
                    checkpoint(&self.shared.path, &next)?;
                    *state = next;
                    return Ok(Reservation {
                        shared: &self.shared,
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
    async fn optional_work_cannot_spend_the_provers_reserve() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("proof-budget.json");
        let account = OutputBudget::open(path.clone(), Some(100))?.unwrap();
        let planner = account.preserving(40);
        let peer = planner.preserving(10);
        let request = peer.reserve(100).await?;
        assert_eq!(request.tokens, 50);
        let next = planner.reserve(100);
        tokio::pin!(next);
        assert!(futures::poll!(&mut next).is_pending());
        request.settle(20)?;
        let final_plan = next.await?;
        assert_eq!(final_plan.tokens, 40);
        drop(final_plan);
        assert!(peer.exhausted() && planner.exhausted());
        assert!(planner.reserve(1).await.err().unwrap().is::<Exhausted>());
        assert_eq!(account.remaining(), 40);
        account.reserve(30).await?.settle(15)?;
        assert_eq!(OutputBudget::open(path, None)?.unwrap().remaining(), 25);
        Ok(())
    }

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
