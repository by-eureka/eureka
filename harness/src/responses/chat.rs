//! Translate Chat Completions to the conversation used by Lean workers.
//! A streamed tool call is provisional until the choice finishes.

use super::{Attempt, Completion, Content, Item, ModelConfig};
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub(super) fn body(
    config: &ModelConfig,
    instructions: &str,
    input: &[Item],
    tools: &[Value],
) -> Value {
    let mut body = json!({
        "model": config.model,
        "stream": true,
        "stream_options": {"include_usage": true},
        "messages": messages(&config.model, instructions, input),
        "max_tokens": config.max_output_tokens,
    });
    // SGLang also supports an integer effort budget. Some gateways reject the field.
    if !config.effort.is_empty() {
        body["reasoning_effort"] = match config.effort.parse::<u32>() {
            Ok(budget) => budget.into(),
            Err(_) => config.effort.as_str().into(),
        };
    }
    if !tools.is_empty() {
        body["tools"] = tools.iter().map(|tool| json!({"type": "function", "function": {
            "name": tool["name"], "description": tool["description"], "parameters": tool["parameters"],
        }})).collect();
        body["tool_choice"] = "auto".into();
        body["parallel_tool_calls"] = true.into();
    }
    if config.logprobs {
        body["logprobs"] = true.into();
    }
    body
}

fn messages(model: &str, instructions: &str, input: &[Item]) -> Vec<Value> {
    let mut messages = vec![json!({"role": "system", "content": instructions})];
    let deepseek = model
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| part.eq_ignore_ascii_case("deepseek"));
    let mut reasoning = None;
    for (i, item) in input.iter().enumerate() {
        match item {
            // Some DeepSeek servers stream the tool continuation under
            // `reasoning`. The same turn can have text before the calls.
            Item::Reasoning { rest } => {
                let calls = matches!(
                    &input[i + 1..],
                    [Item::FunctionCall { .. }, ..]
                        | [Item::Message { .. }, Item::FunctionCall { .. }, ..]
                );
                reasoning = rest
                    .get("reasoning_content")
                    .or_else(|| rest.get("reasoning").filter(|_| deepseek && calls));
                continue;
            }
            Item::Message { role, content, .. } => {
                messages.push(json!({"role": role, "content": Content::join(content)}));
            }
            Item::FunctionCall {
                call_id,
                name,
                arguments,
                ..
            } => {
                let call = json!({"id": call_id, "type": "function",
                    "function": {"name": name, "arguments": replayable(arguments)}});
                // Text and parallel calls from one turn form a single message.
                let last = messages.last_mut().unwrap();
                if last["role"] == "assistant" && reasoning.is_none() {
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
            Item::WebSearchCall { .. } => continue,
        }
        if let Some(text) = reasoning.take() {
            let message = messages.last_mut().unwrap();
            if message["role"] == "assistant" {
                message["reasoning_content"] = text.clone();
            }
        }
    }
    messages
}

// A rejected tool call (e.g. an unescaped LaTeX backslash) must not make every
// subsequent request fail. Preserve the offending text inside valid JSON.
fn replayable(arguments: &str) -> String {
    if arguments.trim().is_empty() {
        "{}".into()
    } else if serde_json::from_str::<Value>(arguments).is_ok() {
        arguments.into()
    } else {
        json!({"invalid_arguments": arguments}).to_string()
    }
}

#[derive(Deserialize)]
struct Chunk<'a> {
    #[serde(borrow)]
    model: Option<std::borrow::Cow<'a, str>>,
    #[serde(default)]
    choices: Vec<Choice>,
    usage: Option<Value>,
    error: Option<Value>,
}

#[derive(Deserialize)]
struct Choice {
    #[serde(default)]
    index: u32,
    delta: Delta,
    finish_reason: Option<String>,
    #[serde(default)]
    logprobs: Value,
}

