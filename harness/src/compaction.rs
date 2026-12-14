//! Compact a full conversation without restarting the sandbox or its helpers.
//!
//! The same prover writes a short handoff. Original instructions and the initial
//! task are kept verbatim; only conversation history is replaced. The target on
//! disk remains authoritative. Captured history, summary requests and snapshots
//! stay in the attempt's artifacts, so compaction never erases the rollout.

use crate::responses::{Client, ContextLengthExceeded, Item, Usage};
use crate::tools::Ctx;
use crate::trace::{Trace, artifact, json_artifact};
use anyhow::{Context, Result};
use serde_json::{Value, json};

const SUMMARY_INSTRUCTIONS: &str = "Write a concise handoff for the same Lean prover continuing \
this task. Do not solve new mathematics or call tools. Preserve the current plan, proven lemmas \
and their exact names, failed approaches, remaining obligations, recent Lean/verifier feedback, \
and IDs/status of existing helper agents. Distinguish checked facts from conjectures. The proof \
file on disk is authoritative. Include useful details from any previous handoff. Return only \
the handoff, under 1500 words.";

/// No lifetime limit on compactions. The caller only prevents an immediate loop
/// if even the freshly compacted conversation cannot fit the provider's window.
pub(crate) async fn compact(
    client: &Client,
    history: &[Item],
    tools: &[Value],
    ctx: &Ctx,
    number: usize,
    capture: bool,
    usage: &mut Usage,
) -> Result<Vec<Item>> {
    let task = history.first().context("missing initial task")?.clone();
    let mut input = history.to_vec();
    input.push(Item::user("Write the continuation handoff now."));
    // Keep tool definitions for historical calls, but forbid new calls.
    let mut body = client.summary_body(SUMMARY_INSTRUCTIONS, &input, tools, Some(&ctx.id));
    let dir = ctx.artifacts.join(format!("compaction-{number:04}"));
    std::fs::create_dir(&dir)?;
    for path in &ctx.proof_files {
        let bytes = ctx
            .sandbox
            .read_file(&ctx.root, path, crate::proof_files::MAX_FILE)
            .await?;
        let dest = if ctx.proof_files.len() == 1 {
            dir.join("candidate.lean")
        } else {
            dir.join("candidate").join(path.as_path())
        };
        std::fs::create_dir_all(dest.parent().unwrap())?;
        artifact(&dest, &bytes)?;
    }
    let history = serde_json::to_value(history)?;
    if capture {
        json_artifact(&dir.join("history.json"), &history)?;
    }
    ctx.trace.event(
        &ctx.id,
        "compaction_start",
        json!({
            "number": number, "items_before": history.as_array().map(Vec::len), "artifacts": dir,
        }),
    );

    // Reserving a short answer usually fits where the normal 300k output reserve
    // does not.
    let mut summary = None;
    for pass in 0..2 {
        let stem = format!("summary-{}", pass + 1);
        if capture {
            json_artifact(&dir.join(format!("{stem}-request.json")), &body)?;
        }
        let stream = Trace::open_capture(capture, &dir.join(format!("{stem}-stream.jsonl")))?;
        match client
            .complete(&body, &ctx.trace, &ctx.id, stream.as_ref())
            .await
        {
            Ok(completion) => {
                usage.add(&completion.usage);
                if capture {
                    json_artifact(&dir.join(format!("{stem}-response.json")), &completion)?;
                }
                ctx.trace.event(
                    &ctx.id,
                    "compaction_model",
                    json!({
                        "number": number, "usage": completion.usage,
                        "incomplete": completion.incomplete,
                        "request": capture.then(|| dir.join(format!("{stem}-request.json"))),
                        "response": capture.then(|| dir.join(format!("{stem}-response.json"))),
                    }),
                );
                if client.config.logprobs {
                    completion.require_logprobs()?;
                }
                let text = completion
                    .items
                    .iter()
                    .filter_map(Item::assistant_text)
                    .collect::<Vec<_>>()
                    .join("\n");
                if completion.incomplete.is_none() && !text.trim().is_empty() {
                    summary = Some(text);
                    break;
                }
            }
            Err(error) if error.is::<ContextLengthExceeded>() && pass == 0 => {}
            Err(error) => return Err(error).context("context compaction failed"),
        }
        // One large tool result can fill even the summary request. Use bounded
        // excerpts as plain text, never dangling function-call/output items.
        let excerpt = [Item::user(excerpt(&history)?)];
        body = client.summary_body(SUMMARY_INSTRUCTIONS, &excerpt, tools, Some(&ctx.id));
    }
    // If reasoning used the summary's output budget, preserve recent raw state
    // instead. This fallback adds no claims and the saved file is still intact.
    let summary = match summary {
        Some(text) => text,
        None => excerpt(&history)?,
    };
    let handoff = format!(
        "Conversation compacted. Continue the original task; do not give up. \
         The sandbox, files and existing helpers are unchanged. Read {} and check current Lean \
         diagnostics before editing; the file is authoritative and this handoff may contain \
         unverified claims. Collect existing helpers rather than duplicating their tasks.\n\n{summary}",
        ctx.proof_files
            .iter()
            .map(|p| p.as_str())
            .collect::<Vec<_>>()
            .join(", "),
    );
    artifact(&dir.join("handoff.txt"), handoff.as_bytes())?;
    ctx.trace.event(
        &ctx.id,
        "compaction",
        json!({
            "number": number, "items_after": 2, "artifacts": dir,
        }),
    );
    ctx.trace.check()?;
    Ok(vec![task, Item::user(handoff)])
}

fn excerpt(items: &Value) -> Result<String> {
    let text = serde_json::to_string(items)?;
    let limit = 32 * 1024;
    if text.len() <= 2 * limit {
        return Ok(text);
    }
    let head = text.floor_char_boundary(limit);
    let tail = text.ceil_char_boundary(text.len() - limit);
    Ok(format!(
        "{}\n...[history omitted; reread the current proof file]...\n{}",
        &text[..head],
        &text[tail..]
    ))
}
