//! Search a trusted, prebuilt index. No paths, SQL or Lean expressions
//! supplied by the planner are interpreted by the controller.
use crate::{
    beam::ToolSpec,
    tools::{Ctx, Tool},
};
use anyhow::{Context, Result, ensure};
use futures::future::BoxFuture;
use rusqlite::{Connection, OpenFlags, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Clone, Debug)]
pub struct Library {
    db: Arc<Mutex<Connection>>,
    versions: BTreeMap<String, String>,
}

impl Tool for Library {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "search_library".into(),
            description: "Search Lean declaration names, signature excerpts and module paths. \
                Try two or three terms. When no declaration contains all terms, \
                partial results match only some of them. \
                The results may be from a different version. Confirm in Lean."
                .into(),
            input_schema: json!({"type":"object","required":["query"],"additionalProperties":false,
                "properties":{
                    "query":{"type":"string","maxLength":256},
                    "library":{"type":"string","enum":self.versions.keys().collect::<Vec<_>>()}
                }
            }),
            read_only: true,
        }
    }

    fn call<'a>(&'a self, args: Value, _: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(self.search(args))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    query: String,
    library: Option<String>,
}

impl Library {
    pub fn open(path: PathBuf) -> Result<Self> {
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.execute_batch("PRAGMA trusted_schema = OFF; PRAGMA query_only = ON;")?;
        let versions: BTreeMap<_, _> = db
            .prepare("SELECT name, revision FROM versions")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        ensure!(!versions.is_empty(), "empty library index");
        db.prepare("SELECT location, signature FROM library WHERE library MATCH ?")?;
        Ok(Self {
            db: Arc::new(Mutex::new(db)),
            versions,
        })
    }

    pub fn versions(&self) -> &BTreeMap<String, String> {
        &self.versions
    }

    pub(in crate::agent) async fn search(&self, args: Value) -> Result<String> {
        let Query { query, library } = serde_json::from_value(args)?;
        if let Some(source) = &library {
            ensure!(self.versions.contains_key(source), "unknown library");
        }
        ensure!(query.chars().count() <= 256, "at most 256 characters");
        // Quote literal terms so FTS5 never evaluates model-supplied operators.
        let terms: Vec<_> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .map(|s| format!("\"{s}\""))
            .collect();
        ensure!((1..=12).contains(&terms.len()), "use 1 to 12 search terms");
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let db = db.lock().ok().context("library unavailable")?;
            let mut statement = db.prepare(
                "SELECT location, substr(signature,1,640) FROM library
                 WHERE library MATCH ?1 AND (?2 IS NULL OR instr(location, ?2 || '/') = 1)
                 ORDER BY bm25(library,1.0,2.0,0.5) LIMIT 8",
            )?;
            let mut lookup = |join: &str| {
                statement
                    .query_map(params![terms.join(join), library], |r| {
                        Ok(json!({"location":r.get::<_,String>(0)?, "signature":r.get::<_,String>(1)?}))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()
            };
            let hits = lookup(" ")?;
            let result = if hits.is_empty() && terms.len() > 1 {
                json!({"partial":lookup(" OR ")?})
            } else {
                json!({"matches":hits})
            };
            Ok(serde_json::to_string(&result)?)
        })
        .await?
    }
}
