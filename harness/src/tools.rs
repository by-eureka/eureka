//! Tools the model can call inside one attempt. Beam tools come from the MCP
//! server; the rest are the minimum needed to edit the target, look around, run
//! commands in a sandbox, and declare completion.
//!
//! To add a tool, implement Tool and register it in `Harness::tools`.

use crate::beam::{Beam, Probe, ToolSpec};
use crate::lean_text::{command_line, tactic_block};
use crate::sandbox::Sandbox;
use crate::trace::Trace;
use anyhow::{Context, Result, anyhow, bail};
use futures::future::BoxFuture;
use serde_json::{Value, json};
use std::fmt::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use worktrees::RelPath;

// Replies to the model are cut to MAX_OUTPUT. Files up to MAX_READ can still be
// read and written.
const MAX_OUTPUT: usize = 64 * 1024;
use crate::proof_files::MAX_FILE as MAX_READ;

/// Who runs an attempt: the lead verifies and publishes; a subagent only
/// returns its text to the lead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Lead,
    Subagent,
}

/// Terminal actions carry the note and outcome together so a report can
/// never be mistaken for a verification request.
pub enum Ending {
    Submit(Option<String>),
    Handoff(String),
    Report(String),
    /// The lead saved an objection and has no proof to submit.
    Abstain,
}

impl Ending {
    pub fn note(self) -> Option<String> {
        match self {
            Self::Submit(note) => note,
            Self::Handoff(note) | Self::Report(note) => Some(note),
            Self::Abstain => None,
        }
    }
}

/// Per-attempt context shared by all tools.
/// `root` is the controller-side attempt. File tools use the active sandbox workspace.
pub struct Ctx {
    pub id: String,
    pub role: Role,
    /// Only a lead with peers can send or receive board messages.
    pub peer: Option<crate::coordination::Agent>,
    pub root: PathBuf,
    pub target: RelPath,
    pub proof_files: Vec<RelPath>,
    pub beam: Arc<Beam>,
    pub sandbox: Arc<Sandbox>,
    pub trace: Arc<Trace>,
    pub ending: Mutex<Option<Ending>>,
    pub artifacts: PathBuf,
    pub stop: tokio_util::sync::CancellationToken,
}

impl Ctx {
    fn remember_edit(&self, text: &str) {
        // A single file is a complete retry seed only for a single-file lead.
        if self.role == Role::Lead
            && self.proof_files.len() == 1
            && let Err(err) =
                crate::campaign::attempts::save_progress(&self.artifacts, text.as_bytes())
        {
            // The workspace edit already succeeded. Retrying it could apply
            // the patch twice, so report the checkpoint error separately.
            self.trace.event(
                &self.id,
                "checkpoint_error",
                json!({"error":err.to_string()}),
            );
        }
    }
}

pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;
    fn call<'a>(&'a self, args: Value, ctx: &'a Ctx) -> BoxFuture<'a, Result<String>>;
}

/// Function-tool definition in the Responses API shape.
pub fn definition(spec: &ToolSpec) -> Value {
    // Not strict: MCP schemas often use features strict mode rejects.
    json!({
        "type": "function",
        "name": spec.name,
        "description": spec.description,
        "parameters": spec.input_schema,
        "strict": false,
    })
}

pub(crate) fn spec(name: &str, description: &str, params: Value, read_only: bool) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: description.into(),
        input_schema: params,
        read_only,
    }
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("missing string argument `{key}`"))
}

fn timeout_arg(args: &Value, default: Duration) -> Result<Duration> {
    let seconds = match args.get("timeout_seconds") {
        Some(value) => value
            .as_u64()
            .context("timeout_seconds must be an integer in 1..1800")?,
        None => default.as_secs(),
    };
    if !(1..=1800).contains(&seconds) {
        bail!("timeout_seconds must be 1..1800");
    }
    Ok(Duration::from_secs(seconds))
}

