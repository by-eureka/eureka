//! Research tools for mathematical planning. None can modify a proof project.
use crate::{
    responses::{Completion, Content, Item},
    tools::{Tool, definition},
    trace::Trace,
};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{num::NonZeroU32, sync::Arc};
use tokio_util::sync::CancellationToken;

mod experiment;
mod library;
mod papers;
mod peer;
pub use experiment::Experiments;
pub use library::Library;
pub use papers::{PaperSearch, PaperSession};
pub use peer::{Observation, PeerLimits, Peers};

/// Local capabilities shared within a planning session. Passing this to a
/// peer or a Lean planner never grants another delegation or network access.
#[derive(Default, Clone)]
pub struct LeanTools {
    pub library: Option<Library>,
    pub experiments: Option<Arc<Experiments>>,
}

#[derive(Default, Clone)]
pub struct Research {
    pub lean: LeanTools,
    pub papers: Option<Arc<PaperSession>>,
    pub web_search: Option<WebSearch>,
    pub peers: Option<Arc<Peers>>,
}

impl From<LeanTools> for Research {
    fn from(lean: LeanTools) -> Self {
        Self {
            lean,
            ..Self::default()
        }
    }
}

impl Research {
    pub(super) fn offer(&self, tools: &mut Vec<Value>) {
        if let Some(library) = &self.lean.library {
            tools.push(definition(&library.spec()));
        }
        if let Some(papers) = &self.papers {
            papers.offer(tools);
        }
        if let Some(spec) = self.lean.experiments.as_ref().and_then(|lean| lean.spec()) {
            tools.push(definition(&spec));
        }
        if let Some(spec) = self.peers.as_ref().and_then(|peers| peers.spec()) {
            tools.push(definition(&spec));
        }
    }

    pub(super) async fn call(
        &self,
        name: &str,
        args: Value,
        stop: &CancellationToken,
    ) -> Result<String> {
        if let ("search_library", Some(library)) = (name, &self.lean.library) {
            return library.search(args).await;
        }
        if let ("search_papers" | "fetch_paper", Some(papers)) = (name, &self.papers) {
            return tokio::select! {
                biased;
                _ = stop.cancelled() => bail!("paper lookup cancelled"),
                reply = papers.call(name, args) => reply,
            };
        }
        if let ("lean_experiment", Some(lean)) = (name, &self.lean.experiments) {
            return lean.run(args, stop).await;
        }
        if let ("ask_peer", Some(peers)) = (name, &self.peers) {
            return peers.ask(args, self.lean.clone(), stop).await;
        }
        bail!("unknown tool `{name}`")
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WebSearch {
    pub max_calls: NonZeroU32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_domains: Option<Vec<String>>,
}

impl WebSearch {
    pub fn validate(&self) -> Result<()> {
        if let Some(domains) = &self.allowed_domains {
            ensure!(
                (1..=100).contains(&domains.len()),
                "supply 1 to 100 allowed domains"
            );
            for domain in domains {
                ensure!(
                    domain.len() <= 253
                        && domain.split('.').all(|label| {
                            (1..=63).contains(&label.len())
                                && !label.starts_with('-')
                                && !label.ends_with('-')
                                && label
                                    .bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                        }),
                    "supply bare domains for web search"
                );
            }
        }
        Ok(())
    }

    pub(super) fn session(&self) -> WebSession {
        let mut tool = json!({"type":"web_search"});
        if let Some(domains) = &self.allowed_domains {
            tool["filters"] = json!({"allowed_domains":domains});
        }
        WebSession {
            tool,
            remaining: self.max_calls.get(),
        }
    }
}

/// The API caps hosted calls per response. Subtract completed turns before
/// granting the next request and keep ordinary function calls available.
pub(super) struct WebSession {
    tool: Value,
    remaining: u32,
}

impl WebSession {
    pub(super) fn configure(&self, body: &mut Value) {
        if self.remaining > 0 {
            body["tools"]
                .as_array_mut()
                .unwrap()
                .push(self.tool.clone());
            body["max_tool_calls"] = self.remaining.into();
            body["include"]
                .as_array_mut()
                .unwrap()
                .push("web_search_call.action.sources".into());
            body["parallel_tool_calls"] = false.into();
        }
    }

    /// Keep public provenance even though this role never captures provider
    /// streams. Some endpoints only include sources in the terminal event.
    pub(super) fn record(&mut self, completion: &Completion, trace: &Trace, id: &str, turn: usize) {
        for item in &completion.items {
            match item {
                Item::WebSearchCall { rest } => {
                    self.remaining = self.remaining.saturating_sub(1);
                    let call = rest.get("id");
                    let action = completion
                        .response
                        .iter()
                        .filter_map(|r| r["output"].as_array())
                        .flatten()
                        .find(|v| {
                            v["type"] == "web_search_call" && call.is_some() && v.get("id") == call
                        })
                        .and_then(|v| v.get("action"))
                        .filter(|a| a.get("sources").is_some())
                        .or_else(|| rest.get("action"));
                    trace.event(id, "web_search", json!({
                        "turn":turn, "call_id":call, "status":rest.get("status"), "action":action
                    }));
                }
                Item::Message { content, .. } => {
                    for part in content {
                        if let Content::OutputText { annotations, .. } = part
                            && !annotations.is_empty()
                        {
                            trace.event(
                                id,
                                "citations",
                                json!({"turn":turn,"annotations":annotations}),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
    }
}
