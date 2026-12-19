//! Background reading for the strategist. The only outbound requests are
//! DeepSeek's standalone Search and Fetch. The model supplies topics and
//! paper IDs, never credentials, endpoints or URLs.
use crate::{
    responses::read_key,
    tools::{definition, spec, truncate},
};
use anyhow::{Context, Result, bail, ensure};
use reqwest::{
    Client, Url,
    header::{AUTHORIZATION, HeaderMap, HeaderValue},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    num::NonZeroU32,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PaperSearch {
    max_calls: NonZeroU32,
    before_year: u16,
}

impl PaperSearch {
    fn authorization(&self) -> Result<HeaderValue> {
        ensure!(
            (2008..=2100).contains(&self.before_year),
            "invalid paper cutoff"
        );
        let path = std::env::var_os("DEEPSEEK_SEARCH_KEY_FILE")
            .context("set DEEPSEEK_SEARCH_KEY_FILE for standalone Search and Fetch")?;
        let key = read_key(Path::new(&path))?;
        let mut header = HeaderValue::from_str(&format!("Bearer {key}"))?;
        header.set_sensitive(true);
        Ok(header)
    }

    /// Fail before launching a batch if configured search has no key.
    pub fn validate(&self) -> Result<()> {
        self.authorization().map(drop)
    }

    pub fn session(self) -> Result<Arc<PaperSession>> {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, self.authorization()?);
        let client = Client::builder()
            .default_headers(headers)
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(45))
            .build()?;
        Ok(Arc::new(PaperSession {
            client,
            before_year: self.before_year,
            remaining: AtomicU32::new(self.max_calls.get()),
        }))
    }
}