pub(crate) fn truncate(mut text: String) -> String {
    // Keep the head and tail, cut on char boundaries (Lean output is full of Unicode).
    if text.len() > MAX_OUTPUT {
        // Reserve room for the omission marker, including the byte count.
        let keep = (MAX_OUTPUT - 48) / 2;
        let head = text.floor_char_boundary(keep);
        let tail = text.ceil_char_boundary(text.len() - keep);
        text = format!(
            "{}\n...[{} bytes omitted]...\n{}",
            &text[..head],
            tail - head,
            &text[tail..]
        );
    }
    text
}

// --- Beam -------------------------------------------------------------------

pub struct BeamTool(pub ToolSpec);

const SYMBOLS: &str = "lean_workspace_symbols";
const PROBES: &[&str] = &[
    "lean_run_at",
    "lean_run_at_handle",
    "lean_run_with",
    "lean_run_with_linear",
];
const PROBE_TIMEOUT: Duration = Duration::from_secs(180);
/// These wait for Lean to check a whole file.
const SYNCS: &[&str] = &["lean_sync", "lean_save", "lean_refresh"];
const SYNC_TIMEOUT: Duration = Duration::from_secs(600);

fn default_timeout(name: &str) -> Option<Duration> {
    if PROBES.contains(&name) {
        Some(PROBE_TIMEOUT)
    } else {
        SYNCS.contains(&name).then_some(SYNC_TIMEOUT)
    }
}

fn timeout_schema(default: Duration) -> Value {
    json!({"type":"integer","minimum":1,"maximum":1800,
        "description":format!("Per call or command. Defaults to {}. A timeout invalidates Lean handles.", default.as_secs())})
}

impl Tool for BeamTool {
    fn spec(&self) -> ToolSpec {
        let mut tool = self.0.clone();
        if tool.name == SYMBOLS {
            let props = &mut tool.input_schema["properties"];
            props["offset"] = json!({"type":"integer","minimum":0,
                "description":"Continue the same query at next_offset. Defaults to 0."});
            props["locations"] = json!({"type":"boolean",
                "description":"Include the full source locations. By default only names are returned."});
        } else if let Some(default) = default_timeout(&tool.name) {
            tool.input_schema["properties"]["timeout_seconds"] = timeout_schema(default);
        }
        tool
    }
    fn call<'a>(&'a self, args: Value, ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            if self.0.name == SYMBOLS {
                let search: SymbolSearch = serde_json::from_value(args)?;
                let result = ctx
                    .beam
                    .call(SYMBOLS, &json!({"query": search.query}))
                    .await?;
                return search.page(&result);
            }
            let name = self.0.name.as_str();
            let Some(default) = default_timeout(name) else {
                return ctx.beam.call(name, &args).await.map(truncate);
            };
            let timeout = timeout_arg(&args, default)?;
            let mut args = normalize_probe(name, args, ctx);
            args.as_object_mut()
                .context("Lean arguments must be an object")?
                .remove("timeout_seconds");
            let reply = ctx.beam.probe(name, &args, timeout).await?;
            finish_probe(ctx, reply).await
        })
    }
}

/// Beam returns all matches, including a URI and range per name. Page whole
/// matches in Beam order so a broad Mathlib search never cuts a name in half.
#[derive(serde::Deserialize)]
struct SymbolSearch {
    query: String,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    locations: bool,
}

impl SymbolSearch {
    fn page(&self, result: &str) -> Result<String> {
        let reply: Value = serde_json::from_str(result)?;
        let symbols = reply["value"]
            .as_array()
            .context("expected workspace symbols")?;
        let remaining = symbols
            .get(self.offset..)
            .context("offset exceeds symbol count")?;
        let mut matches = Vec::new();
        let mut bytes = 0;
        for symbol in remaining {
            let entry = if self.locations {
                symbol
            } else {
                symbol.get("name").context("missing symbol name")?
            };
            bytes += entry.to_string().len() + 1;
            // Aim for 8 KiB but allow a single long match up to the tool limit.
            if bytes > 8192 && !matches.is_empty() {
                break;
            }
            anyhow::ensure!(
                bytes <= MAX_OUTPUT - 128,
                "symbol too large at offset {}",
                self.offset
            );
            matches.push(entry);
        }
        let next = self.offset + matches.len();
        let mut page = json!({"matches":matches, "total":symbols.len(), "offset":self.offset});
        if next < symbols.len() {
            page["next_offset"] = json!(next);
        }
        Ok(page.to_string())
    }
}