impl Choice {
    /// Whether this adds nothing to a choice that ended for the reason FINISH.
    fn repeats(&self, finish: &Option<String>) -> bool {
        let empty = |text: &Option<String>| text.as_deref().unwrap_or_default().is_empty();
        self.index == 0
            && (self.finish_reason.is_none() || self.finish_reason == *finish)
            && empty(&self.delta.content)
            && empty(&self.delta.reasoning)
            && empty(&self.delta.reasoning_content)
            && self.delta.tool_calls.as_ref().is_none_or(Vec::is_empty)
    }
}

#[derive(Deserialize)]
struct Delta {
    content: Option<String>,
    reasoning: Option<String>,
    reasoning_content: Option<String>,
    tool_calls: Option<Vec<CallDelta>>,
}

#[derive(Deserialize)]
struct CallDelta {
    index: Option<usize>,
    id: Option<String>,
    function: Function,
}

#[derive(Deserialize)]
struct Function {
    name: Option<String>,
    arguments: Option<String>,
}

#[derive(Default)]
struct Call {
    id: String,
    name: String,
    arguments: String,
}

#[derive(Default)]
pub(super) struct Stream {
    /// The offered functions, to recover a call the server returned as text.
    tools: Vec<Value>,
    text: String,
    reasoning: String,
    reasoning_content: Option<String>,
    calls: Vec<Call>,
    logprobs: Vec<Value>,
    finish: Option<String>,
    usage: Value,
}

impl Stream {
    pub(super) fn new(body: &Value) -> Self {
        let tools = body["tools"].as_array().into_iter().flatten();
        Self {
            tools: tools.map(|tool| tool["function"].clone()).collect(),
            ..Self::default()
        }
    }

    #[cfg(test)]
    fn push(&mut self, data: &str) -> Result<()> {
        self.push_logged(data, None)
    }

    pub(super) fn push_logged(
        &mut self,
        data: &str,
        call: Option<&mut super::tokens::Call<'_>>,
    ) -> Result<()> {
        let chunk: Chunk = serde_json::from_str(data)?;
        if let Some(call) = call {
            if call.served_model.is_none() {
                call.served_model = chunk.model.map(|model| model.into_owned());
            }
            if let Some(usage) = &chunk.usage {
                call.usage.clone_from(usage);
            }
        }
        if let Some(error) = chunk.error {
            return Err(super::stream_error(&error));
        }
        if let Some(usage) = chunk.usage {
            self.usage = usage;
        }
        // A final usage-only chunk has no choices. Combining two candidate
        // completions could splice unrelated tool calls into a single action.
        ensure!(chunk.choices.len() <= 1, "multiple chat choices");
        for choice in chunk.choices {
            // OpenRouter repeats the finished choice, empty, next to the usage.
            if self.finish.is_some() && choice.repeats(&self.finish) {
                continue;
            }
            ensure!(
                choice.index == 0 && self.finish.is_none(),
                "unexpected chat choice"
            );
            let delta = choice.delta;
            if let Some(text) = delta.content {
                self.text.push_str(&text);
            }
            if let Some(text) = delta.reasoning {
                self.reasoning.push_str(&text);
            }
            if let Some(text) = delta.reasoning_content {
                self.reasoning_content
                    .get_or_insert_default()
                    .push_str(&text);
            }
            for call in delta.tool_calls.unwrap_or_default() {
                self.call(call)?;
            }
            if let Some(scores) = choice.logprobs["content"].as_array() {
                self.logprobs.extend_from_slice(scores);
            }
            self.finish = choice.finish_reason;
        }
        Ok(())
    }

    fn call(&mut self, delta: CallDelta) -> Result<()> {
        let index = match delta.index {
            Some(index) => index,
            None if delta.id.is_some() || delta.function.name.is_some() => self.calls.len(),
            None => {
                ensure!(self.calls.len() == 1, "ambiguous unindexed tool call");
                0
            }
        };
        ensure!(
            index <= self.calls.len(),
            "tool call index {index} skips a call"
        );
        if index == self.calls.len() {
            self.calls.push(Call::default());
        }
        let call = &mut self.calls[index];
        // Some servers repeat identifiers. A changed identifier is ambiguous.
        if let Some(id) = delta.id {
            ensure!(call.id.is_empty() || call.id == id, "tool call ID changed");
            call.id = id;
        }
        if let Some(name) = delta.function.name {
            ensure!(
                call.name.is_empty() || call.name == name,
                "tool name changed"
            );
            call.name = name;
        }
        if let Some(args) = delta.function.arguments {
            call.arguments.push_str(&args);
        }
        Ok(())
    }

