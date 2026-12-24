//! Durable advisory coordination. Only the controller can activate an attempt or commit its outcome.
use crate::{
    beam::ToolSpec,
    tools::{Ctx, Tool},
};
use anyhow::{Context, Result, bail, ensure};
use futures::future::BoxFuture;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[derive(Clone, Debug)]
pub struct Board {
    path: PathBuf,
    has_peers: bool,
}

#[derive(Clone, Debug)]
pub struct Agent {
    board: Board,
    id: String,
    generation: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Op {
    Note {
        kind: Note,
        artifact: String,
    },
    Send {
        to: String,
        body: String,
    },
    Broadcast {
        body: String,
    },
    Subscribe {
        topic: String,
    },
    #[serde(alias = "signal")]
    Publish {
        topic: String,
        body: String,
    },
    #[serde(alias = "receive")]
    Observe {
        #[serde(default)]
        after: i64,
    },
    #[serde(skip_deserializing)]
    Inbox {
        offset: i64,
    },
    #[serde(skip_deserializing)]
    Peers {
        after: Option<String>,
        active_only: bool,
    },
    Read {
        key: String,
    },
    Write {
        key: String,
        expected: i64,
        value: String,
        fence: Option<i64>,
    },
    Lock {
        key: String,
        ttl_seconds: u32,
    },
    Release {
        key: String,
        fence: i64,
    },
    Discover {
        capability: Option<String>,
        query: Option<String>,
        after: Option<String>,
    },
    Transition {
        state: String,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Note {
    Plan,
    Reason,
    Act,
    Reflect,
    Remember,
    Recall,
    Evaluate,
    Learn,
    Escalate,
    Bid,
    Vote,
    Critique,
    Delegate,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    operation: Op,
    request_id: Option<String>,
    #[serde(default)]
    after: Vec<i64>,
}

impl Request {
    fn parse(args: Value) -> Result<Self> {
        ensure!(
            args["operation"].get("request_id").is_none(),
            "move request_id to the top level alongside operation"
        );
        Ok(serde_json::from_value(args)?)
    }
}

fn key(k: &str) -> Result<()> {
    ensure!(
        !k.is_empty()
            && k.len() <= 128
            && k.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)),
        "invalid key"
    );
    Ok(())
}
fn body(s: &str) -> Result<()> {
    ensure!(
        !s.trim().is_empty() && s.len() <= 2048,
        "expected nonblank text up to 2048 UTF-8 bytes, got {} bytes",
        s.len()
    );
    Ok(())
}

pub struct Peer {
    pub id: String,
    pub capability: &'static str,
    pub assignment: String,
    pub targets: Vec<String>,
}

impl Board {
    pub fn open(root: &Path, plan: &str, peers: impl Iterator<Item = Peer>) -> Result<Self> {
        let mut board = Self {
            path: root.join("coordination.sqlite3"),
            has_peers: false,
        };
        let mut db = board.connection()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS project(hash TEXT PRIMARY KEY);
          CREATE TABLE IF NOT EXISTS actions(id INTEGER PRIMARY KEY,actor TEXT NOT NULL,generation TEXT NOT NULL,kind TEXT NOT NULL,detail TEXT NOT NULL);
          CREATE INDEX IF NOT EXISTS actor_order ON actions(actor,id);
          CREATE TABLE IF NOT EXISTS edges(parent INTEGER NOT NULL,child INTEGER NOT NULL,relation TEXT NOT NULL,PRIMARY KEY(parent,child,relation));
          CREATE TABLE IF NOT EXISTS deliveries(seq INTEGER PRIMARY KEY,action INTEGER NOT NULL);
          CREATE TABLE IF NOT EXISTS agents(id TEXT PRIMARY KEY, capability TEXT NOT NULL, generation TEXT, state TEXT NOT NULL);
          CREATE VIEW IF NOT EXISTS recipients AS
            SELECT id FROM agents WHERE state NOT IN ('verified','reported','refuted');
          CREATE TABLE IF NOT EXISTS catalog(id TEXT PRIMARY KEY,assignment TEXT NOT NULL,targets TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS events(seq INTEGER PRIMARY KEY, channel TEXT NOT NULL, sender TEXT NOT NULL, body TEXT NOT NULL);
          CREATE INDEX IF NOT EXISTS channels ON events(channel,seq);
          CREATE TABLE IF NOT EXISTS subscriptions(actor TEXT,channel TEXT,PRIMARY KEY(actor,channel));
          CREATE TABLE IF NOT EXISTS cells(key TEXT PRIMARY KEY,rev INTEGER NOT NULL DEFAULT 0,value TEXT,epoch INTEGER NOT NULL DEFAULT 0,owner TEXT,expiry INTEGER);
          CREATE TABLE IF NOT EXISTS requests(actor TEXT,generation TEXT,nonce TEXT,operation TEXT,result TEXT,PRIMARY KEY(actor,generation,nonce));")?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS cell_actions(key TEXT PRIMARY KEY,action INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS spawns(generation TEXT,child TEXT,action INTEGER,PRIMARY KEY(generation,child));")?;
        let existing: Option<String> = tx
            .query_row("SELECT hash FROM project", [], |r| r.get(0))
            .optional()?;
        ensure!(
            existing.as_deref().is_none_or(|s| s == plan),
            "board belongs to a different plan"
        );
        tx.execute("INSERT OR IGNORE INTO project VALUES (?)", [plan])?;
        for peer in peers {
            key(&peer.id)?;
            tx.execute(
                "INSERT OR IGNORE INTO agents VALUES(?,?,NULL,'pending')",
                params![peer.id, peer.capability],
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO catalog VALUES(?,?,?)",
                params![
                    peer.id,
                    peer.assignment,
                    serde_json::to_string(&peer.targets)?
                ],
            )?;
        }
        board.has_peers = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM agents LIMIT 1 OFFSET 1)",
            [],
            |r| r.get(0),
        )?;
        tx.commit()?;
        Ok(board)
    }
    /// Repair an interruption between publication of the task receipt and its action.
    pub fn reconcile(
        &self,
        id: &str,
        generation: &str,
        state: &str,
        hash: Option<&str>,
    ) -> Result<()> {
        let db = self.connection()?;
        let active: Option<String> =
            db.query_row("SELECT generation FROM agents WHERE id=?", [id], |r| {
                r.get(0)
            })?;
        if active.as_deref() == Some(generation) {
            Agent {
                board: self.clone(),
                id: id.into(),
                generation: generation.into(),
            }
            .finish(state, hash.is_some(), hash)?;
        } else if hash.is_some() && active.is_none() {
            let mut db = self.connection()?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            // Legacy receipts predate the action log. Once a task has a history,
            // replaying an older receipt must never replace a newer outcome.
            let restored = tx.execute(
                "UPDATE agents SET state=?1 WHERE id=?2 AND generation IS NULL
                 AND NOT EXISTS (SELECT 1 FROM actions WHERE actor=?2)",
                params![state, id],
            )?;
            if restored == 1 {
                append(
                    &tx,
                    id,
                    generation,
                    "restore",
                    &json!({"state":state,"artifact_sha256":hash}).to_string(),
                )?;
            }
            tx.commit()?;
        }
        Ok(())
    }
    /// Called by the sole coordinator after it has reconciled saved receipts
    /// under the run lock. Any remaining owners are from an interrupted run.
    pub fn retire_interrupted(&self) -> Result<()> {
        let db = self.connection()?;
        let mut q = db.prepare("SELECT id,generation FROM agents WHERE generation IS NOT NULL")?;
        let interrupted = q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, generation) in interrupted {
            self.reconcile(&id, &generation, "interrupted", None)?;
        }
        Ok(())
    }

    pub fn graph(path: &Path) -> Result<Value> {
        let mut db = Connection::open_with_flags(
            path.join("coordination.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        db.busy_timeout(Duration::from_secs(15))?;
        let tx = db.transaction()?;
        let nodes = tx.prepare("SELECT id,actor,generation,kind,detail FROM actions ORDER BY id")?
            .query_map([], |r| {
                let text: String = r.get(4)?;
                let detail = serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text));
                Ok(json!({"id":r.get::<_,i64>(0)?, "actor":r.get::<_,String>(1)?,
                        "attempt":r.get::<_,String>(2)?, "kind":r.get::<_,String>(3)?, "detail":detail}))
            })?.collect::<rusqlite::Result<Vec<_>>>()?;
        let edges = tx
            .prepare("SELECT parent,child,relation FROM edges ORDER BY child,parent,relation")?
            .query_map([], |r| {
                Ok(json!({"from":r.get::<_,i64>(0)?,"to":r.get::<_,i64>(1)?,
                "kind":r.get::<_,String>(2)?}))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(json!({"schema":1,"nodes":nodes,"edges":edges}))
    }
    fn connection(&self) -> Result<Connection> {
        let db = Connection::open(&self.path)?;
        db.busy_timeout(Duration::from_secs(15))?;
        Ok(db)
    }
    pub fn activate(&self, id: &str, generation: &str, parents: &[String]) -> Result<Agent> {
        let mut db = self.connection()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(
            tx.execute(
                "UPDATE agents SET generation=?,state='working' WHERE id=?",
                params![generation, id]
            )? == 1,
            "unknown task"
        );
        let action = append(&tx, id, generation, "start", "")?;
        for parent in parents {
            tx.execute("INSERT OR IGNORE INTO edges SELECT max(id),?,'prerequisite' FROM actions WHERE actor=? AND kind IN ('commit','restore') HAVING count(*)>0",params![action,parent])?;
        }
        tx.commit()?;
        Ok(Agent {
            board: self.clone(),
            id: id.into(),
            generation: generation.into(),
        })
    }
}

fn append(
    tx: &Transaction<'_>,
    actor: &str,
    generation: &str,
    kind: &str,
    detail: &str,
) -> Result<i64> {
    tx.execute(
        "INSERT INTO actions(actor,generation,kind,detail) VALUES(?,?,?,?)",
        params![actor, generation, kind, detail],
    )?;
    let id = tx.last_insert_rowid();
    tx.execute("INSERT INTO edges SELECT max(id),?,'next' FROM actions WHERE actor=? AND id<? HAVING count(*)>0",params![id,actor,id])?;
    Ok(id)
}

impl Agent {
    // Runtime-owned fields only. Prompts, tool output and model reasoning stay out
    // of this projection. A helper has its own serial history.
    pub fn record_event(&self, worker: &str, event: &str, fields: &Value) -> Result<()> {
        let (kind, detail) = match event {
            "attempt_start" => ("spawn", json!({"role":fields["role"]})),
            "child_spawn" => ("delegate", json!({"child":fields["child"]})),
            "child_collected" => ("gather", json!({"child":fields["child"]})),
            "tool_start" => ("invoke", json!({"tool":fields["name"]})),
            "tool" => (
                "return",
                json!({"tool":fields["name"],"error":fields["error"]}),
            ),
            "verification_start" => ("verify", json!({"trigger":fields["trigger"]})),
            "attempt_end" => ("finish", json!({"status":fields["status"]})),
            _ => return Ok(()),
        };
        let lane = |id: &str| {
            if id == "attempt-000001" {
                self.id.clone()
            } else {
                format!("{}/{}/{}", self.id, self.generation, id)
            }
        };
        let mut db = self.board.connection()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let active: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM agents WHERE id=? AND generation=?)",
            params![self.id, self.generation],
            |r| r.get(0),
        )?;
        ensure!(active, "retired task attempt");
        let action = append(
            &tx,
            &lane(worker),
            &self.generation,
            kind,
            &detail.to_string(),
        )?;
        match event {
            "child_spawn" => {
                tx.execute(
                    "INSERT INTO spawns VALUES(?,?,?)",
                    params![self.generation, fields["child"].as_str(), action],
                )?;
            }
            "attempt_start" => {
                tx.execute("INSERT INTO edges SELECT action,?,'delegated' FROM spawns WHERE generation=? AND child=?",
                    params![action,self.generation,worker])?;
            }
            "child_collected" => {
                let child = lane(fields["child"].as_str().context("missing child ID")?);
                tx.execute("INSERT INTO edges SELECT max(id),?,'gathered' FROM actions WHERE actor=? AND generation=? AND kind='finish' HAVING count(*)>0",
                    params![action,child,self.generation])?;
            }
            _ => {}
        }
        tx.commit()?;
        Ok(())
    }
    pub fn finish(&self, state: &str, accepted: bool, evidence: Option<&str>) -> Result<()> {
        let mut db = self.board.connection()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let kind = if accepted { "commit" } else { "retire" };
        let detail = json!({"state":state,"artifact_sha256":evidence}).to_string();
        let changed = tx.execute(
            "UPDATE agents SET state=?,generation=NULL WHERE id=? AND generation=?",
            params![state, self.id, self.generation],
        )?;
        if changed == 1 {
            append(&tx, &self.id, &self.generation, kind, &detail)?;
        } else {
            // A lost acknowledgement can repeat the latest completion. A new
            // activation appends its own action and fences the previous owner.
            let repeated: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM
                   (SELECT generation,kind,detail FROM actions WHERE actor=? ORDER BY id DESC LIMIT 1)
                 WHERE generation=? AND kind=? AND detail=?)",
                params![self.id, self.generation, kind, detail],
                |row| row.get(0),
            )?;
            ensure!(repeated, "stale task attempt or conflicting completion");
        }
        tx.commit()?;
        Ok(())
    }
    fn apply(&self, op: Op, nonce: Option<&str>, after: &[i64]) -> Result<Value> {
        let write = !matches!(
            &op,
            Op::Observe { .. }
                | Op::Read { .. }
                | Op::Discover { .. }
                | Op::Inbox { .. }
                | Op::Peers { .. }
        );
        let mut db = self.board.connection()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(after.len() <= 32, "at most 32 causal parents");
        let active: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM agents WHERE id=? AND generation=?)",
            params![self.id, self.generation],
            |r| r.get(0),
        )?;
        ensure!(active, "retired task attempt");
        let encoded = serde_json::to_string(&(&op, after))?;
        if write {
            let nonce =
                nonce.context("writes require a top-level request_id alongside operation")?;
            key(nonce)?;
            if let Some((old,result))=tx.query_row("SELECT operation,result FROM requests WHERE actor=? AND generation=? AND nonce=?",params![self.id,self.generation,nonce],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional()? {
                ensure!(encoded==old,"request_id already used for another operation"); return Ok(serde_json::from_str(&result)?)
            }
            let count: i64 = tx.query_row(
                "SELECT count(*) FROM requests WHERE actor=? AND generation=?",
                params![self.id, self.generation],
                |r| r.get(0),
            )?;
            ensure!(count < 128, "attempt coordination write limit reached");
        }
        let mut kind = serde_json::to_value(&op)?["op"]
            .as_str()
            .unwrap()
            .to_owned();
        if let Op::Note { kind: note, .. } = &op {
            kind = serde_json::to_value(note)?.as_str().unwrap().to_owned();
            if kind == "plan" {
                kind = "note_plan".into();
            }
        }
        let action = append(
            &tx,
            &self.id,
            &self.generation,
            &kind,
            &serde_json::to_string(&op)?,
        )?;
        for parent in after {
            ensure!(
                *parent < action
                    && tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM actions WHERE id=?)",
                        [parent],
                        |r| r.get::<_, bool>(0)
                    )?,
                "unknown causal parent"
            );
            tx.execute(
                "INSERT OR IGNORE INTO edges VALUES(?,?,'after')",
                params![parent, action],
            )?;
        }
        let owner = format!("{}/{}", self.id, self.generation);
        let mut result = match op {
            Op::Note { artifact, .. } => {
                body(&artifact)?;
                json!({"recorded":true})
            }
            Op::Send { to, body: msg } => {
                let already_sent:i64 = tx.query_row("SELECT count(*) FROM actions WHERE actor=? AND generation=? AND kind='send' AND id<?",
                    params![self.id,self.generation,action], |r|r.get(0))?;
                ensure!(already_sent < 32, "task message limit reached");
                ensure!(
                    tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM recipients WHERE id=?)",
                        [&to],
                        |r| r.get::<_, bool>(0)
                    )?,
                    "unknown recipient or task already finished: {to}"
                );
                self.emit(&tx, format!("agent/{to}"), &msg)?
            }
            Op::Broadcast { body: msg } => self.emit(&tx, "all".into(), &msg)?,
            Op::Publish { topic, body: msg } => {
                key(&topic)?;
                self.emit(&tx, format!("topic/{topic}"), &msg)?
            }
            Op::Subscribe { topic } => {
                key(&topic)?;
                tx.execute(
                    "INSERT OR IGNORE INTO subscriptions VALUES(?,?)",
                    params![self.id, format!("topic/{topic}")],
                )?;
                json!("subscribed")
            }
            Op::Observe { after } => {
                ensure!(after >= 0, "invalid event cursor");
                let mut q=tx.prepare("SELECT seq,channel,sender,body FROM events WHERE seq>? AND (channel=? OR channel='all' OR channel IN (SELECT channel FROM subscriptions WHERE actor=?)) ORDER BY seq LIMIT 16")?;
                let records=q.query_map(params![after,format!("agent/{}",self.id),self.id],|r|Ok(json!({"seq":r.get::<_,i64>(0)?,"channel":r.get::<_,String>(1)?,"from":r.get::<_,String>(2)?,"body":r.get::<_,String>(3)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
                json!({"next":records.last().and_then(|e|e["seq"].as_i64()).unwrap_or(after),"events":records})
            }
            Op::Inbox { offset } => {
                let channel = format!("agent/{}", self.id);
                let count: i64 = tx.query_row(
                    "SELECT count(*) FROM events WHERE channel=?",
                    [&channel],
                    |r| r.get(0),
                )?;
                ensure!((0..=count).contains(&offset), "offset past end of inbox");
                let mut q = tx.prepare("SELECT seq,sender,body FROM events WHERE channel=? ORDER BY seq LIMIT 16 OFFSET ?")?;
                let events = q.query_map(params![channel,offset], |r|Ok(json!({"seq":r.get::<_,i64>(0)?,"from":r.get::<_,String>(1)?,"body":r.get::<_,String>(2)?})))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                json!({"events":events,"next_offset":offset+events.len() as i64})
            }
            Op::Peers { after, active_only } => {
                // Filter before LIMIT so a page of completed work cannot hide the next lead.
                let mut q = tx.prepare(
                    "SELECT id FROM recipients JOIN agents USING (id)
                     WHERE id > ? AND id <> ? AND (NOT ? OR generation IS NOT NULL)
                     ORDER BY id LIMIT 32",
                )?;
                let ids = q.query_map(
                    params![after.unwrap_or_default(), self.id, active_only],
                    |r| r.get::<_, String>(0),
                )?;
                json!(ids.collect::<rusqlite::Result<Vec<_>>>()?)
            }
            Op::Discover {
                capability,
                query,
                after,
            } => {
                let mut q = tx.prepare("SELECT a.id,a.capability,a.state,c.assignment,c.targets,a.generation IS NOT NULL FROM agents a JOIN catalog c ON c.id=a.id
                    WHERE a.id>?1 AND (?2 IS NULL OR a.capability=?2)
                    AND instr(lower(a.id || ' ' || c.assignment || ' ' || c.targets), lower(?3))>0 ORDER BY a.id LIMIT 32")?;
                let rows = q.query_map(params![after.unwrap_or_default(),capability,query.unwrap_or_default()], |r| {
                    let targets:String = r.get(4)?;
                    Ok(json!({"id":r.get::<_,String>(0)?,"capability":r.get::<_,String>(1)?,"state":r.get::<_,String>(2)?,
                        "assignment":r.get::<_,String>(3)?, "active":r.get::<_,bool>(5)?, "targets":serde_json::from_str::<Vec<String>>(&targets).map_err(|e|
                            rusqlite::Error::FromSqlConversionFailure(4,rusqlite::types::Type::Text,Box::new(e)))?}))
                })?.collect::<rusqlite::Result<Vec<_>>>()?;
                json!(rows)
            }
            Op::Read { key: k } => {
                key(&k)?;
                tx.execute("INSERT OR IGNORE INTO edges SELECT action,?,'read_from' FROM cell_actions WHERE key=?",params![action,k])?;
                tx.query_row("SELECT rev,value FROM cells WHERE key=?", [k], |r| {
                    Ok(json!({"revision":r.get::<_,i64>(0)?,"value":r.get::<_,Option<String>>(1)?}))
                })
                .optional()?
                .unwrap_or(json!({"revision":0,"value":null}))
            }
            Op::Transition { state } => {
                ensure!(
                    matches!(
                        state.as_str(),
                        "working" | "waiting" | "reviewing" | "blocked"
                    ),
                    "unknown advisory state"
                );
                tx.execute(
                    "UPDATE agents SET state=? WHERE id=?",
                    params![state, self.id],
                )?;
                json!(state)
            }
            Op::Write {
                key: k,
                expected,
                value,
                fence,
            } => {
                key(&k)?;
                body(&value)?;
                tx.execute("INSERT OR IGNORE INTO cells(key) VALUES(?)", [&k])?;
                let n=tx.execute("UPDATE cells SET value=?,rev=rev+1 WHERE key=? AND rev=? AND ((? IS NULL AND (owner IS NULL OR expiry<=unixepoch())) OR (owner=? AND epoch=? AND expiry>unixepoch()))",params![value,k,expected,fence,owner,fence])?;
                ensure!(n == 1, "stale revision or lock");
                tx.execute("INSERT OR IGNORE INTO edges SELECT action,?,'supersedes' FROM cell_actions WHERE key=?",params![action,k])?;
                tx.execute(
                    "INSERT OR REPLACE INTO cell_actions VALUES(?,?)",
                    params![k, action],
                )?;
                json!({"revision":expected+1})
            }
            Op::Lock {
                key: k,
                ttl_seconds,
            } => {
                key(&k)?;
                ensure!(
                    (1..=300).contains(&ttl_seconds),
                    "lock lasts 1..300 seconds"
                );
                tx.execute("INSERT OR IGNORE INTO cells(key) VALUES(?)", [&k])?;
                let epoch:Option<i64>=tx.query_row("UPDATE cells SET owner=?,epoch=epoch+1,expiry=unixepoch()+? WHERE key=? AND (owner IS NULL OR expiry<=unixepoch() OR owner=?) RETURNING epoch",params![owner,ttl_seconds,k,owner],|r|r.get(0)).optional()?;
                json!({"fence":epoch.context("resource is held")?})
            }
            Op::Release { key: k, fence } => {
                key(&k)?;
                ensure!(tx.execute("UPDATE cells SET owner=NULL,expiry=NULL WHERE key=? AND owner=? AND epoch=?",params![k,owner,fence])?==1,"stale lock");
                json!("released")
            }
        };
        if let Some(seq) = result.get("seq").and_then(Value::as_i64) {
            tx.execute("INSERT INTO deliveries VALUES(?,?)", params![seq, action])?;
        }
        if let Some(events) = result.get("events").and_then(Value::as_array) {
            for event in events {
                tx.execute("INSERT OR IGNORE INTO edges SELECT action,?,'received' FROM deliveries WHERE seq=?",params![action,event["seq"].as_i64()])?;
            }
        }
        if !result.is_object() {
            result = json!({"value":result});
        }
        result["action"] = json!(action);
        if write {
            tx.execute(
                "INSERT INTO requests VALUES(?,?,?,?,?)",
                params![
                    self.id,
                    self.generation,
                    nonce,
                    encoded,
                    serde_json::to_string(&result)?
                ],
            )?;
        }
        tx.commit()?;
        Ok(result)
    }
    fn emit(&self, tx: &Transaction<'_>, channel: String, msg: &str) -> Result<Value> {
        body(msg)?;
        tx.execute(
            "INSERT INTO events(channel,sender,body) VALUES(?,?,?)",
            params![channel, self.id, msg],
        )?;
        Ok(json!({"seq":tx.last_insert_rowid()}))
    }
    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub fn has_peers(&self) -> bool {
        self.board.has_peers
    }

    // A note can arrive and be read during one turn. Both inbox and observe
    // record received edges, so neither path needs a second read cursor.
    // Advance past every arrival, but count only unread notes from peers.
    pub(crate) fn arrivals(&self, offset: i64) -> Result<(i64, i64)> {
        Ok(self.board.connection()?.query_row(
            "WITH incoming AS (
               SELECT seq, sender FROM events WHERE channel=?1 ORDER BY seq LIMIT -1 OFFSET ?2
             )
             SELECT count(*), count(*) FILTER (WHERE sender <> ?3 AND NOT EXISTS (
               SELECT 1 FROM deliveries d
               JOIN edges e ON e.parent=d.action AND e.relation='received'
               JOIN actions a ON a.id=e.child
               WHERE d.seq=incoming.seq AND a.actor=?3 AND a.generation=?4
             )) FROM incoming",
            params![
                format!("agent/{}", self.id),
                offset,
                self.id,
                self.generation
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    pub(crate) fn send(&self, to: &str, body: &str) -> Result<()> {
        // The legacy API has no idempotency key. Each successful call counts as one send.
        use std::sync::atomic::{AtomicU64, Ordering};
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let nonce = format!("legacy.{}", SERIAL.fetch_add(1, Ordering::Relaxed));
        self.apply(
            Op::Send {
                to: to.into(),
                body: body.into(),
            },
            Some(&nonce),
            &[],
        )?;
        Ok(())
    }

    pub(crate) fn peers(&self, after: Option<&str>, active_only: bool) -> Result<Value> {
        let mut page = self.apply(
            Op::Peers {
                after: after.map(str::to_owned),
                active_only,
            },
            None,
            &[],
        )?;
        Ok(page["value"].take())
    }

    pub(crate) fn inbox(&self, offset: i64) -> Result<String> {
        let page = self.apply(Op::Inbox { offset }, None, &[])?;
        let records = page["events"]
            .as_array()
            .context("invalid inbox")?
            .iter()
            .map(|e| json!({"from":e["from"],"body":e["body"]}))
            .collect::<Vec<_>>();
        Ok(json!({"messages":records,"next_offset":page["next_offset"]}).to_string())
    }

    pub fn tool(&self) -> Arc<dyn Tool> {
        Arc::new(self.clone())
    }
}
impl Tool for Agent {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "coordinate".into(),
            description: concat!(
                "Optional, unverified peer notes. Send a concrete observation when it helps a task. ",
                r#"Example {"request_id":"tip-1","operation":{"op":"send","to":"lemma","body":"Try sum_comm"}}. "#,
                "Operations are send(to,body), broadcast(body), publish(topic,body), subscribe(topic), ",
                "observe(after? event number), discover(capability?,query? text,after? task ID), ",
                "read(key), write(key,expected revision,value,fence?), lock(key,ttl_seconds), ",
                "release(key,fence), transition(state working/waiting/reviewing/blocked), ",
                "note(kind,artifact) for critique, vote, bid, plan, reason, act, reflect, remember, ",
                "recall, evaluate, learn, escalate or delegate. Text is limited to 2048 bytes."
            ).into(),
            input_schema: json!({
                "type":"object",
                "properties":{
                    "operation":{"type":"object","properties":{"op":{"type":"string"}},"required":["op"]},
                    "request_id":{
                        "type":"string",
                        "pattern":"^[A-Za-z0-9_.-]{1,128}$",
                        "description":"Required except for observe, discover and read. Reuse only for an identical retry."
                    },
                    "after":{
                        "type":"array","items":{"type":"integer"},"maxItems":32,
                        "description":"Action IDs this request depends on. Event cursors belong inside operation."
                    }
                },
                "required":["operation"],
                "additionalProperties":false
            }),
            read_only: false,
        }
    }
    fn call<'a>(&'a self, args: Value, ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            if ctx.stop.is_cancelled() {
                bail!("task cancelled")
            }
            let request = Request::parse(args)?;
            let agent = self.clone();
            let result = tokio::task::spawn_blocking(move || {
                agent.apply(
                    request.operation,
                    request.request_id.as_deref(),
                    &request.after,
                )
            })
            .await??;
            Ok(serde_json::to_string(&result)?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn direct_notices_preserve_privacy_offsets_and_exact_retries() -> Result<()> {
        let root = tempfile::tempdir()?;
        let board = Board::open(
            root.path(),
            "plan",
            ["a", "b", "c"].into_iter().map(|id| Peer {
                id: id.into(),
                capability: "prove",
                assignment: String::new(),
                targets: vec![],
            }),
        )?;
        let a = board.activate("a", "first", &[])?;
        let b = board.activate("b", "second", &[])?;
        let mut inbox = crate::mail::Inbox::new(&b);
        let ctx = crate::tool_fixture::context(root.path()).await;
        let tools = crate::mail::tools(&a);
        let mail = |name: &str| tools.iter().find(|tool| tool.spec().name == name).unwrap();
        let list = mail("list_peers").call(json!({"after":"a"}), &ctx).await?;
        assert_eq!(list, r#"["b","c"]"#);
        let active = mail("list_peers")
            .call(json!({"active_only":true}), &ctx)
            .await?;
        assert_eq!(active, r#"["b"]"#);
        let send = mail("send_message");
        let too_long = json!({"to":"b","body":"∀".repeat(700)});
        let error = send.call(too_long, &ctx).await.unwrap_err().to_string();
        assert!(error.contains("2048") && error.contains("2100"), "{error}");
        let op = json!({"op":"send", "to":"b", "body":"private observation"});
        let nested = json!({"operation":{"op":"send","to":"b","body":"other","request_id":"one"}});
        for invalid in [nested, json!({"operation":op})] {
            let error = a.call(invalid, &ctx).await.unwrap_err().to_string();
            assert!(error.contains("alongside operation"), "{error}");
        }
        a.send("c", "elsewhere")?;
        a.apply(
            Op::Broadcast {
                body: "for everyone".into(),
            },
            Some("all"),
            &[],
        )?;
        b.send("b", "my own note")?;
        assert!(inbox.notice().await?.is_none());
        let request = json!({"operation":op, "request_id":"one"});
        let first = a.call(request.clone(), &ctx).await?;
        assert_eq!(a.call(request, &ctx).await?, first);
        send.call(json!({"to":"b","body":"another note"}), &ctx)
            .await?;
        let before = Board::graph(root.path())?;
        let notice = inbox.notice().await?.unwrap();
        assert!(notice.contains("(2)") && notice.contains("offset 1"));
        assert!(!notice.contains("private observation"));
        assert!(inbox.notice().await?.is_none());
        assert_eq!(Board::graph(root.path())?, before);
        let page: Value = serde_json::from_str(&b.inbox(1)?)?;
        assert_eq!(page["messages"][0]["body"], "private observation");
        assert_eq!(page["next_offset"], 3);
        a.send("b", "after the read")?;
        assert!(inbox.notice().await?.unwrap().contains("offset 3"));
        a.send("b", "read during a turn")?;
        b.inbox(4)?;
        assert!(inbox.notice().await?.is_none());
        a.send("b", "also visible through observe")?;
        b.apply(Op::Observe { after: 0 }, None, &[])?;
        assert!(inbox.notice().await?.is_none());
        a.send("b", "unread")?;
        assert!(inbox.notice().await?.unwrap().contains("offset 6"));
        let retry = board.activate("b", "retry", &[])?;
        assert!(
            crate::mail::Inbox::new(&retry)
                .notice()
                .await?
                .unwrap()
                .contains("offset 0")
        );
        assert!(b.inbox(0).is_err());
        ctx.stop.cancel();
        assert!(
            send.call(json!({"to":"b","body":"late"}), &ctx)
                .await
                .is_err()
        );
        assert!(
            a.call(json!({"operation":{"op":"observe"}}), &ctx)
                .await
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn mail_follows_open_work_while_discovery_keeps_completed_tasks() -> Result<()> {
        let root = tempfile::tempdir()?;
        let board = Board::open(
            root.path(),
            "plan",
            (0..38).map(|i| Peer {
                id: format!("t{i:02}"),
                capability: "prove",
                assignment: String::new(),
                targets: vec![],
            }),
        )?;
        let sender = board.activate("t00", "sender", &[])?;
        let lead = board.activate("t01", "lead", &[])?;
        board.reconcile("t02", "carried", "verified", Some("proof"))?;
        board
            .activate("t03", "draft", &[])?
            .finish("reported", true, Some("draft"))?;
        board
            .activate("t04", "negative", &[])?
            .finish("refuted", false, None)?;
        board
            .activate("t05", "failed", &[])?
            .finish("failed", false, None)?;
        let page = sender.peers(None, false)?;
        assert_eq!(page.as_array().unwrap().len(), 32);
        assert_eq!(page[0], "t01");
        assert_eq!(page[1], "t05");
        assert_eq!(
            sender.peers(page[31].as_str(), false)?,
            json!(["t36", "t37"])
        );
        let late = board.activate("t37", "last", &[])?;
        assert_eq!(sender.peers(None, true)?, json!(["t01", "t37"]));

        let note = || Op::Send {
            to: "t01".into(),
            body: "one tip".into(),
        };
        let receipt = sender.apply(note(), Some("tip"), &[])?;
        lead.finish("verified", true, Some("proof"))?;
        assert_eq!(sender.apply(note(), Some("tip"), &[])?, receipt);
        assert!(sender.send("t01", "too late").is_err());
        assert_eq!(sender.peers(None, false)?[0], "t05");
        assert_eq!(sender.peers(None, true)?, json!(["t37"]));
        let catalog = sender.apply(
            Op::Discover {
                capability: None,
                query: Some("t01".into()),
                after: None,
            },
            None,
            &[],
        )?;
        assert_eq!(catalog["value"][0]["state"], "verified");
        assert_eq!(catalog["value"][0]["active"], false);
        board.retire_interrupted()?;
        assert!(late.send("t05", "stale owner").is_err());
        let resumed = board.activate("t00", "retry", &[])?;
        assert_eq!(resumed.peers(None, true)?, json!([]));
        assert_eq!(resumed.peers(None, false)?[0], "t05");
        let graph = Board::graph(root.path())?;
        assert_eq!(
            graph["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|n| n["kind"] == "send")
                .count(),
            1
        );
        Ok(())
    }

    #[test]
    fn completion_retries_and_recovery_preserve_the_current_result() -> Result<()> {
        let root = tempfile::tempdir()?;
        let board = Board::open(
            root.path(),
            "plan",
            ["task", "legacy"]
                .map(|id| Peer {
                    id: id.into(),
                    capability: "prove",
                    assignment: String::new(),
                    targets: vec![],
                })
                .into_iter(),
        )?;
        let lost = board.activate("task", "old", &[])?;
        let owner = board.activate("task", "current", &[])?;
        owner.finish("verified", true, Some("proof"))?;
        // The response to the first completion was lost.
        owner.finish("verified", true, Some("proof"))?;
        assert!(owner.finish("verified", true, Some("other")).is_err());
        assert!(owner.finish("reported", true, Some("proof")).is_err());
        assert!(owner.finish("failed", false, None).is_err());
        assert!(lost.finish("reported", true, Some("late")).is_err());
        board.reconcile("task", "old", "reported", Some("late"))?;
        board.reconcile("legacy", "carried", "verified", Some("prior"))?;
        board.reconcile("legacy", "carried", "verified", Some("prior"))?;
        let graph = Board::graph(root.path())?;
        let receipts: Vec<_> = graph["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| matches!(n["kind"].as_str(), Some("commit" | "restore")))
            .map(|n| {
                (
                    n["actor"].as_str().unwrap(),
                    n["detail"]["artifact_sha256"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(receipts, [("task", "proof"), ("legacy", "prior")]);
        let retry = board.activate("task", "retry", &[])?;
        assert!(owner.finish("verified", true, Some("proof")).is_err());
        retry.finish("failed", false, None)?;
        retry.finish("failed", false, None)?;
        assert!(owner.finish("verified", true, Some("proof")).is_err());
        Ok(())
    }

    #[test]
    fn delivery_retries_and_fences_survive_restart() -> Result<()> {
        let root = tempfile::tempdir()?;
        let open = || {
            Board::open(
                root.path(),
                "p",
                ["a", "b"]
                    .map(|id| Peer {
                        id: id.into(),
                        capability: "prove",
                        assignment: "fixed point".into(),
                        targets: vec!["Math.fixed".into()],
                    })
                    .into_iter(),
            )
        };
        let a = open()?.activate("a", "attempt-a", &[])?;
        let b = open()?.activate("b", "attempt-b", &[])?;
        let send = || Op::Send {
            to: "b".into(),
            body: "lemma".into(),
        };
        assert_eq!(
            a.apply(send(), Some("one"), &[])?,
            a.apply(send(), Some("one"), &[])?
        );
        b.apply(
            Op::Subscribe {
                topic: "review".into(),
            },
            Some("sub"),
            &[],
        )?;
        a.apply(
            Op::Publish {
                topic: "review".into(),
                body: "please inspect".into(),
            },
            Some("two"),
            &[],
        )?;
        let events = b.apply(Op::Observe { after: 0 }, None, &[])?;
        assert_eq!(events["events"].as_array().unwrap().len(), 2);
        let lease = a.apply(
            Op::Lock {
                key: "lemma".into(),
                ttl_seconds: 60,
            },
            Some("l"),
            &[],
        )?;
        let write = || Op::Write {
            key: "lemma".into(),
            expected: 0,
            value: "advisory".into(),
            fence: lease["fence"].as_i64(),
        };
        assert!(b.apply(write(), Some("bad"), &[]).is_err());
        let put = a.apply(write(), Some("put"), &[])?;
        assert!(a.apply(write(), Some("stale"), &[]).is_err());
        let read = b.apply(
            Op::Read {
                key: "lemma".into(),
            },
            None,
            &[],
        )?;
        assert_eq!(read["value"], "advisory");
        assert_eq!(read["revision"], 1);
        let release = || Op::Release {
            key: "lemma".into(),
            fence: lease["fence"].as_i64().unwrap(),
        };
        assert!(b.apply(release(), Some("wrong-owner"), &[]).is_err());
        a.apply(release(), Some("done"), &[])?;
        let transition = |state: &str| Op::Transition {
            state: state.into(),
        };
        assert!(b.apply(transition("verified"), Some("forge"), &[]).is_err());
        b.apply(transition("reviewing"), Some("review"), &[])?;
        let readback: Value = serde_json::from_str(&b.inbox(0)?)?;
        assert_eq!(readback["messages"][0], json!({"from":"a","body":"lemma"}));
        assert!(b.inbox(2).is_err());
        assert_eq!(b.peers(None, false)?, json!(["a"]));
        assert_eq!(b.peers(Some("a"), false)?, json!([]));
        let catalog = b.apply(
            Op::Discover {
                capability: Some("prove".into()),
                query: Some("math.fixed".into()),
                after: Some("a".into()),
            },
            None,
            &[],
        )?;
        assert_eq!(catalog["value"][0]["targets"], json!(["Math.fixed"]));
        let obs = events["action"].as_i64().unwrap();
        let cause = b.apply(
            Op::Note {
                kind: Note::Critique,
                artifact: "needs a hypothesis".into(),
            },
            Some("critique"),
            &[obs],
        )?;
        assert!(
            b.apply(
                Op::Broadcast {
                    body: "other".into()
                },
                Some("critique"),
                &[obs]
            )
            .is_err()
        );
        assert!(b.apply(Op::Observe { after: 0 }, None, &[999999]).is_err());
        for _ in 1..32 {
            a.send("b", "followup")?;
        }
        assert!(a.send("b", "over limit").is_err());
        a.finish("verified", true, Some("evidence"))?;
        open()?.reconcile("a", "attempt-a", "verified", Some("evidence"))?;
        // A restart replaces the unfinished generation. Only its successor can act.
        let successor = open()?.activate("b", "attempt-b-next", &["a".into()])?;
        assert!(b.send("a", "late update").is_err());
        assert_eq!(
            serde_json::from_str::<Value>(&successor.inbox(31)?)?["next_offset"],
            32
        );
        open()?.reconcile("b", "attempt-b-next", "verified", Some("restored"))?;
        let graph = Board::graph(root.path())?;
        let edges = graph["edges"].as_array().unwrap();
        assert!(edges.iter().all(|e| e["from"].as_i64() < e["to"].as_i64()));
        assert_eq!(
            edges
                .iter()
                .filter(|e| e["kind"] == "received" && e["to"] == obs)
                .count(),
            2
        );
        assert!(edges.contains(&json!({"kind":"after","from":obs,"to":cause["action"]})));
        assert!(
            edges.contains(&json!({"kind":"read_from","from":put["action"],"to":read["action"]}))
        );
        assert!(a.apply(send(), Some("after"), &[]).is_err());
        Ok(())
    }
}