/// Speculative-execution tools take one tactic node; group sequences so a
/// model's natural multi-line text runs instead of failing to parse.
fn normalize_probe(name: &str, mut args: Value, ctx: &Ctx) -> Value {
    if let Some(text) = args.get("text").and_then(Value::as_str) {
        let grouped = tactic_block(text);
        if grouped != text {
            ctx.trace.event(
                &ctx.id,
                "normalized",
                json!({"tool": name, "from": text, "to": grouped}),
            );
            args["text"] = Value::String(grouped.into_owned());
        }
    }
    args
}

// --- Files ------------------------------------------------------------------

pub struct ReadGuide(pub Arc<crate::workflow::Guides>);

impl Tool for ReadGuide {
    fn spec(&self) -> ToolSpec {
        spec(
            "read_guide",
            "Read a Lean workflow or a reference from this run's Beam skill.",
            json!({"type":"object","properties":{"name":{"type":"string","enum":self.0.names().collect::<Vec<_>>()}},"required":["name"],"additionalProperties":false}),
            true,
        )
    }
    fn call<'a>(&'a self, args: Value, _ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move { Ok(self.0.read(str_arg(&args, "name")?)?.to_owned()) })
    }
}

pub struct ReadFile;

fn file_page(text: &str, offset: &Value) -> Result<String> {
    let start = offset
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .context("start_byte must be a nonnegative integer")?;
    anyhow::ensure!(
        text.is_char_boundary(start),
        "start_byte must be a UTF-8 boundary within the file"
    );
    // Leave room for the continuation marker, including when a line spans multiple pages.
    let end = text.floor_char_boundary(start.saturating_add(MAX_OUTPUT - 128).min(text.len()));
    let page = &text[start..end];
    if end == text.len() {
        Ok(format!("[end of file]\n{page}"))
    } else {
        Ok(format!("[next start_byte={end}]\n{page}"))
    }
}

impl Tool for ReadFile {
    fn spec(&self) -> ToolSpec {
        spec(
            "read_file",
            "Read a project file with 0-based line numbers. Use line to inspect a symbol. For a long source, set start_byte to 0, then follow each next start_byte to read consecutive pages of raw text.",
            json!({"type": "object", "properties": {
                "path": {"type": "string", "description": "Relative to the project root, including .lake/packages for mounted sources."},
                "line": {"type": "integer", "minimum": 0, "description": "Show this 0-based line with 15 lines of context on each side. Omit start_byte."},
                "start_byte": {"type": "integer", "minimum": 0, "description": "Byte offset for a plain-text page, starting at 0."}
            }, "required": ["path"], "additionalProperties": false}),
            true,
        )
    }
    fn call<'a>(&'a self, args: Value, ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let rel = RelPath::new(str_arg(&args, "path")?)?;
            // read_beneath won't follow symlinks out of the root.
            let text = String::from_utf8(ctx.sandbox.read_file(&ctx.root, &rel, MAX_READ).await?)?;
            if let Some(offset) = args.get("start_byte") {
                anyhow::ensure!(args.get("line").is_none(), "use line or start_byte");
                return file_page(&text, offset);
            }
            let (start, count) = if let Some(line) = args.get("line") {
                let n = line
                    .as_u64()
                    .and_then(|v| usize::try_from(v).ok())
                    .context("line must be a nonnegative integer")?;
                anyhow::ensure!(n < text.lines().count(), "line outside file");
                let start = n.saturating_sub(15);
                (start, n - start + 16)
            } else {
                (0, usize::MAX)
            };
            // A worker can request a draft and several imports in one turn.
            // Identify each numbered view without changing raw page offsets.
            let mut view = format!("File {:?}", rel.as_str());
            for (i, line) in text.lines().enumerate().skip(start).take(count) {
                write!(view, "\n{i:4}| {line}")?;
            }
            Ok(truncate(view))
        })
    }
}

fn editable<'a>(ctx: &'a Ctx, name: &str) -> Result<&'a RelPath> {
    ctx.proof_files
        .iter()
        .find(|p| p.as_str() == name)
        .ok_or_else(|| anyhow!("path is outside the declared proof files: {name}"))
}

