//! Append-only events and durable artifacts, outside the writable sandbox.
//!
//! The whole run shares one Trace. Events are appended without fsync; files
//! written with `artifact` (candidate.lean, result.json, ...) are replaced
//! atomically and synced. Use a new trace file for each run: the file is
//! appended to and attempt IDs start from 1 again. Traces contain full prompts
//! and source code.
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Trace {
    pub(crate) path: PathBuf,
    agent: Option<crate::coordination::Agent>,
    // Locked per line so concurrent attempts don't interleave.
    file: Mutex<File>,
    error: Mutex<Option<String>>,
}

impl Trace {
    pub(crate) fn open_capture(enabled: bool, path: &Path) -> Result<Option<Self>> {
        if enabled {
            Ok(Some(
                Self::open(path).with_context(|| format!("open {}", path.display()))?,
            ))
        } else {
            Ok(None)
        }
    }

    pub fn open(path: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)?;
        Ok(Self {
            path: path.to_owned(),
            file: Mutex::new(file),
            agent: None,
            error: Mutex::new(None),
        })
    }

    pub fn with_agent(mut self, agent: Option<crate::coordination::Agent>) -> Self {
        self.agent = agent;
        self
    }

    /// `event` doesn't return errors, so a failed write is remembered and
    /// reported here. agent.rs calls this before every model turn.
    pub fn check(&self) -> Result<()> {
        if let Some(error) = &*self.error.lock().unwrap() {
            bail!("trace write failed: {error}");
        }
        Ok(())
    }

    pub fn event(&self, attempt: &str, kind: &str, fields: Value) {
        if let Some(agent) = &self.agent
            && let Err(error) = agent.record_event(attempt, kind, &fields)
        {
            *self.error.lock().unwrap() = Some(error.to_string());
        }
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let mut record = json!({"ts_ms": ms, "attempt": attempt, "event": kind});
        if let (Some(r), Some(f)) = (record.as_object_mut(), fields.as_object()) {
            r.extend(f.clone());
        }
        let mut line = serde_json::to_vec(&record).expect("JSON value");
        line.push(b'\n');
        if let Err(error) = self.file.lock().unwrap().write_all(&line) {
            eprintln!("trace write failed: {error}");
            *self.error.lock().unwrap() = Some(error.to_string());
        }
    }
}

/// Capture a structured model request or response with its destination in any diagnostic.
pub(crate) fn json_artifact(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    let bytes =
        serde_json::to_vec(value).with_context(|| format!("serialize {}", path.display()))?;
    artifact(path, &bytes).with_context(|| format!("write {}", path.display()))
}

