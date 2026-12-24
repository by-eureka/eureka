//! The model/tool loop for one attempt.
//!
//! search.rs sets up the sandbox and tools, calls `run`, and does cleanup and
//! verification afterwards. `run` returns an Outcome even when the model fails,
//! so the caller can still save the target file.
//!
//! History is append-only between compactions so prefix caching keeps working. With
//! `--cache-dir`, proof requests are also memoized on disk, keyed by their exact
//! bodies. Compaction summaries are captured with their own artifacts.

use crate::beam::ToolSpec;
use crate::responses::{Client, Completion, ContextLengthExceeded, Item, Usage, parse_arguments};
use crate::tools::{Ctx, Ending, Tool, definition};
use crate::trace::{Trace, json_artifact};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

pub mod research;
use research::{LeanTools, Research};

#[derive(Clone, Debug)]
pub struct AgentConfig {
    /// HTTP retries within a turn don't count against this.
    pub max_turns: usize,
    /// Consecutive clipped replies without a message or tool call. Zero disables this limit.
    pub max_empty_turns: usize,
    pub cache_dir: Option<PathBuf>,
    pub capture_requests: bool,
    /// A text-only reply is a continuation, not permission to abandon the task.
    pub dont_give_up: bool,
    pub remind_at_limit: bool,
}

/// Why a conversation ended. Verification is a separate decision about the saved files.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Termination {
    /// The lead called `submit` or a helper called `finish`.
    Submitted,
    Reported,
    Abstained,
    #[default]
    TurnLimit,
    OutputLimit,
    EmptyTurnLimit,
    NoToolCalls,
    Cancelled,
    StartupError,
    Error,
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub turns: usize,
    pub usage: Usage,
    pub last_message: Option<String>,
    pub error: Option<String>,
    pub termination: Termination,
}

/// On error, the Outcome still has the usage and last message from the turns
/// that completed.
pub async fn run(
    client: &Client,
    config: &AgentConfig,
    instructions: &str,
    prompt: &str,
    tools: &[Arc<dyn Tool>],
    ctx: &Ctx,
) -> Outcome {
    let session = Session {
        id: &ctx.id,
        trace: &ctx.trace,
        artifacts: &ctx.artifacts,
        stop: &ctx.stop,
        ending: &ctx.ending,
        tools: Tools::Workspace { ctx, tools },
    };
    attempt(client, config, instructions, prompt, &session).await
}

/// By default the packet supplies all available evidence. Validation failures
/// go back to the model just like compiler diagnostics in a Lean session.
pub trait Report: Sync {
    fn kind(&self) -> ReportKind {
        ReportKind::Reading
    }
    /// Optional read-only access to evidence too large to inline in a packet.
    fn reference(&self) -> Option<&dyn Reference> {
        None
    }
    fn description(&self) -> &str;
    fn schema(&self) -> Value;
    /// A free-form document can arrive as a complete message. Structured
    /// decisions require a tool call. Both paths use the same validator.
    fn text_args(&self, _text: &str) -> Option<Value> {
        None
    }
    fn accept(&self, args: Value) -> Result<String>;
}

pub trait Reference: Sync {
    fn spec(&self) -> ToolSpec;
    fn read(&self, args: Value) -> Result<String>;
}

pub enum ReportKind {
    Reading,
    Mathematics(Research),
    OutlineReview(LeanTools),
    PeerReply(LeanTools),
    ProofPlan(LeanTools),
    Writeup,
}

/// Optional advice may run out of turns. A required report (in particular
/// a statement assessment) must still fail closed.
#[derive(Debug, thiserror::Error)]
#[error("no report, termination \"turn_limit\"")]
pub struct ReportTurnLimit;

enum Tools<'a> {
    Workspace {
        ctx: &'a Ctx,
        tools: &'a [Arc<dyn Tool>],
    },
    Report(&'a dyn Report, Option<&'a Research>),
}

struct Session<'a> {
    id: &'a str,
    trace: &'a Trace,
    artifacts: &'a Path,
    stop: &'a CancellationToken,
    ending: &'a Mutex<Option<Ending>>,
    tools: Tools<'a>,
}

