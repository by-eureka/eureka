//! Model client. The agent keeps a single conversation in Responses items.
//!
//! The event handling is derived from openai/codex `codex-rs/codex-api/src/sse/responses.rs`
//! and `codex-client/src/retry.rs` (Apache-2.0, commit 402f5b6), reduced to what a
//! single-model prover needs: complete output items, usage, errors, idle timeout, retries.
//! Items we do not interpret (reasoning) are kept verbatim so they can be sent back.
//!
//! Only fully received items are kept, and a retry throws away everything from
//! the broken stream, so a half-streamed function call is never run. Servers
//! without `/responses` are reached through [`Wire::Chat`] (see `chat.rs`), and
//! Amazon Bedrock's Converse API through [`Wire::Converse`] (see `converse.rs`).

use crate::budget::{OutputBudget, Reservation};
use anyhow::{Context, Result, anyhow, bail};
use eventsource_stream::Eventsource;
use futures::StreamExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::time::Instant;

mod chat;
mod converse;
mod tokens;
pub use tokens::TokenLog;

/// A model server that crashed needs minutes to load its weights again.
const RECONNECT: Duration = Duration::from_secs(20 * 60);
const RECONNECT_PAUSE: Duration = Duration::from_secs(15);
const FIRST_PROOF_OUTAGE: Duration = Duration::from_secs(6 * 60 * 60);

pub const OPENAI_URL: &str = "https://api.openai.com/v1";

/// Resolve credentials by destination. Only the existing Responses gateway
/// convention may default to the DeepSeek key for an unknown host.
fn provider_key(base_url: &str) -> Result<Option<&'static str>> {
    let url = reqwest::Url::parse(base_url).context("invalid provider URL")?;
    anyhow::ensure!(
        url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "expected a provider base URL without credentials, query or fragment"
    );
    let host = url.host_str().unwrap().trim_end_matches('.');
    let key = match host {
        "api.openai.com" => "OPENAI_API_KEY",
        "api.deepseek.com" => "DEEPSEEK_API_KEY",
        _ if bedrock_host(host) => "AWS_BEARER_TOKEN_BEDROCK",
        _ => return Ok(None),
    };
    anyhow::ensure!(
        url.scheme() == "https" && url.port().is_none(),
        "use the provider's HTTPS endpoint"
    );
    Ok(Some(key))
}

fn bedrock_host(host: &str) -> bool {
    let Some((service, rest)) = host.split_once('.') else {
        return false;
    };
    matches!(
        service,
        "bedrock-runtime" | "bedrock-mantle" | "bedrock-runtime-fips"
    ) && rest.split_once('.').is_some_and(|(region, domain)| {
        !region.is_empty() && matches!(domain, "amazonaws.com" | "api.aws" | "amazonaws.com.cn")
    })
}

