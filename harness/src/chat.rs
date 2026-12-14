//! The OpenAI Chat Completions wire format (`POST /chat/completions`), for
//! providers that do not serve the Responses API, such as most open-weight
//! models on Amazon Bedrock.
//!
//! The conversation stays in Responses items. [`body`] turns them into chat
//! messages, and [`Stream`] folds a streamed chat completion back into items
//! with a Responses-shaped terminal response, so usage, logprobs, captures and
//! the response cache read the same for both wire formats. Reasoning text is
//! kept as a reasoning item for the trace but is not sent back: chat messages
//! have no standard field for it.

use crate::responses::{Content, Item};
use serde_json::{Map, Value, json};

/// The request body for one streamed chat completion.
pub(crate) fn body(
    model: &str,
    effort: &str,
    max_output_tokens: u32,
    logprobs: bool,
    instructions: &str,
    input: &[Item],
    tools: &[Value],
) -> Value {
    let mut body = json!({
        "model": model,
        "stream": true,
        "stream_options": {"include_usage": true},
        "messages": messages(instructions, input),
        "max_tokens": max_output_tokens,
    });
    if let Some(effort) = reasoning_effort(effort) {
        body["reasoning_effort"] = effort;
    }
    // Some servers reject an empty tool list.
    if !tools.is_empty() {
        body["tools"] = tools.iter().map(tool).collect();
        body["tool_choice"] = "auto".into();
        body["parallel_tool_calls"] = true.into();
    }
    if logprobs {
        body["logprobs"] = true.into();
    }
    body
}

/// Servers differ: OpenAI-style APIs take a level such as `high`, and SGLang
/// serves some open-weight models with an integer budget such as `60`, so a
/// number is sent as a number. An empty effort sends no field, for servers that
/// reject it. Servers that ignore the field need nothing.
fn reasoning_effort(effort: &str) -> Option<Value> {
    if effort.is_empty() {
        None
    } else if let Ok(number) = effort.parse::<u32>() {
        Some(number.into())
    } else {
        Some(effort.into())
    }
}

fn tool(definition: &Value) -> Value {
    json!({"type": "function", "function": {
        "name": definition["name"],
        "description": definition["description"],
        "parameters": definition["parameters"],
    }})
}

fn messages(instructions: &str, input: &[Item]) -> Vec<Value> {
    let mut messages = vec![json!({"role": "system", "content": instructions})];
    for item in input {
        match item {
            Item::Message { role, content, .. } => {
                let text: String = content
                    .iter()
                    .map(|part| match part {
                        Content::InputText { text } | Content::OutputText { text } => text.as_str(),
                    })
                    .collect();
                messages.push(json!({"role": role, "content": text}));
            }
            Item::FunctionCall {
                call_id,
                name,
                arguments,
                ..
            } => {
                let call = json!({"id": call_id, "type": "function",
                                  "function": {"name": name, "arguments": replayable(arguments)}});
                // Text and calls from one turn form a single assistant message.
                let last = messages.last_mut().expect("the system message is first");
                if last["role"] == "assistant" {
                    match last["tool_calls"].as_array_mut() {
                        Some(calls) => calls.push(call),
                        None => last["tool_calls"] = json!([call]),
                    }
                } else {
                    messages
                        .push(json!({"role": "assistant", "content": null, "tool_calls": [call]}));
                }
            }
            Item::FunctionCallOutput { call_id, output } => {
                messages.push(json!({"role": "tool", "tool_call_id": call_id, "content": output}));
            }
            Item::Reasoning { .. } => {}
        }
    }
    messages
}

/// Tool-call arguments as a server will parse them. A model can write invalid
/// JSON, such as an unescaped LaTeX backslash, and some servers then reject every
/// later request. The tool has already refused the call, so the text is kept
/// inside valid JSON for the model to read.
fn replayable(arguments: &str) -> String {
    if arguments.trim().is_empty() {
        "{}".into()
    } else if serde_json::from_str::<Value>(arguments).is_ok() {
        arguments.into()
    } else {
        json!({"invalid_arguments": arguments}).to_string()
    }
}

/// What one server-sent event means for the stream.
#[derive(Debug, PartialEq)]
pub(crate) enum Step {
    Continue,
    /// The server sent `[DONE]`.
    Done,
    /// An error object, to report like a Responses `error` event.
    Error(Value),
}

#[derive(Default)]
struct Call {
    id: String,
    name: String,
    arguments: String,
}

/// A chat completion being streamed.
#[derive(Default)]
pub(crate) struct Stream {
    text: String,
    reasoning: String,
    calls: Vec<Call>,
    logprobs: Vec<Value>,
    finish: Option<String>,
    usage: Option<Value>,
}

