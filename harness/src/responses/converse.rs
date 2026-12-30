//! Amazon Bedrock Converse. Tool calls, results and signed reasoning blocks
//! share alternating assistant/user messages. A reply is a single JSON body.

use super::{Attempt, Completion, Content, ContextLengthExceeded, Item, ModelConfig};
use anyhow::{Result, ensure};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Map, Value, json};

/// A model ID or inference profile ARN occupies one path segment.
pub(super) fn path(model: &str) -> String {
    const ESCAPE: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~');
    format!("model/{}/converse", utf8_percent_encode(model, ESCAPE))
}

pub(super) fn body(
    config: &ModelConfig,
    instructions: &str,
    input: &[Item],
    tools: &[Value],
) -> Value {
    let model = &config.model;
    let claude = model.contains("anthropic.");
    let mut system = vec![json!({"text": instructions})];
    let mut messages = messages(input);
    if claude {
        // Cache the instructions and the conversation so far; later turns only append.
        system.push(json!({"cachePoint": {"type": "default"}}));
        if let Some(last) = messages.last_mut() {
            last["content"]
                .as_array_mut()
                .expect("messages have content")
                .push(json!({"cachePoint": {"type": "default"}}));
        }
    }
    let mut body = json!({
        "system": system,
        "messages": messages,
        "inferenceConfig": {"maxTokens": config.max_output_tokens},
    });
    // Converse needs the tool definitions whenever the history has tool blocks.
    if !tools.is_empty() {
        body["toolConfig"] = json!({"tools": tools.iter().map(tool).collect::<Vec<_>>()});
    }
    if let Some(fields) = reasoning(model, &config.effort) {
        body["additionalModelRequestFields"] = fields;
    }
    body
}

/// Each provider names its reasoning setting differently. Other models get none.
fn reasoning(model: &str, effort: &str) -> Option<Value> {
    if effort.is_empty() || effort == "none" {
        None
    } else if model.contains("anthropic.") {
        Some(
            json!({"thinking": {"type": "adaptive", "display": "summarized"},
                    "output_config": {"effort": effort}}),
        )
    } else if model.contains("openai.") {
        Some(json!({"reasoning": {"effort": effort}}))
    } else {
        None
    }
}

fn tool(definition: &Value) -> Value {
    json!({"toolSpec": {
        "name": definition["name"],
        "description": definition["description"],
        "inputSchema": {"json": definition["parameters"]},
    }})
}

fn messages(input: &[Item]) -> Vec<Value> {
    let mut messages: Vec<Value> = Vec::new();
    let mut add = |role: &str, block: Value| match messages.last_mut() {
        // Converse needs the roles to alternate, so one turn is one message.
        Some(last) if last["role"] == role => last["content"]
            .as_array_mut()
            .expect("messages have content")
            .push(block),
        _ => messages.push(json!({"role": role, "content": [block]})),
    };
    for item in input {
        match item {
            Item::Message { role, content, .. } => {
                let text = Content::join(content);
                // Converse rejects blank text blocks.
                if !text.trim().is_empty() {
                    let role = if role == "assistant" {
                        "assistant"
                    } else {
                        "user"
                    };
                    add(role, json!({"text": text}));
                }
            }
            Item::FunctionCall {
                call_id,
                name,
                arguments,
                ..
            } => add(
                "assistant",
                json!({"toolUse": {"toolUseId": call_id, "name": name, "input": input_object(arguments)}}),
            ),
            Item::FunctionCallOutput { call_id, output } => {
                let text = if output.trim().is_empty() {
                    "(no output)"
                } else {
                    output
                };
                add(
                    "user",
                    json!({"toolResult": {"toolUseId": call_id, "content": [{"text": text}]}}),
                );
            }
            Item::WebSearchCall { .. } => {}
            // Only blocks this wire received go back; other wires' reasoning has no block.
            Item::Reasoning { rest } => {
                if let Some(block) = rest.get("converse") {
                    add("assistant", block.clone());
                }
            }
        }
    }
    messages
}

/// Tool input as Converse needs it, a JSON object. Text that is not one, such as
/// arguments with an unescaped LaTeX backslash, stays readable inside one. The
/// tool has already refused such a call.
fn input_object(arguments: &str) -> Value {
    match serde_json::from_str::<Value>(arguments) {
        Ok(value) if value.is_object() => value,
        _ if arguments.trim().is_empty() => json!({}),
        _ => json!({"invalid_arguments": arguments}),
    }
}

/// Bedrock reports an over-long input in the message of a validation error.
pub(super) fn context_length_exceeded(error: &Value) -> bool {
    error["message"].as_str().is_some_and(|message| {
        [
            "Input is too long",
            "prompt is too long",
            "maximum context length",
        ]
        .iter()
        .any(|text| message.contains(text))
    })
}

pub(super) fn completion(reply: &Value) -> Result<Attempt> {
    let usage = &reply["usage"];
    let stop = reply["stopReason"].as_str().unwrap_or_default();
    let incomplete = match stop {
        "end_turn" | "stop_sequence" | "tool_use" => None,
        "max_tokens" => Some("max_output_tokens"),
        "guardrail_intervened" | "content_filtered" | "refusal" => Some("content_filter"),
        "model_context_window_exceeded" => {
            // A 200 response may have generated tokens before hitting the limit.
            return Err(ContextLengthExceeded {
                message: "Bedrock ran out of context window".into(),
                generated: usage["outputTokens"].as_u64(),
            }
            .into());
        }
        _ => {
            return Ok(Attempt::Retry(format!(
                "missing or invalid Converse stop reason: {stop}"
            )));
        }
    };
    let mut items = Vec::new();
    let blocks = reply
        .pointer("/output/message/content")
        .and_then(Value::as_array);
    ensure!(
        blocks.is_some() || incomplete.is_some(),
        "missing Converse content"
    );
    let mut has_calls = false;
    for block in blocks.into_iter().flatten() {
        if let Some(text) = block["text"].as_str() {
            items.push(Item::assistant(text.into()));
        } else if block.get("reasoningContent").is_some() {
            // Keep the entire signed or redacted block for the next turn.
            let mut rest = Map::new();
            rest.insert("converse".into(), block.clone());
            items.push(Item::Reasoning { rest });
        } else if let Some(call) = block.get("toolUse")
            && incomplete.is_none()
        {
            ensure!(call["input"].is_object(), "invalid Converse tool input");
            has_calls = true;
            items.push(Item::FunctionCall {
                call_id: call["toolUseId"].as_str().unwrap_or_default().into(),
                name: call["name"].as_str().unwrap_or_default().into(),
                arguments: call["input"].to_string(),
                rest: Map::new(),
            });
        }
    }
    ensure!(
        has_calls == (stop == "tool_use"),
        "inconsistent Converse tool stop"
    );
    let count = |key: &str| usage[key].as_u64().unwrap_or(0);
    let cached = count("cacheReadInputTokens");
    // Converse reports cache reads/writes separately from uncached input.
    let normalized = json!({
        "input_tokens": count("inputTokens").saturating_add(cached).saturating_add(count("cacheWriteInputTokens")),
        "input_tokens_details": {"cached_tokens": cached},
        "output_tokens": usage["outputTokens"],
    });
    Completion::translated(items, normalized, usage, stop, incomplete, vec![])
}

#[cfg(test)]
#[path = "../../tests/unit/converse.rs"]
mod tests;