pub struct ApplyPatch;
impl ApplyPatch {
    /// Apply one update to a document in memory. The name is a label and
    /// never resolves to a path on the host or in a worker.
    pub fn document(name: &str, original: &str, patch: &str) -> Result<String> {
        anyhow::ensure!(patch.len() <= MAX_READ as usize, "patch exceeds size limit");
        let updates = crate::codex_patch::parse(patch)?;
        let [update] = updates.as_slice() else {
            bail!("use one Update File section for {name}");
        };
        anyhow::ensure!(update.path == name, "edit only {name}");
        let changed = update.apply(original)?;
        anyhow::ensure!(
            changed.len() <= MAX_READ as usize,
            "{name} exceeds size limit"
        );
        Ok(changed)
    }
}

impl Tool for ApplyPatch {
    fn spec(&self) -> ToolSpec {
        spec(
            "apply_patch",
            "Edit one or several declared proof files using Codex patch syntax. Use *** Begin Patch, one or more *** Update File: relative/path.lean sections, @@ then lines prefixed by space (context), - (remove), + (add), and *** End Patch. Call lean_update on changed paths.",
            json!({"type":"object","properties":{"patch":{"type":"string"}},"required":["patch"],"additionalProperties":false}),
            false,
        )
    }
    fn call<'a>(&'a self, args: Value, ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            // Some models send Codex patches as "input". Others leave that
            // field empty beside "patch". Never choose between two edits.
            let patch = match args.get("input") {
                Some(input) if input != "" => {
                    anyhow::ensure!(args.get("patch").is_none(), "use only the patch field");
                    str_arg(&args, "input")?
                }
                _ => str_arg(&args, "patch")?,
            };
            anyhow::ensure!(patch.len() <= MAX_READ as usize, "patch exceeds size limit");
            let mut edits = std::collections::BTreeMap::new();
            // Resolve and match every hunk before the first write; repeated sections
            // for one file see the result of the preceding section.
            for update in crate::codex_patch::parse(patch)? {
                let path = editable(ctx, &update.path)?;
                let (original, current) = match edits.remove(path) {
                    Some(pair) => pair,
                    None => {
                        let text = String::from_utf8(
                            ctx.sandbox.read_file(&ctx.root, path, MAX_READ).await?,
                        )?;
                        (text.clone(), text)
                    }
                };
                let changed = update.apply(&current)?;
                anyhow::ensure!(
                    changed.len() <= MAX_READ as usize,
                    "{path} exceeds size limit"
                );
                edits.insert(path, (original, changed));
            }
            for (path, (_, content)) in &edits {
                if let Err(error) = ctx
                    .sandbox
                    .write_file(&ctx.root, path, content.as_bytes())
                    .await
                {
                    // A remote write may succeed before its acknowledgement is lost.
                    // Include the failing path when restoring the pre-patch contents.
                    let mut failures = Vec::new();
                    for (written, (original, _)) in edits.range::<&RelPath, _>(..=*path).rev() {
                        if let Err(rollback) = ctx
                            .sandbox
                            .write_file(&ctx.root, written, original.as_bytes())
                            .await
                        {
                            failures.push(format!("cannot restore {written}: {rollback}"));
                        }
                    }
                    if !failures.is_empty() {
                        ctx.stop.cancel();
                        bail!(
                            "write failed at {path}: {error}; {}; attempt stopped",
                            failures.join("; ")
                        );
                    }
                    return Err(
                        error.context(format!("patch reverted after write failed at {path}"))
                    );
                }
            }
            if let Some((_, text)) = edits.get(&ctx.target) {
                ctx.remember_edit(text);
            }
            Ok(format!(
                "Updated {}",
                edits
                    .keys()
                    .map(|p| p.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })
    }
}

pub struct WriteFile;

