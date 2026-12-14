//! The Amazon Bedrock Converse API (`POST /model/{model}/converse`), which serves
//! models that Bedrock offers on neither the Responses nor the Chat Completions
//! route, such as Claude, GPT and Grok, as well as the open-weight models.
//!
//! As with `chat.rs`, the conversation stays in Responses items. [`body`] turns
//! them into Converse messages, and [`completion`] turns a reply into items with
//! a Responses-shaped terminal response. Requests are not streamed: Converse
//! streams in a binary event format, and one reply fits well within the idle
//! timeout. Reasoning blocks are kept with the raw block and sent back
//! unchanged, as Claude requires for its thinking during tool use.

use crate::responses::{Content, ContextLengthExceeded, Item};
use serde_json::{Map, Value, json};

/// The URL path for `model`, which may be an ARN.
pub(crate) fn path(model: &str) -> String {
    let id = model
        .replace('%', "%25")
        .replace(':', "%3A")
        .replace('/', "%2F");
    format!("model/{id}/converse")
}

/// The request body for one reply.
pub(crate) fn body(
    model: &str,
    effort: &str,
    max_output_tokens: u32,
    instructions: &str,
    input: &[Item],
    tools: &[Value],
) -> Value {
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
        "inferenceConfig": {"maxTokens": max_output_tokens},
    });
    // Converse needs the tool definitions whenever the history has tool blocks.
    if !tools.is_empty() {
        body["toolConfig"] = json!({"tools": tools.iter().map(tool).collect::<Vec<_>>()});
    }
    if let Some(fields) = reasoning(model, effort) {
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
                let text: String = content
                    .iter()
                    .map(|part| match part {
                        Content::InputText { text } | Content::OutputText { text } => text.as_str(),
                    })
                    .collect();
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
pub(crate) fn context_length_exceeded(error: &Value) -> bool {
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

/// The items and a Responses-shaped terminal response with its status.
pub(crate) fn completion(
    reply: &Value,
) -> Result<(Vec<Item>, Value, &'static str), ContextLengthExceeded> {
    let stop = reply["stopReason"].as_str().unwrap_or_default();
    let incomplete = match stop {
        "max_tokens" => Some("max_output_tokens"),
        "guardrail_intervened" | "content_filtered" | "refusal" => Some("content_filter"),
        "model_context_window_exceeded" => {
            return Err(ContextLengthExceeded(format!(
                "stop reason {stop}: the input fills the context window"
            )));
        }
        _ => None,
    };
    let blocks = reply
        .pointer("/output/message/content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut items = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        if let Some(text) = block["text"].as_str() {
            items.push(Item::Message {
                role: "assistant".into(),
                content: vec![Content::OutputText { text: text.into() }],
                rest: Map::new(),
            });
        } else if let Some(reasoning) = block.get("reasoningContent") {
            let text = reasoning
                .pointer("/reasoningText/text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let mut rest = Map::new();
            rest.insert("summary".into(), json!([]));
            rest.insert(
                "content".into(),
                json!([{"type": "reasoning_text", "text": text}]),
            );
            rest.insert("converse".into(), block.clone());
            items.push(Item::Reasoning { rest });
        } else if let Some(call) = block.get("toolUse") {
            let mut rest = Map::new();
            // A length stop can cut off the last call's input.
            if incomplete.is_some() && index + 1 == blocks.len() {
                rest.insert("status".into(), "incomplete".into());
            }
            items.push(Item::FunctionCall {
                call_id: call["toolUseId"].as_str().unwrap_or_default().into(),
                name: call["name"].as_str().unwrap_or_default().into(),
                arguments: call["input"].to_string(),
                rest,
            });
        }
    }
    let output: Vec<Value> = items
        .iter()
        .map(|item| serde_json::to_value(item).expect("items are serializable"))
        .collect();
    let usage = &reply["usage"];
    let count = |key: &str| usage[key].as_u64().unwrap_or(0);
    let cached = count("cacheReadInputTokens");
    let status = if incomplete.is_some() {
        "incomplete"
    } else {
        "completed"
    };
    let mut response = json!({
        "status": status,
        "output": output,
        "usage": {
            // Responses counts cached input as input; Converse counts it apart.
            "input_tokens": count("inputTokens") + cached + count("cacheWriteInputTokens"),
            "input_tokens_details": {"cached_tokens": cached},
            "output_tokens": count("outputTokens"),
            "output_tokens_details": {"reasoning_tokens": 0},
        },
        "provider_usage": usage,
        "stop_reason": stop,
    });
    if let Some(reason) = incomplete {
        response["incomplete_details"] = json!({"reason": reason});
    }
    Ok((items, response, status))
}

#[cfg(test)]
#[path = "../tests/unit/converse.rs"]
mod tests;
