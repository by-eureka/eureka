//! One receipt per Chat Completions request, including retries and interrupted streams.
//! The agent's cumulative usage omits failed streams and cannot provide this audit trail.
use super::{Attempt, ModelConfig, Wire};
use anyhow::{Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    fs::{File, Permissions},
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Semaphore, SemaphorePermit};

#[derive(Clone, Debug)]
pub struct TokenLog {
    root: PathBuf,
    state: Arc<Mutex<State>>,
    slots: Arc<Semaphore>,
    primary: bool,
}

#[derive(Debug)]
struct State {
    file: File,
    counts: Counts,
    error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Counts {
    pub started: u64,
    pub finished: u64,
    pub completed: u64,
    pub incomplete_usage: u64,
    pub rejected: Option<u16>,
}

impl TokenLog {
    pub fn create(path: &Path, root: PathBuf, requests: usize) -> Result<Self> {
        ensure!(
            (1..=Semaphore::MAX_PERMITS).contains(&requests),
            "invalid request limit"
        );
        let file = File::create_new(path)?;
        // First Proof collects these files as the host's unprivileged user.
        file.set_permissions(Permissions::from_mode(0o644))?;
        Ok(Self {
            root,
            primary: true,
            slots: Arc::new(Semaphore::new(requests)),
            state: Arc::new(Mutex::new(State {
                file,
                counts: Counts::default(),
                error: None,
            })),
        })
    }

    /// A refusal from a separate reviewer must not cancel the proof search.
    /// Both services still write to the same ledger and share the same limit.
    pub fn reviewer(&self) -> Self {
        Self {
            primary: false,
            ..self.clone()
        }
    }

    // All clients in a competition share this ledger, even when the proof
    // scheduler and the article reviewers are working independently.
    pub(super) async fn acquire(&self) -> SemaphorePermit<'_> {
        self.slots
            .acquire()
            .await
            .expect("request pool never closes")
    }

    pub fn counts(&self) -> Result<Counts> {
        let state = self.state.lock().unwrap();
        if let Some(message) = &state.error {
            anyhow::bail!("cannot write token log: {message}");
        }
        Ok(state.counts)
    }

    pub(super) fn begin<'a>(
        &'a self,
        config: &'a ModelConfig,
        trace: &'a Path,
        agent: &'a str,
        attempt: u32,
    ) -> Result<Call<'a>> {
        ensure!(
            config.wire == Wire::Chat,
            "token log requires Chat Completions"
        );
        let mut state = self.state.lock().unwrap();
        ensure!(state.error.is_none(), "token log unavailable");
        ensure!(
            state.counts.rejected.is_none(),
            "provider rejected credentials or quota"
        );
        state.counts.started += 1;
        Ok(Call {
            log: self,
            number: state.counts.started,
            started_ms: millis(),
            config,
            step: trace.strip_prefix(&self.root).unwrap_or(trace),
            agent,
            attempt,
            status: "cancelled",
            http: None,
            served_model: None,
            usage: Value::Null,
        })
    }
}

fn millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

pub(super) struct Call<'a> {
    log: &'a TokenLog,
    number: u64,
    started_ms: u128,
    config: &'a ModelConfig,
    step: &'a Path,
    agent: &'a str,
    attempt: u32,
    status: &'static str,
    pub http: Option<u16>,
    pub served_model: Option<String>,
    pub usage: Value,
}

impl Call<'_> {
    pub(super) fn primary_unavailable(&self) -> bool {
        self.log.primary && matches!(self.http, None | Some(502..=504))
    }

    pub(super) fn finish(mut self, result: &Result<Attempt>) {
        self.status = match result {
            Ok(Attempt::Done(_)) => "completed",
            Ok(Attempt::Retry(_)) => "retry",
            Ok(Attempt::NotSent(_)) => "not_sent",
            Ok(Attempt::NoReply(_)) => "no_reply",
            Err(_) => "error",
        };
    }
}