impl Tool for WriteFile {
    fn spec(&self) -> ToolSpec {
        spec(
            "write_file",
            "Replace the full contents of a declared proof file. After writing, call lean_update before probing it again; use lean_check for experiments.",
            json!({"type": "object", "properties": {"path": {"type": "string"}, "content": {"type": "string"}}, "required": ["path", "content"], "additionalProperties": false}),
            false,
        )
    }
    fn call<'a>(&'a self, args: Value, ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let rel = str_arg(&args, "path")?;
            let content = str_arg(&args, "content")?;
            let path = editable(ctx, rel)?;
            if content.len() > MAX_READ as usize {
                bail!("target exceeds {MAX_READ} bytes");
            }
            ctx.sandbox
                .write_file(&ctx.root, path, content.as_bytes())
                .await?;
            ctx.remember_edit(content);
            Ok(format!("wrote {} bytes to {rel}", content.len()))
        })
    }
}

// --- Shell (inside the attempt's sandbox) ----------------------------------

pub struct Shell {
    pub timeout: Duration,
}

impl Tool for Shell {
    fn spec(&self) -> ToolSpec {
        spec(
            "shell",
            "Run a bash command in the project root inside the attempt's sandbox: only the project is writable, there is no network, and output is truncated. Useful for `lake build`, grep over dependency sources, or small scripts.",
            json!({"type": "object", "properties": {"command": {"type": "string"}, "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 1800}}, "required": ["command"], "additionalProperties": false}),
            false,
        )
    }
    fn call<'a>(&'a self, args: Value, ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let command = str_arg(&args, "command")?;
            let timeout = timeout_arg(&args, self.timeout)?;
            match ctx.sandbox.shell(command, timeout).await {
                // A failing command is Ok, with the exit code in the text. Err
                // means the sandbox itself broke, so the attempt is over.
                Ok(output) => Ok(output),
                Err(error) => {
                    ctx.stop.cancel();
                    Err(error)
                }
            }
        })
    }
}

// --- lean_check: a command probe without a scratch file ---------------------

pub struct LeanCheck;

impl Tool for LeanCheck {
    fn spec(&self) -> ToolSpec {
        spec(
            "lean_check",
            "Try a Lean command just before the last declaration in the target file. \
             Use `#check @Nat.gcd_comm`, `#eval` on small inputs, or an `example` with tactics. \
             Each entry in `commands` is one top-level command. They run independently, \
             so definitions in one are unavailable to the others. Results are in order. \
             Long diagnostics may be truncated. A timeout resets the Lean \
             session and invalidates handles. Your source files stay in place. \
             Use this tool instead of a scratch file or `lake env lean`.",
            json!({"type": "object", "properties": {
                "text": {"type": "string", "description": "One top-level Lean command."},
                "timeout_seconds": timeout_schema(PROBE_TIMEOUT),
                "path": {"type": "string", "description": "Declared proof file; defaults to the primary target."},
                "commands": {"type": "array", "items": {"type": "string"}, "maxItems": 32, "description": "Several independent top-level commands, run concurrently."}
            }, "additionalProperties": false}),
            true,
        )
    }
    fn call<'a>(&'a self, args: Value, ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let timeout = timeout_arg(&args, PROBE_TIMEOUT)?;
            let mut commands = Vec::new();
            if args.get("text").is_some() {
                commands.push(str_arg(&args, "text")?);
            }
            if let Some(batch) = args.get("commands") {
                let batch = batch
                    .as_array()
                    .context("commands must be an array of strings")?;
                for command in batch {
                    commands.push(command.as_str().context("each command must be a string")?);
                }
            }
            if commands.is_empty() {
                bail!("pass `text` or `commands`");
            }
            if commands.len() > 32 {
                bail!("at most 32 commands per lean_check");
            }
            let file = match args.get("path") {
                Some(_) => editable(ctx, str_arg(&args, "path")?)?,
                None => &ctx.target,
            };
            let path = file.as_str();
            let source =
                String::from_utf8(ctx.sandbox.read_file(&ctx.root, file, MAX_READ).await?)?;
            // Command-mode probes need a command start. The start of the last
            // top-level declaration sees everything declared before it.
            let line = command_line(&source);
            let update = ctx.beam.call("lean_update", &json!({"path": path})).await?;
            let version = serde_json::from_str::<Value>(&update)
                .ok()
                .and_then(|v| v.get("version")?.as_u64())
                .ok_or_else(|| anyhow!("lean_update failed: {update}"))?;
            let probes = commands.into_iter().map(|text| async move {
                let args = json!({
                    "path": path, "version": version, "line": line, "character": 0, "text": text
                });
                (text, ctx.beam.probe("lean_run_at", &args, timeout).await)
            });
            finish_probes(ctx, futures::future::join_all(probes).await).await
        })
    }
}