/// No proof workspace or shell. A mathematical planner may use the research
/// tools provided for its session. A report is never a proof submission.
pub async fn report(
    client: &Client,
    max_turns: usize,
    instructions: &str,
    prompt: &str,
    form: &dyn Report,
    artifacts: &Path,
    stop: &CancellationToken,
) -> Result<String> {
    let trace = Trace::open(&artifacts.join("trace.jsonl"))?;
    let config = AgentConfig {
        max_turns,
        max_empty_turns: 3,
        capture_requests: false,
        cache_dir: None,
        dont_give_up: true,
        remind_at_limit: false,
    };
    let ending = Mutex::new(None);
    let (role, workflow, research) = match form.kind() {
        ReportKind::Reading => ("Reader", "review", None),
        ReportKind::Mathematics(tools) => ("Mathematician", "outline", Some(tools)),
        ReportKind::OutlineReview(tools) => ("Reviewer", "check_outline", Some(tools.into())),
        ReportKind::PeerReply(tools) => ("Peer", "answer_question", Some(tools.into())),
        ReportKind::ProofPlan(tools) => ("Planner", "decompose", Some(tools.into())),
        ReportKind::Writeup => ("Author", "writeup", None),
    };
    let session = Session {
        id: "attempt-000001",
        trace: &trace,
        artifacts,
        stop,
        ending: &ending,
        tools: Tools::Report(form, research.as_ref()),
    };
    json_artifact(
        &artifacts.join("routing.json"),
        &json!({"model":client.config.model, "role":role}),
    )?;
    trace.event(
        session.id,
        "attempt_start",
        json!({"role":role,"artifacts":artifacts}),
    );
    let outcome = attempt(client, &config, instructions, prompt, &session).await;
    let note = ending.lock().unwrap().take().and_then(Ending::note);
    let receipt = json!({
        "id":session.id, "workflow":workflow, "termination":outcome.termination,
        "turns":outcome.turns, "usage":outcome.usage, "submitted":false, "note":note,
        "status":if note.is_some() {"reported"} else {"failed"}, "detail":outcome.error,
        "last_message":outcome.last_message
    });
    json_artifact(&artifacts.join("result.json"), &receipt)?;
    let result = note.with_context(|| {
        outcome
            .error
            .unwrap_or_else(|| format!("no report, termination {}", receipt["termination"]))
    });
    trace.event(session.id, "attempt_end", receipt);
    trace.check()?;
    match outcome.termination {
        Termination::OutputLimit => Err(crate::budget::Exhausted.into()),
        Termination::TurnLimit | Termination::EmptyTurnLimit => Err(ReportTurnLimit.into()),
        _ => result,
    }
}

async fn attempt(
    client: &Client,
    config: &AgentConfig,
    instructions: &str,
    prompt: &str,
    ctx: &Session<'_>,
) -> Outcome {
    let mut outcome = Outcome::default();
    outcome.termination =
        match run_loop(client, config, instructions, prompt, ctx, &mut outcome).await {
            Ok(reason) => reason,
            Err(error) => {
                outcome.error = Some(format!("{error:#}"));
                ctx.trace.event(
                    ctx.id,
                    "agent_error",
                    json!({"turn": outcome.turns, "error": outcome.error, "usage": outcome.usage}),
                );
                Termination::Error
            }
        };
    outcome
}