/// Atomic, durable replacement in a private directory never mounted in a sandbox.
/// The parent must exist. A leftover `.tmp` file (from a crash or a concurrent
/// write to the same path) makes this fail rather than get overwritten.
pub fn artifact(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = path.with_extension("tmp");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let result = (|| -> Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&temp, path)?;
        File::open(path.parent().expect("artifact parent"))?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn retired_swarm_workers_keep_their_trace_but_cannot_update_the_board() {
        use crate::coordination::{Board, Peer};

        let dir = tempfile::tempdir().unwrap();
        let peer = Peer {
            id: "base".into(),
            capability: "prove",
            assignment: "prove the base case".into(),
            targets: vec![],
        };
        let board = Board::open(dir.path(), "plan", std::iter::once(peer)).unwrap();
        let agent = board.activate("base", "first", &[]).unwrap();
        let path = dir.path().join("events.jsonl");
        let trace = Trace::open(&path).unwrap().with_agent(Some(agent));
        trace.event("attempt-000001", "attempt_start", json!({"role": "Lead"}));
        trace.check().unwrap();
        board.activate("base", "retry", &[]).unwrap();
        let before = Board::graph(dir.path()).unwrap();
        assert!(
            before["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["kind"] == "spawn")
        );
        trace.event(
            "attempt-000001",
            "attempt_end",
            json!({"status": "verified"}),
        );
        assert!(
            trace
                .check()
                .unwrap_err()
                .to_string()
                .contains("retired task attempt")
        );
        assert_eq!(Board::graph(dir.path()).unwrap(), before);
        let log = std::fs::read_to_string(&path).unwrap();
        let last: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
        assert_eq!(last["event"], "attempt_end");
    }

    #[test]
    fn concurrent_events_append_complete_records_and_reopening_preserves_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("trace.jsonl");
        let trace = Trace::open(&path).unwrap();
        std::thread::scope(|scope| {
            for agent in 0..4 {
                let trace = &trace;
                scope.spawn(move || {
                    for turn in 0..8 {
                        trace.event(&agent.to_string(), "model", json!({"turn": turn}));
                    }
                });
            }
        });
        trace.check().unwrap();
        drop(trace);
        Trace::open(&path)
            .unwrap()
            .event("controller", "done", Value::Null);
        let lines = std::fs::read_to_string(&path).unwrap();
        assert!(lines.ends_with('\n'));
        let mut expected: BTreeSet<_> = (0..4)
            .flat_map(|agent| (0..8).map(move |turn| (agent.to_string(), turn)))
            .collect();
        let mut records: Vec<Value> = lines
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        let last = records.pop().unwrap();
        assert_eq!(last["attempt"], "controller");
        assert_eq!(last["event"], "done");
        for record in records {
            assert!(record["ts_ms"].is_u64());
            assert_eq!(record["event"], "model");
            assert!(expected.remove(&(
                record["attempt"].as_str().unwrap().to_owned(),
                record["turn"].as_u64().unwrap()
            )));
        }
        assert!(expected.is_empty());
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o077,
            0
        );
    }

    #[test]
    fn artifact_replacement_preserves_the_previous_receipt_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("result.json");
        artifact(&path, b"first").unwrap();
        artifact(&path, b"second").unwrap();
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, b"another writer").unwrap();
        assert!(artifact(&path, b"third").is_err());
        assert_eq!(std::fs::read(&tmp).unwrap(), b"another writer");
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        let directory = dir.path().join("directory");
        std::fs::create_dir(&directory).unwrap();
        assert!(artifact(&directory, b"cannot replace directory").is_err());
        assert!(!directory.with_extension("tmp").exists());
        assert!(directory.is_dir());
    }

    #[test]
    fn capture_is_optional_and_reports_its_destination_when_open_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stream.jsonl");
        assert!(Trace::open_capture(false, &path).unwrap().is_none());
        assert!(!path.exists());
        let capture = Trace::open_capture(true, &path).unwrap().unwrap();
        capture.event("lead", "start", json!({}));
        capture.check().unwrap();
        let event: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(event["event"], "start");
        let error = Trace::open_capture(true, dir.path())
            .err()
            .expect("opened a directory");
        assert_eq!(error.to_string(), format!("open {}", dir.path().display()));
    }

    #[test]
    fn json_artifact_errors_identify_the_destination_and_preserve_the_previous_receipt() {
        struct Unserializable;

        impl serde::Serialize for Unserializable {
            fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("cannot serialize fixture"))
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("result.json");
        let receipt = json!({"status": "verified"});
        json_artifact(&path, &receipt).unwrap();
        let previous = std::fs::read(&path).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&previous).unwrap(), receipt);
        let error = json_artifact(&path, &Unserializable).unwrap_err();
        assert_eq!(error.to_string(), format!("serialize {}", path.display()));
        assert_eq!(error.root_cause().to_string(), "cannot serialize fixture");
        assert!(!path.with_extension("tmp").exists());
        assert_eq!(std::fs::read(&path).unwrap(), previous);

        std::fs::write(path.with_extension("tmp"), "pending receipt").unwrap();
        let error = json_artifact(&path, &json!({"status": "failed"})).unwrap_err();
        assert_eq!(error.to_string(), format!("write {}", path.display()));
        assert_eq!(std::fs::read(&path).unwrap(), previous);
        assert_eq!(
            std::fs::read_to_string(path.with_extension("tmp")).unwrap(),
            "pending receipt"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn failed_writes_are_reported_by_the_next_trace_check() {
        let trace = Trace::open(Path::new("/dev/full")).unwrap();
        trace.event("lead", "model", json!({}));
        assert!(
            trace
                .check()
                .unwrap_err()
                .to_string()
                .contains("trace write failed")
        );
    }
}