fn timeout_message() -> Value {
    json!({
        "timed_out":true,
        "raw":"Timed out. Lean session reset. Try a smaller computation or increase timeout_seconds. A slow command in the file itself, such as a large `#eval`, stalls every sync until you remove it."
    })
}

// Beam cancellation is cooperative. Evict this attempt's workspace to
// stop a calculation that ignored it. Never keep a stale handle alive.
async fn reset_after_timeout(ctx: &Ctx) -> Result<()> {
    let args = json!({});
    let reset = ctx.beam.call("lean_drop_workspace", &args);
    if !matches!(
        tokio::time::timeout(Duration::from_secs(20), reset).await,
        Ok(Ok(_))
    ) {
        ctx.stop.cancel();
        bail!("could not reset Lean after probe timeout. Stopping attempt");
    }
    Ok(())
}

async fn finish_probe(ctx: &Ctx, reply: Probe) -> Result<String> {
    match reply {
        Probe::Output(text) => Ok(truncate(text)),
        Probe::TimedOut => {
            reset_after_timeout(ctx).await?;
            Ok(timeout_message().to_string())
        }
    }
}

/// Check a whole file before the model can act on it. `None` means Lean did not
/// finish in time and was reset. A draft can hold a command that never ends.
pub(crate) async fn sync_file(ctx: &Ctx, args: &Value) -> Result<Option<String>> {
    match ctx.beam.probe("lean_sync", args, SYNC_TIMEOUT).await? {
        Probe::Output(text) => Ok(Some(text)),
        Probe::TimedOut => {
            reset_after_timeout(ctx).await?;
            Ok(None)
        }
    }
}

// Reset at most once, after all sibling probes have returned.
async fn finish_probes(ctx: &Ctx, replies: Vec<(&str, Result<Probe>)>) -> Result<String> {
    if replies
        .iter()
        .any(|(_, r)| matches!(r, Ok(Probe::TimedOut)))
    {
        reset_after_timeout(ctx).await?;
    }
    let mut results = Vec::with_capacity(replies.len());
    for (text, reply) in replies {
        let row = match reply.with_context(|| format!("lean_check command {text:?}"))? {
            Probe::TimedOut => {
                let mut row = timeout_message();
                row["command"] = text.into();
                row
            }
            Probe::Output(out) => match serde_json::from_str::<Value>(&out) {
                Ok(v) if v["success"].is_boolean() && v.get("messages").is_some() => {
                    json!({"command": text, "success": v["success"], "messages": v["messages"]})
                }
                _ => json!({"command": text, "raw": out}),
            },
        };
        results.push(row);
    }
    Ok(probe_results(results))
}

// Keep the batch parseable, including a verdict for each probe, when Lean emits
// a very long diagnostic or the echoed command itself exceeds the reply budget.
fn probe_results(mut results: Vec<Value>) -> String {
    let full = serde_json::to_string(&results).expect("serializing probe results");
    if full.len() <= MAX_OUTPUT {
        return full;
    }
    let per_result = (MAX_OUTPUT - 2) / results.len() - 1; // array brackets and separators
    for row in &mut results {
        if row.to_string().len() <= per_result {
            continue;
        }
        let command = json_prefix(row["command"].as_str().unwrap(), per_result / 2);
        row["command"] = json!(command);
        row["truncated"] = json!(true);
        if row.to_string().len() > per_result {
            let detail = row
                .get("raw")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| row["messages"].to_string());
            let mut summary = json!({"command": row["command"], "truncated": true, "preview": ""});
            if let Some(success) = row["success"].as_bool() {
                summary["success"] = json!(success);
            }
            let available = per_result - summary.to_string().len();
            summary["preview"] = json!(json_prefix(&detail, available));
            *row = summary;
        }
    }
    Value::Array(results).to_string()
}