pub struct PaperSession {
    client: Client,
    before_year: u16,
    remaining: AtomicU32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Topic {
    query: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Paper {
    id: String,
    #[serde(default)]
    abstract_only: bool,
}

impl PaperSession {
    pub(super) fn offer(&self, tools: &mut Vec<Value>) {
        if self.remaining.load(Ordering::Relaxed) == 0 {
            return;
        }
        tools.push(definition(&spec(
            "search_papers",
            &format!(
                "Search arXiv before {} for background mathematics. Give a short topic, \
                without search operators, the problem text or benchmark names.",
                self.before_year
            ),
            json!({"type":"object","additionalProperties":false,"required":["query"],
                "properties":{"query":{"type":"string","minLength":1,"maxLength":200}}}),
            true,
        )));
        tools.push(definition(&spec(
            "fetch_paper",
            "Read an untrusted excerpt of the first version of an arXiv paper by numeric ID. \
             Set abstract_only for the abstract if HTML is unavailable. Cite the source.",
            json!({"type":"object","additionalProperties":false,"required":["id"],
                "properties":{"id":{"type":"string"},"abstract_only":{"type":"boolean"}}}),
            true,
        )));
    }

    pub(super) async fn call(&self, name: &str, args: Value) -> Result<String> {
        let result = match name {
            "search_papers" => {
                let Topic { query } = serde_json::from_value(args)?;
                let query = query.trim();
                ensure!(
                    (1..=200).contains(&query.chars().count())
                        && !query.contains([':', '/', '@'])
                        && !query.contains(char::is_control)
                        && !mentions_benchmark(query),
                    "use a short background topic"
                );
                let body = json!({"query":format!("{query} site:arxiv.org before:{}", self.before_year),
                    "count":8, "need_content":false});
                let reply = self
                    .post("https://api.deepseek.com/v1/tools/search", body)
                    .await?;
                titles(&reply, self.before_year)?
            }
            "fetch_paper" => {
                let paper: Paper = serde_json::from_value(args)?;
                ensure!(
                    valid_id(&paper.id, self.before_year),
                    "expected an eligible arXiv ID"
                );
                let page = if paper.abstract_only { "abs" } else { "html" };
                let url = format!("https://arxiv.org/{page}/{}v1", paper.id);
                let reply = self
                    .post(
                        "https://api.deepseek.com/v1/tools/fetch",
                        json!({"url":url}),
                    )
                    .await?;
                let text = reply["content"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .context("no paper text available")?;
                ensure!(
                    !mentions_benchmark(text)
                        && !reply["title"].as_str().is_some_and(mentions_benchmark),
                    "excluded paper"
                );
                json!({"url":url,"excerpt":truncate(text.to_owned())})
            }
            _ => bail!("unknown paper tool"),
        };
        Ok(
            json!({"untrusted":result,"calls_left":self.remaining.load(Ordering::Relaxed)})
                .to_string(),
        )
    }

    async fn post(&self, endpoint: &'static str, body: Value) -> Result<Value> {
        // Failed or interrupted requests may still be billed.
        #[allow(deprecated)] // Rust 1.91
        self.remaining
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .map_err(|_| anyhow::anyhow!("no paper calls left"))?;
        let mut reply = self
            .client
            .post(endpoint)
            .json(&body)
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("paper service unavailable"))?;
        ensure!(
            reply.status().is_success(),
            "paper service returned HTTP {}",
            reply.status().as_u16()
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = reply
            .chunk()
            .await
            .map_err(|_| anyhow::anyhow!("interrupted paper response"))?
        {
            ensure!(
                bytes.len() + chunk.len() <= 2 * 1024 * 1024,
                "paper response too large"
            );
            bytes.extend_from_slice(&chunk);
        }
        Ok(serde_json::from_slice(&bytes)?)
    }
}

fn mentions_benchmark(text: &str) -> bool {
    let letters: String = text
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    letters.contains("firstproof") || letters.contains("1stproof")
}

// Search dates can describe a revision, the crawl or an unrelated citation.
// Modern arXiv IDs encode the original submission month. Always fetch v1.
fn valid_id(id: &str, before_year: u16) -> bool {
    let Some((month, number)) = id.split_once('.') else {
        return false;
    };
    let Ok(date) = month.parse::<u16>() else {
        return false;
    };
    month.len() == 4
        && month.bytes().all(|c| c.is_ascii_digit())
        && date >= 704
        && (1..=12).contains(&(date % 100))
        && 2000 + date / 100 < before_year
        && number.len() == if date < 1501 { 4 } else { 5 }
        && number.bytes().all(|c| c.is_ascii_digit())
}

fn paper_id(url: &str, before_year: u16) -> Option<String> {
    let url = Url::parse(url).ok()?;
    let host = url.host_str()?;
    if !matches!(url.scheme(), "https" | "http")
        || (host != "arxiv.org" && !host.ends_with(".arxiv.org"))
    {
        return None;
    }
    let mut segments = url.path_segments()?;
    if !matches!(segments.next()?, "abs" | "html" | "pdf") {
        return None;
    }
    let file = segments.next()?;
    let stem = file.strip_suffix(".pdf").unwrap_or(file);
    let id = match stem.split_once('v') {
        Some((id, version)) if version.parse::<NonZeroU32>().is_ok() => id,
        _ => stem,
    };
    (segments.next().is_none() && valid_id(id, before_year)).then(|| id.to_owned())
}

fn titles(reply: &Value, before_year: u16) -> Result<Value> {
    let mut seen = HashSet::new();
    let mut papers = Vec::new();
    for hit in reply["results"]
        .as_array()
        .context("missing paper results")?
        .iter()
        .take(8)
    {
        // Some results append a matched paragraph after the title.
        if let Some(title) = hit["title"].as_str().and_then(|s| s.split(" - ").next())
            && !title.is_empty()
            && title.len() <= 512
            && !mentions_benchmark(title)
            && let Some(id) = hit["url"].as_str().and_then(|s| paper_id(s, before_year))
            && seen.insert(id.clone())
        {
            papers.push(json!({"id":id,"title":title}));
        }
    }
    Ok(json!(papers))
}