/// One item of the conversation, in the Responses API wire format.
/// Fields we don't model are kept in `rest` and sent back unchanged. Reasoning
/// items carry encrypted state the provider needs on the next turn.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Item {
    Message {
        role: String,
        content: Vec<Content>,
        #[serde(flatten)]
        rest: Map<String, Value>,
    },
    FunctionCall {
        call_id: String,
        name: String,
        /// JSON text, as the API sends it.
        arguments: String,
        #[serde(flatten)]
        rest: Map<String, Value>,
    },
    FunctionCallOutput {
        call_id: String,
        output: String,
    },
    /// Executed by the provider. Preserve the action and sources across turns.
    WebSearchCall {
        #[serde(flatten)]
        rest: Map<String, Value>,
    },
    /// Provider reasoning; passed back untouched on later turns.
    Reasoning {
        #[serde(flatten)]
        rest: Map<String, Value>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Content {
    InputText {
        text: String,
    },
    OutputText {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        annotations: Vec<Value>,
    },
}

impl Content {
    fn join(parts: &[Self]) -> String {
        parts
            .iter()
            .map(|part| match part {
                Self::InputText { text } | Self::OutputText { text, .. } => text.as_str(),
            })
            .collect()
    }
}

impl Item {
    fn assistant(text: String) -> Self {
        Self::Message {
            role: "assistant".into(),
            content: vec![Content::OutputText {
                text,
                annotations: vec![],
            }],
            rest: Map::new(),
        }
    }

    pub fn user(text: impl Into<String>) -> Self {
        Item::Message {
            role: "user".into(),
            content: vec![Content::InputText { text: text.into() }],
            rest: Map::new(),
        }
    }

    pub fn output(call_id: impl Into<String>, output: impl Into<String>) -> Self {
        Item::FunctionCallOutput {
            call_id: call_id.into(),
            output: output.into(),
        }
    }

    /// Visible text of an assistant message, if this is one.
    pub fn assistant_text(&self) -> Option<String> {
        match self {
            Item::Message { role, content, .. } if role == "assistant" => {
                Some(Content::join(content))
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Usage {
    /// Includes `cached_input_tokens`.
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    /// Included in `output_tokens`.
    pub reasoning_tokens: u64,
}

impl Usage {
    // Only completed responses report usage, so tokens spent on a stream that
    // failed and was retried are not counted.
    pub fn add(&mut self, other: &Usage) {
        self.input_tokens += other.input_tokens;
        self.cached_input_tokens += other.cached_input_tokens;
        self.output_tokens += other.output_tokens;
        self.reasoning_tokens += other.reasoning_tokens;
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Completion {
    pub items: Vec<Item>,
    pub usage: Usage,
    /// Set when the response stopped early (e.g. `max_output_tokens`); the
    /// items received so far are still valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incomplete: Option<String>,
    /// Keep the provider's terminal response intact for datasets. Some servers
    /// put logprobs here but omit them from output_item.done. This is not replayed
    /// into the conversation; `items` is the history used by the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<Value>,
}

impl Completion {
    /// Keep the agent, accounting, cache and dataset consumers on one response shape.
    /// Missing usage stays missing so a budget reservation cannot be refunded as zero.
    fn translated(
        items: Vec<Item>,
        usage: Value,
        provider_usage: &Value,
        stop: &str,
        incomplete: Option<&str>,
        logprobs: Vec<Value>,
    ) -> Result<Attempt> {
        let mut ids = std::collections::HashSet::new();
        for item in &items {
            if let Item::FunctionCall { call_id, name, .. } = item {
                anyhow::ensure!(
                    !call_id.is_empty() && !name.is_empty() && ids.insert(call_id),
                    "missing or duplicate tool call identifiers"
                );
            }
        }
        let status = if incomplete.is_some() {
            "incomplete"
        } else {
            "completed"
        };
        let mut response = serde_json::json!({
            "status": status, "output": items, "usage": usage,
            "provider_usage": provider_usage, "stop_reason": stop,
        });
        if let Some(reason) = incomplete {
            response["incomplete_details"] = serde_json::json!({"reason": reason});
        }
        if !logprobs.is_empty()
            && let Some(i) = items
                .iter()
                .position(|item| matches!(item, Item::Message { .. }))
        {
            response["output"][i]["content"][0]["logprobs"] = Value::Array(logprobs);
        }
        Self::from_stream(items, Some(response), status)
    }

    fn from_stream(items: Vec<Item>, response: Option<Value>, status: &str) -> Result<Attempt> {
        let usage = response
            .as_ref()
            .and_then(|r| r.get("usage"))
            .map(parse_usage)
            .unwrap_or_default();
        Self {
            items,
            usage,
            response,
            incomplete: None,
        }
        .resolve(status)
    }

    fn resolve(mut self, event_status: &str) -> Result<Attempt> {
        let response = self.response.as_ref().unwrap_or(&Value::Null);
        let status = if event_status == "completed" {
            response["status"].as_str().unwrap_or(event_status)
        } else {
            event_status
        };
        match status {
            "completed" => {}
            "incomplete" => {
                let reason = response
                    .pointer("/incomplete_details/reason")
                    .and_then(Value::as_str)
                    .or(self.incomplete.as_deref())
                    .unwrap_or("unknown");
                if reason == "content_filter" {
                    bail!("incomplete response: {reason}");
                }
                self.incomplete = Some(reason.to_owned());
            }
            "failed" => {
                let error = &response["error"];
                if context_length_exceeded(error) {
                    return Err(ContextLengthExceeded::rejected(error.to_string()).into());
                }
                return Ok(Attempt::Retry(
                    error["message"]
                        .as_str()
                        .unwrap_or("response.failed")
                        .to_owned(),
                ));
            }
            other => {
                return Ok(Attempt::Retry(format!(
                    "unexpected terminal response status: {other}"
                )));
            }
        }
        // Compatible gateways may omit the item status. An explicitly unfinished call
        // can contain valid JSON arguments and still be unsafe to execute or replay.
        self.items.retain(|item| match item {
            Item::FunctionCall { rest, .. } => rest.get("status").is_none_or(|s| s == "completed"),
            _ => true,
        });
        Ok(Attempt::Done(self))
    }

    pub(crate) fn for_replay(self) -> Option<Self> {
        let status = if self.incomplete.is_some() {
            "incomplete"
        } else {
            "completed"
        };
        match self.resolve(status).ok()? {
            Attempt::Done(completion) => Some(completion),
            Attempt::Retry(_) | Attempt::NoReply(_) | Attempt::NotSent(_) => None,
        }
    }

    /// Check after saving the response, before executing any tools. The Responses
    /// API exposes output-text logprobs; reasoning/tool-token coverage is not implied.
    pub fn require_logprobs(&self) -> Result<()> {
        let mut found = false;
        for part in self
            .response
            .iter()
            .filter_map(|r| r.get("output").and_then(Value::as_array))
            .flatten()
            .filter_map(|i| i.get("content").and_then(Value::as_array))
            .flatten()
            .filter(|p| p.get("type").and_then(Value::as_str) == Some("output_text"))
        {
            if part
                .get("text")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
            {
                continue;
            }
            let scores = part.get("logprobs").and_then(Value::as_array);
            anyhow::ensure!(
                scores.is_some_and(|s| !s.is_empty()
                    && s.iter()
                        .all(|t| t.get("logprob").and_then(Value::as_f64).is_some())),
                "logprobs requested but missing or invalid for output text; use --logprobs=false only to explicitly allow unscored output"
            );
            found = true;
        }
        anyhow::ensure!(
            found,
            "logprobs requested but no scored output text was returned (reasoning/tool-only responses may not expose logprobs); use --logprobs=false only to explicitly allow unscored output"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Request<'a> {
    pub model: &'a str,
    pub stream: bool,
    pub instructions: &'a str,
    pub input: &'a [Item],
    pub tools: &'a [Value],
    pub tool_choice: &'static str,
    pub parallel_tool_calls: bool,
    pub reasoning: Reasoning<'a>,
    pub store: bool,
    pub include: &'static [&'static str],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_cache_key: Option<&'a str>,
    pub max_output_tokens: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Reasoning<'a> {
    pub effort: &'a str,
}

/// The provider API that carries the conversation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum Wire {
    /// `POST /responses`, the OpenAI Responses API.
    #[default]
    Responses,
    /// `POST /chat/completions`, for servers without the Responses API.
    Chat,
    /// `POST /model/{model}/converse`, Amazon Bedrock's Converse API.
    Converse,
}

impl Wire {
    pub fn bearer_key(self, base_url: &str) -> Result<String> {
        self.bearer_key_with(base_url, |name| std::env::var(name).ok())
    }

    fn bearer_key_with(
        self,
        base_url: &str,
        lookup: impl FnOnce(&str) -> Option<String>,
    ) -> Result<String> {
        let variable = match provider_key(base_url)? {
            Some(key) if self != Self::Converse || key == "AWS_BEARER_TOKEN_BEDROCK" => key,
            None if self == Self::Responses => "DEEPSEEK_API_KEY",
            _ => bail!("use --api-key-file or --no-bearer-auth for a custom model gateway"),
        };
        lookup(variable)
            .filter(|value| !value.trim().is_empty())
            .with_context(|| {
                let keys = if variable == "AWS_BEARER_TOKEN_BEDROCK" {
                    variable
                } else {
                    "DEEPSEEK_API_KEY or OPENAI_API_KEY"
                };
                format!("missing {variable}. Please set {keys} for the respective provider, provide --api-key-file or pass --no-bearer-auth for a gateway")
            })
    }

    fn limit_path(self) -> &'static str {
        match self {
            Self::Responses => "/max_output_tokens",
            Self::Chat => "/max_tokens",
            Self::Converse => "/inferenceConfig/maxTokens",
        }
    }

    fn path(self, model: &str) -> String {
        match self {
            Wire::Responses => "responses".into(),
            Wire::Chat => "chat/completions".into(),
            Wire::Converse => converse::path(model),
        }
    }
}

/// A rotating file is the only source of its key. Failure to read it must
/// never silently switch accounts or send a stale key.
#[derive(Clone)]
pub enum Auth {
    None,
    Bearer(String),
    KeyFile(PathBuf),
}

#[derive(Clone)]
pub struct ModelConfig {
    pub wire: Wire,
    pub base_url: String,
    pub auth: Auth,
    pub model: String,
    pub effort: String,
    pub max_output_tokens: u32,
    pub logprobs: bool,
    pub idle_timeout: Duration,
    pub max_attempts: u32,
}

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    pub config: ModelConfig,
    pub budget: Option<OutputBudget>,
    pub tokens: Option<TokenLog>,
    extra_headers: HeaderMap,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum StreamEvent {
    #[serde(rename = "response.output_item.done")]
    Item { item: Option<Value> },
    #[serde(rename = "response.completed")]
    Completed { response: Option<Value> },
    #[serde(rename = "response.incomplete")]
    Incomplete { response: Option<Value> },
    #[serde(rename = "response.failed")]
    Failed { response: Option<Value> },
    #[serde(rename = "error")]
    Error {
        #[serde(flatten)]
        fields: Value,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug)]
enum Attempt {
    Done(Completion),
    Retry(String),
    /// The connection broke before any reply. The provider may have the request.
    NoReply(String),
    /// Connecting failed before the provider could receive this request.
    NotSent(String),
}

/// Once dispatched, a missing usage report or a broken stream keeps the
/// reservation. A failed connection cannot have generated any tokens.
fn reported_tokens(result: &Result<Attempt>) -> Option<u64> {
    match result {
        Ok(Attempt::Done(c)) => c.response.as_ref()?["usage"]["output_tokens"].as_u64(),
        Ok(Attempt::Retry(_) | Attempt::NoReply(_)) => None,
        Ok(Attempt::NotSent(_)) => Some(0),
        Err(error) => error.downcast_ref::<ContextLengthExceeded>()?.generated,
    }
}

/// Retrying the same body cannot fix this. The agent must compact its history.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct ContextLengthExceeded {
    message: String,
    generated: Option<u64>,
}

impl ContextLengthExceeded {
    fn rejected(message: String) -> Self {
        Self {
            message,
            generated: Some(0),
        }
    }
}

fn stream_error(error: &Value) -> anyhow::Error {
    if context_length_exceeded(error) {
        return ContextLengthExceeded::rejected(error.to_string()).into();
    }
    anyhow!("{}", error["message"].as_str().unwrap_or("error event"))
}

// vLLM-based servers, including Amazon Bedrock's OpenAI-compatible endpoint,
// report the limit only in the message, sometimes inside a stream error event.
fn context_length_exceeded(error: &Value) -> bool {
    error["code"].as_str() == Some("context_length_exceeded")
        || error["message"].as_str().is_some_and(|s| {
            s.contains("maximum context length")
                || s.contains("longer than the model's context length")
        })
}

impl Client {
    pub fn new(config: ModelConfig) -> Result<Self> {
        Self::new_with_headers(config, HeaderMap::new())
    }

    pub fn new_with_headers(config: ModelConfig, extra_headers: HeaderMap) -> Result<Self> {
        provider_key(&config.base_url)?;
        anyhow::ensure!(
            config.wire != Wire::Converse || !config.logprobs,
            "Bedrock Converse does not provide logprobs. Pass --logprobs=false"
        );
        anyhow::ensure!(
            matches!(config.auth, Auth::None)
                || !extra_headers.contains_key(reqwest::header::AUTHORIZATION),
            "pass --no-bearer-auth to supply an explicit Authorization header"
        );
        // A failed connection after a redirect would look like an unsent
        // request even though the first server received the prompt. Keep
        // the prompt and all gateway headers on the configured endpoint.
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(30))
            // Also bound silent waits for headers and HTTP error bodies. Each
            // successful read resets this timer; it is not a total deadline.
            .read_timeout(config.idle_timeout)
            .build()?;
        Ok(Self {
            http,
            config,
            budget: None,
            tokens: None,
            extra_headers,
        })
    }

    fn url(&self) -> String {
        format!(
            "{}/{}",
            self.config.base_url.trim_end_matches('/'),
            self.config.wire.path(&self.config.model)
        )
    }

    fn request(&self, body: &Value) -> Result<reqwest::Request> {
        let request = self
            .http
            .post(self.url())
            .headers(self.extra_headers.clone())
            .json(body);
        let request = match &self.config.auth {
            Auth::None => request,
            Auth::Bearer(key) => request.bearer_auth(key),
            Auth::KeyFile(path) => request.bearer_auth(read_key(path)?),
        };
        // A malformed local key must fail before retrying or spending a reservation.
        request.build().context("build model request")
    }

    /// Build the request body for `input` with the given tools. Public so the
    /// agent can key its response cache on the exact bytes sent.
    pub fn body(
        &self,
        instructions: &str,
        input: &[Item],
        tools: &[Value],
        cache_key: Option<&str>,
    ) -> Value {
        match self.config.wire {
            Wire::Chat => return chat::body(&self.config, instructions, input, tools),
            Wire::Converse => return converse::body(&self.config, instructions, input, tools),
            Wire::Responses => {}
        }
        // With store=false we resend the whole history each turn, so we ask for
        // the encrypted reasoning to include in it. The model may return several
        // tool calls at once, but agent.rs runs them one at a time.
        let mut body = serde_json::to_value(Request {
            model: &self.config.model,
            stream: true,
            instructions,
            input,
            tools,
            tool_choice: "auto",
            parallel_tool_calls: true,
            reasoning: Reasoning {
                effort: &self.config.effort,
            },
            store: false,
            include: &["reasoning.encrypted_content"],
            prompt_cache_key: cache_key,
            max_output_tokens: self.config.max_output_tokens,
        })
        .expect("request is serializable");
        if self.config.logprobs {
            body["include"]
                .as_array_mut()
                .unwrap()
                .push("message.output_text.logprobs".into());
            // Zero alternatives still requests the probability of the emitted token.
            body["top_logprobs"] = 0.into();
        }
        body
    }

    /// The body for a handoff summary: a short answer and no new tool calls. The
    /// tool definitions stay for the calls already in the history.
    pub(crate) fn summary_body(
        &self,
        instructions: &str,
        input: &[Item],
        tools: &[Value],
        cache_key: Option<&str>,
    ) -> Value {
        let mut body = self.body(instructions, input, tools, cache_key);
        *body
            .pointer_mut(self.config.wire.limit_path())
            .expect("request has an output limit") = self.config.max_output_tokens.min(8192).into();
        // Converse has no "none" tool choice. A summary never executes calls.
        if let Some(choice) = body.get_mut("tool_choice") {
            *choice = "none".into();
        }
        body
    }

    /// Keep existing Responses caches valid. Converse carries the model in the URL.
    pub(crate) fn cache_endpoint(&self) -> Cow<'_, str> {
        match self.config.wire {
            Wire::Responses => Cow::Borrowed(&self.config.base_url),
            _ => Cow::Owned(self.url()),
        }
    }

    /// Keep provider field names out of the shared token ledger. Only the
    /// last request against a small balance needs a copy of the body.
    async fn reserve(&self, body: &mut Cow<'_, Value>) -> Result<Option<Reservation<'_>>> {
        let Some(budget) = &self.budget else {
            return Ok(None);
        };
        let path = self.config.wire.limit_path();
        let maximum = body
            .pointer(path)
            .and_then(Value::as_u64)
            .context("missing output cap")?;
        let permit = budget.reserve(maximum).await?;
        if permit.tokens < maximum {
            *body.to_mut().pointer_mut(path).unwrap() = permit.tokens.into();
        }
        Ok(Some(permit))
    }

    async fn request_slot(&self) -> Option<tokio::sync::SemaphorePermit<'_>> {
        Some(self.tokens.as_ref()?.acquire().await)
    }

    /// One completion, with retries on 429/5xx/transport errors.
    pub async fn complete(
        &self,
        body: &Value,
        trace: &crate::trace::Trace,
        id: &str,
        capture: Option<&crate::trace::Trace>,
    ) -> Result<Completion> {
        let mut last = String::new();
        let mut lost = false;
        let mut attempt = 0;
        let mut failures = 0;
        let mut retry_until = None;
        while failures < self.config.max_attempts {
            let ready = async {
                if lost {
                    self.wait_for_server(id, &last).await;
                }
                if attempt > 0 {
                    tokio::time::sleep(backoff(attempt, retry_until.is_some())).await;
                }
                self.request_slot().await
            };
            // Bound retries without cancelling a healthy stream after recovery.
            let _slot = match retry_until {
                None => ready.await,
                Some(end) => match tokio::time::timeout_at(end, ready).await {
                    Ok(slot) if Instant::now() < end => slot,
                    _ => bail!("First Proof outage window elapsed: {last}"),
                },
            };
            let mut request = Cow::Borrowed(body);
            let permit = self.reserve(&mut request).await?;
            // Look up a rotated credential after waiting for a reservation.
            let http = match self.request(&request) {
                Ok(http) => http,
                Err(error) => {
                    if let Some(permit) = permit {
                        permit.settle(0)?;
                    }
                    return Err(error);
                }
            };
            trace.event(id, "request_start", serde_json::json!({"try": attempt + 1}));
            capture_event(
                capture,
                id,
                "request",
                serde_json::json!({"try": attempt + 1, "body": request}),
            )?;
            // Long reasoning can stream for more than 30 minutes. Let the
            // output-token limit bound it; only silence should time out here.
            // agent.rs can still cancel the request when the run is stopped.
            let mut call = self
                .tokens
                .as_ref()
                .map(|log| log.begin(&self.config, &trace.path, id, attempt + 1))
                .transpose()?;
            let response = self
                .once(http, &request, capture, id, attempt + 1, call.as_mut())
                .await;
            let outage = call.as_ref().is_some_and(tokens::Call::primary_unavailable);
            if let Some(call) = call {
                call.finish(&response);
            }
            if let Some(permit) = permit
                && let Some(tokens) = reported_tokens(&response)
            {
                permit.settle(tokens)?;
            }
            trace.event(id, "request_end", serde_json::json!({"try": attempt + 1, "error": response.as_ref().err().map(|e| format!("{e:#}"))}));
            let response = response?;
            lost = matches!(response, Attempt::NoReply(_) | Attempt::NotSent(_));
            match response {
                Attempt::Done(c) => return Ok(c),
                Attempt::Retry(reason) | Attempt::NoReply(reason) | Attempt::NotSent(reason) => {
                    trace.event(
                        id,
                        "request_retry",
                        serde_json::json!({"try": attempt + 1, "reason": reason}),
                    );
                    last = reason;
                    attempt += 1;
                    if outage {
                        retry_until.get_or_insert_with(|| Instant::now() + FIRST_PROOF_OUTAGE);
                    } else {
                        failures += 1;
                    }
                }
            }
        }
        bail!("model request failed after {attempt} attempts: {last}")
    }

    /// Wait until the server answers anything at all. This sends no prompt and no
    /// credentials, so an outage costs neither retries nor output tokens.
    async fn wait_for_server(&self, id: &str, reason: &str) {
        let url = format!("{}/models", self.config.base_url.trim_end_matches('/'));
        let since = Instant::now();
        let mut told = false;
        loop {
            let probe = self.http.get(&url).timeout(Duration::from_secs(30));
            let slot = self.request_slot().await;
            let reachable = probe.send().await.is_ok();
            drop(slot);
            if reachable || since.elapsed() >= RECONNECT {
                return;
            }
            if !told {
                eprintln!(
                    "{id}: no answer from the model server, waiting up to 20 minutes: {reason}"
                );
                told = true;
            }
            tokio::time::sleep(RECONNECT_PAUSE).await;
        }
    }

    async fn once(
        &self,
        request: reqwest::Request,
        body: &Value,
        capture: Option<&crate::trace::Trace>,
        id: &str,
        attempt: u32,
        mut call: Option<&mut tokens::Call<'_>>,
    ) -> Result<Attempt> {
        let response = match self.http.execute(request).await {
            Ok(r) => r,
            Err(e) if e.is_connect() => return Ok(Attempt::NotSent(format!("connect: {e}"))),
            Err(e) => return Ok(Attempt::NoReply(format!("transport: {e}"))),
        };
        let status = response.status();
        if let Some(call) = call.as_deref_mut() {
            call.http = Some(status.as_u16());
        }
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            if let Some(call) = call
                && let Ok(reply) = serde_json::from_str::<Value>(&text)
            {
                call.usage.clone_from(&reply["usage"]);
            }
            capture_event(
                capture,
                id,
                "http_error",
                serde_json::json!({"try": attempt, "status": status.as_u16(), "body": text}),
            )?;
            // Bedrock also reports a model timeout (408) and a model error (424).
            if status.as_u16() == 429
                || status.is_server_error()
                || (self.config.wire == Wire::Converse && matches!(status.as_u16(), 408 | 424))
            {
                return Ok(Attempt::Retry(format!("HTTP {status}: {text}")));
            }
            if status.as_u16() == 400
                && serde_json::from_str::<Value>(&text).is_ok_and(|body| {
                    context_length_exceeded(&body["error"])
                        // Some SGLang and vLLM Chat servers return the error itself.
                        || (self.config.wire == Wire::Chat && context_length_exceeded(&body))
                        || (self.config.wire == Wire::Converse
                            && converse::context_length_exceeded(&body))
                })
            {
                return Err(
                    ContextLengthExceeded::rejected(format!("HTTP {status}: {text}")).into(),
                );
            }
            // Bad credentials/configuration remain fatal; never hide an arbitrary 400.
            bail!("HTTP {status}: {text}");
        }

        if self.config.wire == Wire::Converse {
            let bytes = match response.bytes().await {
                Ok(bytes) => bytes,
                Err(e) => return Ok(Attempt::Retry(format!("reply: {e}"))),
            };
            capture_event(
                capture,
                id,
                "reply",
                serde_json::json!({"try": attempt, "data": String::from_utf8_lossy(&bytes)}),
            )?;
            let Ok(reply) = serde_json::from_slice::<Value>(&bytes) else {
                return Ok(Attempt::Retry("the reply is not JSON".into()));
            };
            return converse::completion(&reply);
        }
        self.stream(response, body, capture, id, attempt, call)
            .await
    }

    async fn stream(
        &self,
        response: reqwest::Response,
        body: &Value,
        capture: Option<&crate::trace::Trace>,
        id: &str,
        attempt: u32,
        mut call: Option<&mut tokens::Call<'_>>,
    ) -> Result<Attempt> {
        let mut events = response.bytes_stream().eventsource();
        let mut items = Vec::new();
        let mut chat = chat::Stream::new(body);
        let mut failure: Option<String> = None;
        loop {
            let next = tokio::time::timeout(self.config.idle_timeout, events.next()).await;
            let event = match next {
                Err(_) => return Ok(Attempt::Retry("idle timeout waiting for SSE".into())),
                Ok(None) if self.config.wire == Wire::Chat => return chat.finish(),
                Ok(None) => {
                    return Ok(Attempt::Retry(failure.unwrap_or_else(|| {
                        "stream closed before response.completed".into()
                    })));
                }
                Ok(Some(Err(e))) => return Ok(Attempt::Retry(format!("stream: {e}"))),
                Ok(Some(Ok(event))) => event,
            };
            // Save before interpreting. This retains reasoning deltas, logprobs,
            // unknown fields and partial output even if the stream is interrupted.
            // No authorization headers are written. Each retry has its own try ID.
            capture_event(
                capture,
                id,
                "sse",
                serde_json::json!({"try": attempt, "data": event.data}),
            )?;
            if self.config.wire == Wire::Chat {
                if event.data.trim() == "[DONE]" {
                    return chat.finish();
                }
                if let Err(error) = chat.push_logged(&event.data, call.as_deref_mut()) {
                    if error.is::<ContextLengthExceeded>() {
                        return Err(error);
                    }
                    return Ok(Attempt::Retry(error.to_string()));
                }
                continue;
            }
            let event: StreamEvent = match serde_json::from_str(&event.data) {
                Ok(e) => e,
                Err(_) => continue,
            };
            match event {
                StreamEvent::Item { item } => {
                    if let Some(item) = item.and_then(|v| serde_json::from_value::<Item>(v).ok()) {
                        items.push(item);
                    }
                }
                StreamEvent::Completed { response } => {
                    return Completion::from_stream(items, response, "completed");
                }
                StreamEvent::Incomplete { response } => {
                    return Completion::from_stream(items, response, "incomplete");
                }
                StreamEvent::Failed { response } => {
                    return Completion::from_stream(items, response, "failed");
                }
                StreamEvent::Error { fields } => {
                    let error = fields
                        .get("error")
                        .filter(|e| e.is_object())
                        .unwrap_or(&fields);
                    let error = stream_error(error);
                    if error.is::<ContextLengthExceeded>() {
                        return Err(error);
                    }
                    failure = Some(error.to_string());
                }
                StreamEvent::Other => {}
            }
        }
    }
}

/// Resolve repeatable `HEADER=ENV_VAR` specifications into sensitive HTTP headers.
/// The environment-variable name may appear in argv/configuration; the secret value does not.
pub fn headers_from_env(specs: &[String]) -> Result<HeaderMap> {
    headers_from_env_with(specs, |name| std::env::var(name).ok())
}

fn headers_from_env_with<F>(specs: &[String], mut lookup: F) -> Result<HeaderMap>
where
    F: FnMut(&str) -> Option<String>,
{
    let mut headers = HeaderMap::new();
    for spec in specs {
        let (raw_name, env_name) = spec
            .split_once('=')
            .context("expected --header-env HEADER=ENV_VAR")?;
        let name = HeaderName::from_bytes(raw_name.trim().as_bytes())
            .context("invalid HTTP header name in --header-env")?;
        let env_name = env_name.trim();
        anyhow::ensure!(
            !env_name.is_empty()
                && env_name.bytes().enumerate().all(|(i, c)| {
                    c == b'_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit())
                }),
            "expected an environment variable name for header `{name}`"
        );
        let secret = lookup(env_name)
            .filter(|value| !value.is_empty())
            .with_context(|| {
                format!("environment variable `{env_name}` for header `{name}` is missing or empty")
            })?;
        let mut value = HeaderValue::from_bytes(secret.as_bytes()).with_context(|| {
            format!("invalid HTTP header value in `{env_name}` for header `{name}`")
        })?;
        value.set_sensitive(true);
        anyhow::ensure!(
            headers.insert(name.clone(), value).is_none(),
            "duplicate provider header `{name}` in --header-env"
        );
    }
    Ok(headers)
}

fn capture_event(
    capture: Option<&crate::trace::Trace>,
    id: &str,
    kind: &str,
    fields: Value,
) -> Result<()> {
    if let Some(capture) = capture {
        capture.event(id, kind, fields);
        capture.check()?; // Stop on a full disk instead of silently losing the rollout.
    }
    Ok(())
}

// Missing counters read as zero; some compatible servers leave out the breakdowns.
fn parse_usage(usage: &Value) -> Usage {
    let get = |p: &str| usage.pointer(p).and_then(Value::as_u64).unwrap_or(0);
    Usage {
        input_tokens: get("/input_tokens"),
        cached_input_tokens: get("/input_tokens_details/cached_tokens"),
        output_tokens: get("/output_tokens"),
        reasoning_tokens: get("/output_tokens_details/reasoning_tokens"),
    }
}

/// 2s, 4s, 8s, ... capped at 30s, plus jitter.
fn backoff(attempt: u32, outage: bool) -> Duration {
    use std::hash::{BuildHasher, RandomState};
    let base = 1000u64.saturating_mul(1u64 << attempt.min(5));
    let jitter = if outage {
        // Different containers often have identical process IDs.
        RandomState::new().hash_one(attempt) % base.min(15_000)
    } else {
        (std::process::id() as u64 ^ attempt as u64) % 200
    };
    Duration::from_millis(base.min(30_000) + jitter)
}

/// The API key in `path`, without surrounding whitespace.
pub(crate) fn read_key(path: &Path) -> Result<String> {
    let key = std::fs::read_to_string(path)
        .with_context(|| format!("read the API key from {}", path.display()))?;
    anyhow::ensure!(
        !key.trim().is_empty(),
        "{} holds no API key",
        path.display()
    );
    Ok(key.trim().to_owned())
}

/// Convenience for callers that need a hard error from a tool-argument string.
pub fn parse_arguments(arguments: &str) -> Result<Value> {
    if arguments.trim().is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    serde_json::from_str(arguments)
        .with_context(|| format!("tool arguments are not valid JSON: {arguments}"))
        .and_then(|v: Value| {
            if v.is_object() {
                Ok(v)
            } else {
                Err(anyhow!("tool arguments must be a JSON object"))
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_provider_never_falls_back_to_another_providers_key() {
        let expected = !std::env::var("OPENAI_API_KEY")
            .unwrap_or_default()
            .is_empty();
        assert_eq!(Wire::Responses.bearer_key(OPENAI_URL).is_ok(), expected);
        for (url, expected) in [
            ("https://api.deepseek.com", "DEEPSEEK_API_KEY"),
            (OPENAI_URL, "OPENAI_API_KEY"),
            ("https://API.OpenAI.com.:443/v1", "OPENAI_API_KEY"),
            ("https://api.openai.com.example.org/v1", "DEEPSEEK_API_KEY"),
            ("http://localhost:8000", "DEEPSEEK_API_KEY"),
        ] {
            assert_eq!(
                Wire::Responses
                    .bearer_key_with(url, |key| Some(key.into()))
                    .unwrap(),
                expected
            );
            for absent in [None, Some(String::new())] {
                let error = Wire::Responses
                    .bearer_key_with(url, |key| {
                        assert_eq!(key, expected);
                        absent
                    })
                    .unwrap_err();
                assert!(error.to_string().contains(expected));
            }
        }
        for url in [
            "invalid",
            "http://api.deepseek.com",
            "https://api.openai.com:9999",
        ] {
            assert!(Wire::Responses.bearer_key(url).is_err());
        }
    }

    #[test]
    fn only_bedrock_endpoints_select_the_aws_key() -> Result<()> {
        let lookup = |name: &str| Some(name.to_owned());
        for (wire, url) in [
            (
                Wire::Converse,
                "https://bedrock-runtime.us-west-2.amazonaws.com",
            ),
            (
                Wire::Chat,
                "https://bedrock-runtime.us-west-2.amazonaws.com/openai/v1",
            ),
            (Wire::Chat, "https://bedrock-mantle.us-east-1.api.aws/v1"),
        ] {
            assert_eq!(
                wire.bearer_key_with(url, lookup)?,
                "AWS_BEARER_TOKEN_BEDROCK"
            );
            let missing = wire.bearer_key_with(url, |_| None).unwrap_err().to_string();
            assert!(missing.contains("AWS_BEARER_TOKEN_BEDROCK"));
            assert!(!missing.contains("DEEPSEEK"));
        }
        for url in [
            "https://bedrock-runtime.us-west-2.amazonaws.com.example.org",
            "https://bedrock-runtime.us-west-2",
            "http://bedrock-runtime.us-west-2.amazonaws.com",
            "https://bedrock-runtime.us-west-2.amazonaws.com@other.example",
            "https://bedrock-runtime.us-west-2.amazonaws.com?test=1",
            "https://localhost:8443",
            OPENAI_URL,
        ] {
            assert!(Wire::Converse.bearer_key_with(url, lookup).is_err());
        }
        Ok(())
    }

    #[test]
    fn only_context_errors_trigger_compaction() {
        assert!(context_length_exceeded(
            &serde_json::json!({"code":"context_length_exceeded"})
        ));
        assert!(context_length_exceeded(&serde_json::json!({
            "code":400, "param":"input_tokens", "message":"This model's maximum context length is 1048576 tokens."
        })));
        assert!(context_length_exceeded(&serde_json::json!({
            "code":"validation_error", "param":null,
            "message":"ErrorEvent { error: APIError { message: \"This model's maximum context length is 202752 tokens.\" } }"
        })));
        for error in [
            serde_json::json!({"code":400,"param":"model","message":"unknown model"}),
            serde_json::json!({"param":"input_tokens","message":"invalid input"}),
            Value::Null,
        ] {
            assert!(!context_length_exceeded(&error));
        }
    }

    #[test]
    fn items_round_trip_and_keep_unknown_fields() {
        let json = serde_json::json!({
            "type": "reasoning", "id": "r1", "status": "completed",
            "content": [{"type": "reasoning_text", "text": "think"}],
            "encrypted_content": "abc"
        });
        let item: Item = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(serde_json::to_value(&item).unwrap(), json);

        let call = serde_json::json!({
            "type": "function_call", "id": "f1", "status": "completed",
            "call_id": "call_1", "name": "lean_goals", "arguments": "{\"line\": 3}"
        });
        let item: Item = serde_json::from_value(call.clone()).unwrap();
        assert_eq!(serde_json::to_value(&item).unwrap(), call);
        assert_eq!(item.assistant_text(), None);
    }

    #[test]
    fn assistant_text_joins_chunks_and_excludes_user_messages() {
        assert_eq!(Item::user("Check the theorem.").assistant_text(), None);
        let item: Item = serde_json::from_value(serde_json::json!({
            "type": "message",
            "role": "assistant",
            "content": [
                {"type":"output_text","text":"Proof"},
                {"type":"output_text","text":" complete."}
            ]
        }))
        .unwrap();
        assert_eq!(item.assistant_text().as_deref(), Some("Proof complete."));
    }

    #[test]
    fn usage_parses_cache_fields() {
        let u = parse_usage(&serde_json::json!({
            "input_tokens": 343, "input_tokens_details": {"cached_tokens": 128},
            "output_tokens": 112, "output_tokens_details": {"reasoning_tokens": 22}
        }));
        assert_eq!(u.cached_input_tokens, 128);
        assert_eq!(u.reasoning_tokens, 22);
    }

    #[test]
    fn requested_logprobs_must_be_present_and_numeric() {
        let mut c = Completion {
            items: vec![],
            usage: Usage::default(),
            incomplete: None,
            response: None,
        };
        assert!(c.require_logprobs().is_err());
        for scores in [
            serde_json::json!(null),
            serde_json::json!([]),
            serde_json::json!([{"logprob":null}]),
        ] {
            c.response = Some(
                serde_json::json!({"output":[{"content":[{"type":"output_text","text":"hello","logprobs":scores}]}]}),
            );
            assert!(c.require_logprobs().is_err());
        }
        c.response = Some(serde_json::json!({"output":[{"content":[
            {"type":"output_text","text":""},
            {"type":"output_text","text":"hello","logprobs":[{"token":"hello","logprob":-0.2}]}
        ]}]}));
        assert!(c.require_logprobs().is_ok());
    }

    #[test]
    fn gateway_header_config_uses_the_current_process_environment() {
        let value = std::env::var("PATH").unwrap();
        let headers = headers_from_env(&["X-Test-Path=PATH".into()]).unwrap();
        assert_eq!(headers["x-test-path"].as_bytes(), value.as_bytes());
        assert!(headers["x-test-path"].is_sensitive());
    }

    #[test]
    fn header_env_resolves_without_exposing_secret_in_spec() {
        let specs = vec![" X-Tapis-Token = TAPIS_TOKEN_2 ".to_owned()];
        let headers = headers_from_env_with(&specs, |name| {
            assert_eq!(name, "TAPIS_TOKEN_2");
            Some("secret-token".to_owned())
        })
        .unwrap();
        assert_eq!(headers.get("X-Tapis-Token").unwrap(), "secret-token");
        assert!(headers.get("X-Tapis-Token").unwrap().is_sensitive());
    }

    #[test]
    fn header_env_rejects_bad_specs_missing_env_and_duplicates() {
        assert!(headers_from_env_with(&["X-Test=MISSING".to_owned()], |_| None).is_err());
        assert!(
            headers_from_env_with(&["X-Test=A".to_owned(), "X-Test=B".to_owned()], |_| Some(
                "x".to_owned()
            ))
            .is_err()
        );
        let mut names = Vec::new();
        let mut lookup = |name: &str| {
            names.push(name.to_owned());
            Some("fixture".into())
        };
        assert!(headers_from_env_with(&["bad".into()], &mut lookup).is_err());
        for value in ["", "1TOKEN", "PRIVATE-KEY"] {
            let error =
                headers_from_env_with(&[format!("X-Test={value}")], &mut lookup).unwrap_err();
            assert!(
                error.to_string().contains("environment variable name"),
                "{error:#}"
            );
        }
        headers_from_env_with(&["X-Test=VALID_KEY".into()], lookup).unwrap();
        assert_eq!(names, ["VALID_KEY"]);
        let error = headers_from_env_with(&["X-Test=TEST_TOKEN".to_owned()], |_| {
            Some("private\0placeholder".into())
        })
        .unwrap_err();
        let detail = format!("{error:#}");
        assert!(
            detail.contains("`TEST_TOKEN` for header `x-test`"),
            "{detail}"
        );
        assert!(!detail.contains("placeholder"), "{detail}");
    }

    #[test]
    fn a_key_file_is_read_again_for_every_request() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("key");
        let client = Client::new(ModelConfig {
            auth: Auth::KeyFile(file.clone()),
            ..crate::model_fixture::config(Wire::Chat)
        })
        .unwrap();
        let sent = || client.request(&Value::Null).unwrap().headers()["authorization"].clone();
        assert!(client.request(&Value::Null).is_err());
        std::fs::write(&file, "first").unwrap();
        assert_eq!(sent(), "Bearer first");
        std::fs::write(&file, "rotated\n").unwrap();
        assert_eq!(sent(), "Bearer rotated");
        std::fs::write(&file, "secret\ninvalid").unwrap();
        let error = client.request(&Value::Null).unwrap_err();
        assert!(!format!("{error:#}").contains("secret"));
        std::fs::write(&file, " \n").unwrap();
        assert!(
            client
                .request(&Value::Null)
                .unwrap_err()
                .to_string()
                .ends_with("holds no API key")
        );
    }

    #[test]
    fn client_combines_gateway_and_optional_bearer_auth() {
        let mut headers = HeaderMap::new();
        let mut value = HeaderValue::from_static("secret-token");
        value.set_sensitive(true);
        headers.insert(HeaderName::from_static("x-tapis-token"), value);
        let config = ModelConfig {
            auth: Auth::Bearer("unused".into()),
            ..crate::model_fixture::config(Wire::Responses)
        };
        for bearer in [false, true] {
            let mut config = config.clone();
            if !bearer {
                config.auth = Auth::None;
            }
            let client = Client::new_with_headers(config, headers.clone()).unwrap();
            let request = client.request(&Value::Null).unwrap();
            assert_eq!(
                request
                    .headers()
                    .get("authorization")
                    .map(|v| v.to_str().unwrap()),
                bearer.then_some("Bearer unused")
            );
            assert_eq!(
                request.headers().get("x-tapis-token").unwrap(),
                "secret-token"
            );
        }
        headers.insert(
            reqwest::header::AUTHORIZATION,
            HeaderValue::from_static("Token fixture"),
        );
        let error = Client::new_with_headers(config.clone(), headers.clone())
            .err()
            .expect("explicit authorization must not be combined with bearer auth");
        assert!(error.to_string().contains("--no-bearer-auth"), "{error:#}");
        let explicit = Client::new_with_headers(
            ModelConfig {
                auth: Auth::None,
                ..config
            },
            headers,
        )
        .unwrap();
        let request = explicit.request(&Value::Null).unwrap();
        assert_eq!(request.headers()["authorization"], "Token fixture");
    }

    #[test]
    fn arguments_must_be_objects() {
        assert!(parse_arguments("").unwrap().is_object());
        assert!(parse_arguments("[1]").is_err());
        assert!(parse_arguments("{\"a\":1}").is_ok());
    }
}

#[cfg(test)]
#[path = "../tests/unit/model_stream.rs"]
mod stream_tests;