// JSON escaping can expand control characters to six bytes. Measure the encoded
// prefix so the limit also holds for diagnostics containing quotes and newlines.
fn json_prefix(text: &str, budget: usize) -> &str {
    let mut end = text.floor_char_boundary(text.len().min(budget));
    while serde_json::to_string(&text[..end])
        .expect("serializing a string")
        .len()
        - 2
        > budget
    {
        end = text.floor_char_boundary(end / 2);
    }
    &text[..end]
}

// --- Submit -----------------------------------------------------------------

/// Only sets a flag. The check happens in search.rs after the loop ends, and
/// nothing here stops the model from submitting a file that still has sorries.
pub struct Submit;

impl Tool for Submit {
    fn spec(&self) -> ToolSpec {
        spec(
            "submit",
            "Submit all declared proof files for verification and end the session. Call only after lean_sync reports no errors and lean_todo reports no remaining proof obligations.",
            json!({"type": "object", "properties": {"note": {"type": "string", "description": "Short summary of the approach."}}, "additionalProperties": false}),
            false,
        )
    }
    fn call<'a>(&'a self, args: Value, ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            *ctx.ending.lock().unwrap() = Some(Ending::Submit(
                args.get("note").and_then(Value::as_str).map(str::to_owned),
            ));
            ctx.trace
                .event(&ctx.id, "submit", json!({"note": args.get("note")}));
            Ok("submitted".into())
        })
    }
}

// --- Finish (subagents) -----------------------------------------------------

/// The helper's `submit`. A note is required, and the file goes back to the
/// lead without being checked.
pub struct Finish;

impl Tool for Finish {
    fn spec(&self) -> ToolSpec {
        spec(
            "finish",
            "End your session and return the declared proof files to the lead agent. Call when your assigned part is proven (lean_sync shows no errors in it) or when you cannot make further progress; say which in the note. Nothing is verified or published at this level.",
            json!({"type": "object", "properties": {"note": {"type": "string", "description": "What was proven, what remains, and anything the lead should know."}}, "required": ["note"], "additionalProperties": false}),
            false,
        )
    }
    fn call<'a>(&'a self, args: Value, ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            *ctx.ending.lock().unwrap() = Some(Ending::Handoff(str_arg(&args, "note")?.to_owned()));
            ctx.trace
                .event(&ctx.id, "finish", json!({"note": args.get("note")}));
            Ok("finished".into())
        })
    }
}

/// A report ends the lead's workflow without submitting a proof.
pub struct FinishReport(pub crate::workflow::Workflow);

impl FinishReport {
    fn purpose(&self) -> (&'static str, &'static str) {
        match self.0 {
            crate::workflow::Workflow::Autoprove => (
                "request_replan",
                "End this attempt and ask for a new mathematical argument or split. \
                 Explain the obstacle. If you just need more turns, keep editing. \
                 Your last draft is saved automatically.",
            ),
            _ => (
                "finish_report",
                "Return the requested written result. Include only the evidence and \
                 outstanding questions relevant to this assignment.",
            ),
        }
    }
}

impl Tool for FinishReport {
    fn spec(&self) -> ToolSpec {
        let (name, description) = self.purpose();
        spec(
            name,
            description,
            json!({"type":"object","properties":{"note":{"type":"string","minLength":1}},"required":["note"],"additionalProperties":false}),
            false,
        )
    }
    fn call<'a>(&'a self, args: Value, ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let note = str_arg(&args, "note")?;
            anyhow::ensure!(!note.trim().is_empty(), "the report must contain a finding");
            if self.0.drafts_source() {
                for file in &ctx.proof_files {
                    let bytes = ctx.sandbox.read_file(&ctx.root, file, MAX_READ).await?;
                    let text = std::str::from_utf8(&bytes)?;
                    anyhow::ensure!(
                        !imports_challenge(text),
                        "{file} imports Proofs.Challenge, which exists only in this workspace. \
                         Copy the declarations you need into {file} and remove the import."
                    );
                    if let Some((line, name)) = top_smoothness(text) {
                        anyhow::bail!(
                            "{file}:{line} gives {name} the smoothness ⊤, which means analytic in \
                             Mathlib. Add `open scoped ContDiff` and write ∞ for smooth (C^∞) or \
                             ω for analytic, whichever the source says."
                        );
                    }
                    let sync = ctx
                        .beam
                        .call("lean_sync", &json!({"path":file.as_str()}))
                        .await?;
                    let state: Value = serde_json::from_str(&sync)?;
                    anyhow::ensure!(
                        state.pointer("/readiness/save_ready") == Some(&json!(true)),
                        "repair the draft in {file} before reporting: {sync}"
                    );
                }
            }
            *ctx.ending.lock().unwrap() = Some(Ending::Report(note.to_owned()));
            let (name, _) = self.purpose();
            ctx.trace.event(&ctx.id, name, json!({"note":note}));
            Ok("reported".into())
        })
    }
}