async fn run_loop(
    client: &Client,
    config: &AgentConfig,
    instructions: &str,
    prompt: &str,
    ctx: &Session<'_>,
    outcome: &mut Outcome,
) -> Result<Termination> {
    let mut specs: Vec<Value> = match ctx.tools {
        Tools::Workspace { tools, .. } => tools.iter().map(|t| definition(&t.spec())).collect(),
        Tools::Report(form, _) => vec![definition(&ToolSpec {
            name: "finish_report".into(),
            description: form.description().into(),
            input_schema: form.schema(),
            read_only: false,
        })],
    };
    let mut web = match ctx.tools {
        Tools::Report(_, Some(resources)) => resources.web_search.as_ref().map(|s| s.session()),
        _ => None,
    };
    anyhow::ensure!(
        web.is_none() || client.config.wire == crate::responses::Wire::Responses,
        "provider web search requires the Responses API"
    );
    let accepts_report = specs.iter().any(|tool| tool["name"] == "finish_report");
    let can_probe = specs.iter().any(|tool| tool["name"] == "lean_check");
    let cache_endpoint = client.cache_endpoint();
    let mut items = vec![Item::user(prompt)];
    let mut requests = 0;
    let mut compactions = 0;
    let mut compacted_since_response = false;
    let mut deadline_announced = false;
    let mut empty_turns = 0;
    let mut inbox = match ctx.tools {
        Tools::Workspace { ctx, .. } => ctx.peer.as_ref().map(crate::mail::Inbox::new),
        Tools::Report(..) => None,
    };

    while outcome.turns < config.max_turns {
        if ctx.stop.is_cancelled() {
            return Ok(Termination::Cancelled);
        }
        ctx.trace.check()?;
        if let Some(inbox) = &mut inbox
            && let Some(notice) = inbox.notice().await?
        {
            ctx.trace
                .event(ctx.id, "inbox_notice", json!({"text":notice}));
            items.push(Item::user(notice));
        }
        let remaining = config.max_turns - outcome.turns;
        if config.remind_at_limit && !deadline_announced && remaining <= 3 {
            let finish = if specs.iter().any(|tool| tool["name"] == "request_replan") {
                "submit your completed proof if ready. Otherwise keep making useful edits. \
                 Your last draft is saved automatically"
            } else if specs.iter().any(|tool| tool["name"] == "submit") {
                "submit your completed proof for independent verification"
            } else if accepts_report {
                "finish_report with the checked claims and remaining gaps"
            } else {
                "finish with your checked result for the lead"
            };
            items.push(Item::user(format!(
                "{remaining} model turns remain in this task. Please {finish}."
            )));
            deadline_announced = true;
        }
        outcome.turns += 1;
        requests += 1;
        // Keep finish_report. Only offer lookups with a turn to use the result.
        if let Tools::Report(form, research) = ctx.tools {
            specs.truncate(1);
            if remaining == 1 && research.is_some() {
                items.push(Item::user("Last turn. Use finish_report now."));
            } else if remaining > 1 {
                if let Some(research) = research {
                    research.offer(&mut specs);
                }
                if let Some(reference) = form.reference() {
                    specs.push(definition(&reference.spec()));
                }
            }
        }
        let mut body = client.body(instructions, &items, &specs, Some(ctx.id));
        if remaining > 1
            && let Some(web) = &web
        {
            web.configure(&mut body);
        }
        let started = Instant::now();
        let request_file = ctx.artifacts.join(format!("request-{requests:04}.json"));
        if config.capture_requests {
            // The API key is sent as a header, so the body is safe to save.
            json_artifact(&request_file, &body)?;
        }
        ctx.trace.event(ctx.id, "model_start", json!({"turn": outcome.turns, "request_number": requests, "request": config.capture_requests.then_some(&request_file)}));
        // Older controllers could cache a response before checking its required scores.
        let previous = cached_completion(config, &body, &cache_endpoint)
            .filter(|c| !client.config.logprobs || c.require_logprobs().is_ok());
        let (completion, cached) = match previous {
            Some(c) => (c, true),
            None => {
                let capture = Trace::open_capture(
                    config.capture_requests,
                    &ctx.artifacts.join(format!("stream-{requests:04}.jsonl")),
                )?;
                let c = tokio::select! {
                    biased;
                    // Check cancellation first so a stopped attempt doesn't take another turn.
                    _ = ctx.stop.cancelled() => { return Ok(Termination::Cancelled); }
                    result = client.complete(&body, ctx.trace, ctx.id, capture.as_ref()) => result,
                };
                let c = match c {
                    Ok(c) => c,
                    Err(error) if error.is::<crate::budget::Exhausted>() => {
                        outcome.turns -= 1;
                        return Ok(Termination::OutputLimit);
                    }
                    Err(error)
                        if error.is::<ContextLengthExceeded>() && !compacted_since_response =>
                    {
                        // A blind reading must include the complete packet.
                        let Tools::Workspace { ctx: workspace, .. } = ctx.tools else {
                            return Err(error)
                                .context("complete packet exceeds the context window");
                        };
                        drop(body);
                        compactions += 1;
                        items = tokio::select! {
                            biased;
                            _ = ctx.stop.cancelled() => { return Ok(Termination::Cancelled); }
                            result = crate::compaction::compact(client, items, &specs, workspace,
                                compactions, config.capture_requests, &mut outcome.usage) => result?,
                        };
                        compacted_since_response = true;
                        empty_turns = 0;
                        // A rejected request did no proof work. Unique request
                        // numbers retain it without spending the agent's turn budget.
                        outcome.turns -= 1;
                        continue;
                    }
                    Err(error) if error.is::<ContextLengthExceeded>() => {
                        return Err(error)
                            .context("compacted conversation still exceeds the context window");
                    }
                    Err(error) => return Err(error),
                };
                (c, false)
            }
        };
        compacted_since_response = false;
        outcome.usage.add(&completion.usage);
        if let Some(web) = &mut web {
            web.record(&completion, ctx.trace, ctx.id, outcome.turns);
        }
        let response_file = ctx.artifacts.join(format!("response-{requests:04}.json"));
        if config.capture_requests {
            json_artifact(&response_file, &completion)?;
        }
        let message = completion
            .items
            .iter()
            .filter_map(Item::assistant_text)
            .collect::<Vec<_>>()
            .join("\n");
        ctx.trace.event(
            ctx.id,
            "model",
            json!({
                "turn": outcome.turns, "ms": started.elapsed().as_millis(), "cached_response": cached,
                "request_number": requests, "request": config.capture_requests.then_some(&request_file),
                "response": config.capture_requests.then_some(&response_file),
                "usage": completion.usage, "items": completion.items.len(), "incomplete": completion.incomplete,
                "text": message,
            }),
        );
        if !cached {
            if client.config.logprobs {
                completion.require_logprobs()?;
            }
            store_completion(config, &body, &completion, &cache_endpoint);
        }
        if let Some(text) = completion
            .items
            .iter()
            .filter_map(Item::assistant_text)
            .next_back()
        {
            outcome.last_message = Some(text);
        }

        let calls: Vec<(String, String, String)> = completion
            .items
            .iter()
            .filter_map(|item| match item {
                Item::FunctionCall {
                    call_id,
                    name,
                    arguments,
                    ..
                } => Some((call_id.clone(), name.clone(), arguments.clone())),
                _ => None,
            })
            .collect();
        let incomplete = completion.incomplete.clone();
        // Keep one continuation of an interrupted thought. Repeated clipped
        // turns with no message or action can otherwise fill the context
        // before the worker has made a single observation. Never discard a
        // visible message, a tool call or its associated provider state.
        let silent = incomplete.is_some()
            && completion
                .items
                .iter()
                .all(|i| matches!(i, Item::Reasoning { .. }));
        if !silent || empty_turns == 0 {
            items.extend(completion.items);
        }
        if silent {
            empty_turns += 1;
            if empty_turns == config.max_empty_turns {
                return Ok(Termination::EmptyTurnLimit);
            }
        } else {
            empty_turns = 0;
        }
        if calls.is_empty() {
            if let Some(reason) = incomplete {
                // Repeating an open-ended request can burn the entire budget
                // without obtaining a single observation from the compiler.
                let next = if can_probe {
                    "Use lean_check now on just one definition, lemma signature or proof step. Use its result to decide the next step."
                } else {
                    "Make one short tool call with the essential result. Omit commentary."
                };
                items.push(Item::user(format!(
                    "Your previous turn stopped early ({reason}) without a tool call. {next}"
                )));
                continue;
            }
            if let Tools::Report(form, _) = ctx.tools
                && !message.is_empty()
                && let Some(args) = form.text_args(&message)
            {
                match form.accept(args) {
                    Ok(note) => {
                        *ctx.ending.lock().unwrap() = Some(Ending::Report(note));
                        return Ok(Termination::Reported);
                    }
                    Err(e) => {
                        items.push(Item::user(format!("Invalid report. {e:#}")));
                        continue;
                    }
                }
            }
            if accepts_report {
                items.push(Item::user("Use finish_report with the requested result, or submit a complete proof if your workflow offers submit. Follow the tool's schema."));
                continue;
            }
            if config.dont_give_up {
                items.push(Item::user(if can_probe {
                    "Use a tool for the next step. If the full proof is out of reach, check one \
                    useful lemma and save it in the Lean file for the next attempt. Skip status \
                    reports. Use the completion tool when your assignment is ready."
                } else {
                    "Continue the assigned workflow. Use the available completion tool for your role \
                    when its requested proof, report or handoff is ready."
                }));
                continue;
            }
            // A reply with no tool calls ends the attempt without a submission.
            return Ok(Termination::NoToolCalls);
        }

        // Model call order is observable. Concurrency is explicit in lean_check
        // batches and independently owned subagents.
        for (call_id, name, arguments) in &calls {
            let output = tokio::select! {
                biased;
                // An experiment observes cancellation itself. Give it time
                // to close its private sandbox before dropping the call.
                _ = ctx.stop.cancelled(), if matches!(ctx.tools, Tools::Workspace { .. }) => { return Ok(Termination::Cancelled); }
                output = invoke(call_id, name, arguments, outcome.turns, &specs, ctx) => output,
            };
            items.push(Item::output(call_id, output));
            if let Some(ending) = ctx.ending.lock().unwrap().as_ref() {
                return Ok(match ending {
                    Ending::Report(_) => Termination::Reported,
                    Ending::Abstain => Termination::Abstained,
                    Ending::Submit(_) | Ending::Handoff(_) => Termination::Submitted,
                });
            }
            if ctx.stop.is_cancelled() {
                return Ok(Termination::Cancelled);
            }
        }
    }
    Ok(Termination::TurnLimit)
}

