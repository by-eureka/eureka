//! The worker provider inherits its connection and proof allowance. A direct
//! Responses client has a separate key and never inherits worker headers.
use super::Claim;
use anyhow::{Context, Result, ensure};
use harness::{
    agent::research::{PaperSearch, PeerLimits, WebSearch},
    responses::{Auth, Client, ModelConfig, OPENAI_URL, Wire},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    num::{NonZeroU32, NonZeroUsize},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Provider {
    Worker,
    OpenAI,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::swarm::latex) struct Settings {
    provider: Provider,
    pub(super) model: String,
    effort: String,
    pub(super) max_turns: NonZeroUsize,
    max_output_tokens: NonZeroU32,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_sessions: Option<NonZeroUsize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    questions: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::swarm::latex) library_index: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) lean_experiments: Option<NonZeroU32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) outline_review_turns: Option<NonZeroUsize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outline_review_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) peer_questions: Option<PeerLimits>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) deepseek_papers: Option<PaperSearch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) web_search: Option<WebSearch>,
}

impl Settings {
    pub(in crate::swarm::latex) fn read(file: &str) -> Result<Self> {
        let path = Path::new(file);
        let mut settings: Self = serde_json::from_slice(&fs::read(path)?)?;
        ensure!(
            !settings.model.trim().is_empty() && !settings.effort.trim().is_empty(),
            "set planner model and effort"
        );
        if let Some(effort) = &settings.outline_review_effort {
            ensure!(
                settings.outline_review_turns.is_some() && !effort.trim().is_empty(),
                "outline_review_effort requires a nonempty effort and outline_review_turns"
            );
        }
        if let Some(search) = &settings.web_search {
            ensure!(
                matches!(settings.provider, Provider::OpenAI),
                "web_search requires provider openai"
            );
            search.validate()?;
        }
        if let Some(search) = &settings.deepseek_papers {
            ensure!(settings.web_search.is_none(), "choose one search provider");
            search.validate()?;
        }
        if let Some(index) = &mut settings.library_index {
            *index = path
                .parent()
                .context("missing config directory")?
                .join(&*index);
        }
        Ok(settings)
    }

    pub(super) fn requested(&self, name: &str, used: usize) -> bool {
        used < self.max_sessions.map_or(1, NonZeroUsize::get)
            && self
                .questions
                .as_ref()
                .is_none_or(|names| names.iter().any(|q| q == name))
    }

    // Outline review always uses the worker model and connection.
    pub(super) fn review_client(&self, claim: &Claim<'_>) -> Result<Client> {
        let Some(effort) = &self.outline_review_effort else {
            return claim.runtime.model_client();
        };
        let mut options = claim.runtime.clone();
        options.effort.clone_from(effort);
        options.model_client()
    }

    pub(super) fn client(&self, claim: &Claim<'_>) -> Result<Client> {
        match self.provider {
            Provider::Worker => {
                let mut options = claim.runtime.clone();
                options.model.clone_from(&self.model);
                options.effort.clone_from(&self.effort);
                options.max_output_tokens = self.max_output_tokens.get();
                options.logprobs = false;
                options.model_client()
            }
            // Never forward a worker's headers or base URL to this provider.
            Provider::OpenAI => Client::new(ModelConfig {
                base_url: OPENAI_URL.into(),
                wire: Wire::Responses,
                auth: Auth::Bearer(Wire::Responses.bearer_key(OPENAI_URL)?),
                model: self.model.clone(),
                effort: self.effort.clone(),
                max_output_tokens: self.max_output_tokens.get(),
                logprobs: false,
                idle_timeout: Duration::from_secs(3600),
                // A broken stream may have already incurred search charges.
                max_attempts: 1,
            }),
        }
    }
}