    pub(super) fn finish(mut self) -> Result<Attempt> {
        if self.finish.as_deref() == Some("stop")
            && self.calls.is_empty()
            && let Some(call) = written_call(&self.text, &self.tools)
        {
            self.text.clear();
            self.calls.push(call);
            self.finish = Some("tool_calls".into());
        }
        let stop = self.finish.as_deref().unwrap_or_default();
        let incomplete = match stop {
            "stop" if self.calls.is_empty() => None,
            "tool_calls" if !self.calls.is_empty() => None,
            "length" => Some("max_output_tokens"),
            "content_filter" => Some("content_filter"),
            _ => {
                return Ok(Attempt::Retry(format!(
                    "missing or invalid chat finish reason: {stop}"
                )));
            }
        };
        let mut items = Vec::new();
        let mut rest = Map::new();
        if let Some(text) = self.reasoning_content {
            rest.insert("reasoning_content".into(), text.into());
        }
        if !self.reasoning.is_empty() {
            rest.insert("reasoning".into(), self.reasoning.into());
        }
        if !rest.is_empty() {
            items.push(Item::Reasoning { rest });
        }
        if !self.text.is_empty() {
            items.push(Item::assistant(self.text));
        }
        // Parallel calls can be interleaved. A length stop confirms none of them.
        if incomplete.is_none() {
            for call in self.calls {
                items.push(Item::FunctionCall {
                    call_id: call.id,
                    name: call.name,
                    arguments: call.arguments,
                    rest: Map::new(),
                });
            }
        }
        let usage = &self.usage;
        let cached = usage["prompt_tokens_details"]["cached_tokens"]
            .as_u64()
            .or_else(|| usage["prompt_cache_hit_tokens"].as_u64());
        let normalized = json!({
            "input_tokens": usage["prompt_tokens"],
            "input_tokens_details": {"cached_tokens": cached},
            "output_tokens": usage["completion_tokens"],
            "output_tokens_details": {"reasoning_tokens": usage["completion_tokens_details"]["reasoning_tokens"]},
        });
        Completion::translated(items, normalized, usage, stop, incomplete, self.logprobs)
    }
}

/// A server can miss the model's tool-call markup and return the call as
/// text, either wrapped in <tool_calls> or as the bare arguments. Recover a
/// message that is exactly one call to an offered function. Anything else,
/// including prose around a call, stays text.
fn written_call(text: &str, tools: &[Value]) -> Option<Call> {
    let text = text.trim();
    let (wrapped, json) = match text.strip_prefix("<tool_calls>") {
        Some(rest) => (true, rest.trim_end().trim_end_matches("</tool_calls>")),
        None => (false, text),
    };
    let value: Value = serde_json::from_str(json).ok()?;
    let object = value.as_object()?;
    let named = object.len() == 2 && value["arguments"].is_object();
    let tool = if let Some(name) = object.get("name").and_then(Value::as_str)
        && named
    {
        tools.iter().find(|tool| tool["name"] == name)?
    } else if let [tool] = tools
        && !wrapped
        && fits(object, &tool["parameters"])
    {
        tool
    } else {
        return None;
    };
    let arguments = if named { &value["arguments"] } else { &value };
    Some(Call {
        id: "text-call".into(),
        name: tool["name"].as_str()?.into(),
        arguments: arguments.to_string(),
    })
}

/// Bare arguments must use only the declared fields and include the required ones.
fn fits(arguments: &Map<String, Value>, schema: &Value) -> bool {
    let Some(fields) = schema["properties"].as_object() else {
        return false;
    };
    let mut required = schema["required"].as_array().into_iter().flatten();
    arguments.keys().all(|key| fields.contains_key(key))
        && required.all(|key| key.as_str().is_some_and(|key| arguments.contains_key(key)))
}

#[cfg(test)]
#[path = "../../tests/unit/chat.rs"]
mod tests;