/// Run one tool call. Errors are returned as `ERROR: ...` text for the model to
/// read. If the watchdog fires, the tool may be wedged, so the whole attempt is
/// cancelled.
async fn invoke(
    call_id: &str,
    name: &str,
    arguments: &str,
    turn: usize,
    offered: &[Value],
    ctx: &Session<'_>,
) -> String {
    let started = Instant::now();
    ctx.trace.event(
        ctx.id,
        "tool_start",
        json!({"turn": turn, "call_id": call_id, "name": name, "arguments": arguments}),
    );
    let call = async {
        let args = parse_arguments(arguments)?;
        match ctx.tools {
            Tools::Workspace { ctx, tools } => {
                let tool = tools
                    .iter()
                    .find(|t| t.spec().name == name)
                    .with_context(|| format!("unknown tool `{name}`"))?;
                tool.call(args, ctx).await
            }
            Tools::Report(form, research) => {
                let lookup =
                    name != "finish_report" && offered.iter().any(|spec| spec["name"] == name);
                if lookup
                    && let Some(reference) = form.reference()
                    && reference.spec().name == name
                {
                    return reference.read(args);
                }
                if lookup && let Some(research) = research {
                    return research.call(name, args, ctx.stop).await;
                }
                anyhow::ensure!(name == "finish_report", "unknown tool `{name}`");
                let note = form.accept(args)?;
                *ctx.ending.lock().unwrap() = Some(Ending::Report(note));
                Ok("reported".to_owned())
            }
        }
    };
    // The shell watchdog must not drop a nested session midway through
    // closing an experiment. It has its own per-call limits and cancellation.
    let result = if matches!(ctx.tools, Tools::Report(..)) && name == "ask_peer" {
        Ok(call.await)
    } else {
        tokio::time::timeout(std::time::Duration::from_secs(1830), call).await
    };
    let output = match result {
        Ok(result) => result.unwrap_or_else(|e| format!("ERROR: {e:#}")),
        Err(_) => {
            ctx.stop.cancel();
            "ERROR: tool watchdog expired; stopping attempt".into()
        }
    };
    ctx.trace.event(
        ctx.id,
        "tool",
        json!({"turn": turn, "call_id": call_id, "name": name, "error": output.starts_with("ERROR:"), "arguments": arguments, "ms": started.elapsed().as_millis(), "output": output}),
    );
    output
}