/// A draft leaves the workspace on its own, so importing the workspace's
/// challenge would compile here and break every later build.
fn imports_challenge(text: &str) -> bool {
    text.lines().any(|line| {
        let mut words = line
            .split_whitespace()
            .skip_while(|word| matches!(*word, "public" | "meta"));
        words.next() == Some("import")
            && words.find(|word| *word != "all") == Some("Proofs.Challenge")
    })
}

/// Smoothness in Mathlib runs over `WithTop ℕ∞`, whose top is analytic, one step above
/// C^∞. Translators write `⊤` for smooth, and the stronger hypothesis reads as faithful
/// to a reviewer. `(⊤ : ℕ∞)` is C^∞ and passes.
fn top_smoothness(text: &str) -> Option<(usize, &'static str)> {
    // The number of arguments before the smoothness.
    const PREDICATES: [(&str, usize); 12] = [
        ("ContDiff", 1),
        ("ContDiffAt", 1),
        ("ContDiffOn", 1),
        ("ContDiffWithinAt", 1),
        ("ContMDiff", 2),
        ("ContMDiffAt", 2),
        ("ContMDiffOn", 2),
        ("ContMDiffWithinAt", 2),
        ("Diffeomorph", 4),
        ("IsManifold", 1),
        ("LieGroup", 1),
        ("ContMDiffVectorBundle", 0),
    ];
    let name_part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '\'' | '.');
    let mut start = 0;
    for word in text.split(|c| !name_part(c)) {
        let end = start + word.len();
        let found = PREDICATES.iter().find(|(name, _)| *name == word);
        if let Some((name, before)) = found
            && let Some(smoothness) = arguments(&text[end..]).nth(*before)
        {
            let inner = smoothness.trim_start_matches('(').trim_end_matches(')');
            let (value, kind) = inner.split_once(':').unwrap_or((inner, ""));
            if value.trim() == "⊤" && !kind.trim_start().starts_with("ℕ∞") {
                return Some((text[..end].matches('\n').count() + 1, name));
            }
        }
        start = end + text[end..].chars().next().map_or(0, char::len_utf8);
    }
    None
}

/// The explicit arguments that follow a name, each a word or a bracketed group.
fn arguments(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        rest = rest.trim_start();
        let mut depth = 0usize;
        let end = rest
            .char_indices()
            .find_map(|(at, c)| {
                match c {
                    '(' | '[' | '{' | '⟨' => depth += 1,
                    ')' | ']' | '}' | '⟩' if depth == 0 => return Some(at),
                    ')' | ']' | '}' | '⟩' => depth -= 1,
                    _ if depth == 0 && c.is_whitespace() => return Some(at),
                    _ => {}
                }
                None
            })
            .unwrap_or(rest.len());
        let argument;
        (argument, rest) = rest.split_at(end);
        (!argument.is_empty()).then_some(argument)
    })
}

/// Namespacing permits additional MCP tools without changing Beam or the loop.
pub struct ExtraTool {
    pub spec: ToolSpec,
    pub original_name: String,
    /// Shared by every tool from the same server.
    pub server: Arc<Beam>,
}
impl Tool for ExtraTool {
    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }
    fn call<'a>(&'a self, args: Value, _ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            self.server
                .call(&self.original_name, &args)
                .await
                .map(truncate)
        })
    }
}

#[cfg(test)]
#[path = "../tests/unit/tools.rs"]
mod tests;