impl Stream {
    /// Fold one event's data into the completion.
    pub(crate) fn push(&mut self, data: &str) -> Step {
        if data.trim() == "[DONE]" {
            return Step::Done;
        }
        let Ok(chunk) = serde_json::from_str::<Value>(data) else {
            return Step::Continue;
        };
        if let Some(error) = chunk.get("error") {
            return Step::Error(error.clone());
        }
        if chunk["usage"].is_object() {
            self.usage = Some(chunk["usage"].clone());
        }
        for choice in chunk["choices"].as_array().into_iter().flatten() {
            let delta = &choice["delta"];
            if let Some(text) = delta["content"].as_str() {
                self.text.push_str(text);
            }
            // Servers name the reasoning delta differently.
            for key in ["reasoning", "reasoning_content"] {
                if let Some(text) = delta[key].as_str() {
                    self.reasoning.push_str(text);
                }
            }
            for call in delta["tool_calls"].as_array().into_iter().flatten() {
                if let Err(message) = self.call(call) {
                    return Step::Error(json!({"message": message}));
                }
            }
            self.logprobs.extend(
                choice["logprobs"]["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
            if let Some(reason) = choice["finish_reason"].as_str() {
                self.finish = Some(reason.to_owned());
            }
        }
        Step::Continue
    }

    /// Tool calls stream by index: the first delta names the call, later ones
    /// append argument text.
    fn call(&mut self, delta: &Value) -> Result<(), String> {
        let index = match delta["index"].as_u64() {
            Some(index) => index as usize,
            // Without an index, a delta that names a call starts a new one.
            None if delta["id"].is_string()
                || delta["function"]["name"].is_string()
                || self.calls.is_empty() =>
            {
                self.calls.len()
            }
            None => self.calls.len() - 1,
        };
        if index == self.calls.len() {
            self.calls.push(Call::default());
        }
        let Some(call) = self.calls.get_mut(index) else {
            return Err(format!("tool call index {index} skips a call"));
        };
        let function = &delta["function"];
        // Some servers repeat the id and name on every delta.
        if let (true, Some(id)) = (call.id.is_empty(), delta["id"].as_str()) {
            call.id = id.to_owned();
        }
        if let (true, Some(name)) = (call.name.is_empty(), function["name"].as_str()) {
            call.name = name.to_owned();
        }
        call.arguments
            .push_str(function["arguments"].as_str().unwrap_or_default());
        Ok(())
    }

    /// A stream that closes without `[DONE]` is complete once a choice finished.
    pub(crate) fn finished(&self) -> bool {
        self.finish.is_some()
    }

    /// The items and a Responses-shaped terminal response with its status.
    pub(crate) fn finish(self) -> (Vec<Item>, Value, &'static str) {
        let incomplete = match self.finish.as_deref() {
            Some("length") => Some("max_output_tokens"),
            Some("content_filter") => Some("content_filter"),
            _ => None,
        };
        let mut items = Vec::new();
        if !self.reasoning.is_empty() {
            let mut rest = Map::new();
            rest.insert("summary".into(), json!([]));
            rest.insert(
                "content".into(),
                json!([{"type": "reasoning_text", "text": self.reasoning}]),
            );
            items.push(Item::Reasoning { rest });
        }
        if !self.text.is_empty() {
            items.push(Item::Message {
                role: "assistant".into(),
                content: vec![Content::OutputText { text: self.text }],
                rest: Map::new(),
            });
        }
        let last = self.calls.len().saturating_sub(1);
        for (index, call) in self.calls.into_iter().enumerate() {
            let mut rest = Map::new();
            // A length stop can cut off the last call's arguments.
            if incomplete.is_some() && index == last {
                rest.insert("status".into(), "incomplete".into());
            }
            let call_id = if call.id.is_empty() {
                format!("call_{index}")
            } else {
                call.id
            };
            items.push(Item::FunctionCall {
                call_id,
                name: call.name,
                arguments: call.arguments,
                rest,
            });
        }
        // The terminal response lists every item, with logprobs on the text.
        let output: Vec<Value> = items
            .iter()
            .map(|item| {
                let mut value = serde_json::to_value(item).expect("items are serializable");
                if value["type"] == "message" {
                    value["content"][0]["logprobs"] = Value::Array(self.logprobs.clone());
                }
                value
            })
            .collect();
        let usage = self.usage.unwrap_or_default();
        let count = |pointer: &str| usage.pointer(pointer).and_then(Value::as_u64).unwrap_or(0);
        let mut response = json!({
            "status": if incomplete.is_some() { "incomplete" } else { "completed" },
            "output": output,
            "usage": {
                "input_tokens": count("/prompt_tokens"),
                "input_tokens_details": {"cached_tokens": count("/prompt_tokens_details/cached_tokens")},
                "output_tokens": count("/completion_tokens"),
                "output_tokens_details": {"reasoning_tokens": count("/completion_tokens_details/reasoning_tokens")},
            },
            "provider_usage": usage,
        });
        if let Some(reason) = incomplete {
            response["incomplete_details"] = json!({"reason": reason});
        }
        let status = if incomplete.is_some() {
            "incomplete"
        } else {
            "completed"
        };
        (items, response, status)
    }
}

#[cfg(test)]
#[path = "../tests/unit/chat.rs"]
mod tests;