fn cache_path(config: &AgentConfig, body: &Value, endpoint: &str) -> Option<PathBuf> {
    let dir = config.cache_dir.as_ref()?;
    let mut hash = Sha256::new();
    // Include the endpoint so two servers with the same model name don't share entries.
    hash.update(endpoint.as_bytes());
    hash.update([0]);
    hash.update(serde_json::to_vec(body).ok()?);
    let digest = hash.finalize();
    Some(dir.join(format!("{:x}.json", digest)))
}

fn cached_completion(config: &AgentConfig, body: &Value, endpoint: &str) -> Option<Completion> {
    // An unreadable entry is a miss.
    let text = std::fs::read(cache_path(config, body, endpoint)?).ok()?;
    serde_json::from_slice::<Completion>(&text)
        .ok()?
        .for_replay()
}

fn store_completion(config: &AgentConfig, body: &Value, completion: &Completion, endpoint: &str) {
    // Best effort: a failed cache write shouldn't fail the turn.
    if let Some(path) = cache_path(config, body, endpoint) {
        let dir = path.parent().unwrap();
        if std::fs::create_dir_all(dir).is_ok()
            && let Ok(mut temp) = tempfile::NamedTempFile::new_in(dir)
            && serde_json::to_writer(temp.as_file_mut(), completion).is_ok()
        {
            let _ = temp.persist(path);
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/agent.rs"]
mod tests;