// Cancellation drops the in-flight future. Preserve any usage already received.
// Only numeric counts go into the log, never prompts, API errors or credentials.
impl Drop for Call<'_> {
    fn drop(&mut self) {
        let usage = &self.usage;
        let input = usage["prompt_tokens"].as_u64();
        let output = usage["completion_tokens"].as_u64();
        let reasoning = usage["completion_tokens_details"]["reasoning_tokens"]
            .as_u64()
            .or_else(|| usage["reasoning_tokens"].as_u64());
        let cached = usage["prompt_tokens_details"]["cached_tokens"]
            .as_u64()
            .or_else(|| usage["prompt_cache_hit_tokens"].as_u64());
        let record = json!({
            "call": self.number, "started_ms": self.started_ms, "ended_ms": millis(),
            "step": self.step, "agent": self.agent, "try": self.attempt,
            "provider": self.config.base_url, "model": self.config.model,
            "served_model": self.served_model, "http_status": self.http, "status": self.status,
            "input_tokens": input, "cached_input_tokens": cached,
            "output_tokens": output, "reasoning_tokens": reasoning,
            "total_tokens": usage["total_tokens"].as_u64()
        });
        let line = format!("{record}\n");
        let mut state = self.log.state.lock().unwrap();
        if let Err(error) = state.file.write_all(line.as_bytes()) {
            state.error = Some(error.to_string());
        }
        state.counts.finished += 1;
        if self.status == "completed" {
            state.counts.completed += 1;
            if input.is_none() || output.is_none() || reasoning.is_none() {
                state.counts.incomplete_usage += 1;
            }
        }
        if self.log.primary && matches!(self.http, Some(401..=403)) {
            state.counts.rejected = self.http;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model_fixture::config, responses::chat::Stream};

    #[test]
    fn a_retry_and_a_cancelled_stream_have_distinct_receipts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("tokens.jsonl");
        let trace = dir.path().join("p001/planner/trace.jsonl");
        let log = TokenLog::create(&path, dir.path().to_owned(), 3)?;
        let config = config(Wire::Chat);
        let start = |attempt| log.begin(&config, &trace, "lead", attempt);
        let mut first = start(1)?;
        first.http = Some(429);
        first.finish(&Ok(Attempt::Retry("sensitive response".into())));
        let mut second = start(2)?;
        // The final usage-only chunk can arrive before a stream is interrupted.
        Stream::default().push_logged(
            r#"{"model":"served-name","choices":[],"usage":{"prompt_tokens":2810,"total_tokens":23093,"completion_tokens":20283,"completion_tokens_details":{"reasoning_tokens":16667}}}"#,
            Some(&mut second),
        )?;
        drop(second);
        let lines = std::fs::read_to_string(path)?;
        assert!(!lines.contains("sensitive") && !lines.contains("fixture"));
        let rows: Vec<Value> = lines
            .lines()
            .map(serde_json::from_str)
            .collect::<Result<_, _>>()?;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["http_status"], 429);
        assert_eq!(rows[0]["status"], "retry");
        assert!(rows[0]["reasoning_tokens"].is_null());
        assert_eq!(rows[1]["try"], 2);
        assert_eq!(rows[1]["status"], "cancelled");
        assert_eq!(rows[1]["served_model"], "served-name");
        assert_eq!(rows[1]["step"], "p001/planner/trace.jsonl");
        assert_eq!(rows[1]["reasoning_tokens"], 16667);
        assert_eq!(rows[1]["total_tokens"], 23093);
        assert_eq!(log.counts()?.finished, 2);
        Ok(())
    }

    #[tokio::test]
    async fn clients_share_the_request_limit_and_release_on_drop() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let log = TokenLog::create(&dir.path().join("usage"), dir.path().to_owned(), 3)?;
        let other = log.clone();
        let first = log.acquire().await;
        let _second = other.acquire().await;
        let _third = log.acquire().await;
        assert!(other.slots.try_acquire().is_err());
        drop(first);
        assert!(other.slots.try_acquire().is_ok());
        Ok(())
    }
}
