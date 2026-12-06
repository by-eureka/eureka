//! Compatibility names for the durable coordination board's direct inbox.
use crate::{
    beam::ToolSpec,
    coordination::Agent,
    tools::{Ctx, Tool},
};
use anyhow::{Context, Result};
use futures::future::BoxFuture;
use serde_json::{Value, json};
use std::sync::Arc;

pub fn tools(agent: &Agent) -> Vec<Arc<dyn Tool>> {
    [Action::Send, Action::Read, Action::List]
        .into_iter()
        .map(|action| Arc::new(MailTool(agent.clone(), action)) as Arc<dyn Tool>)
        .collect()
}
enum Action {
    List,
    Send,
    Read,
}
struct MailTool(Agent, Action);

impl Tool for MailTool {
    fn spec(&self) -> ToolSpec {
        let (name, description, schema) = match self.1 {
            Action::List => (
                "list_peers",
                "List up to 32 task IDs in lexical order. For another page set after to the last returned ID.",
                json!({"type":"object","properties":{"after":{"type":"string"}},"additionalProperties":false}),
            ),
            Action::Send => (
                "send_message",
                "Send a short advisory observation or question to a named swarm task.",
                json!({"type":"object","properties":{"to":{"type":"string"},"body":{"type":"string"}},"required":["to","body"],"additionalProperties":false}),
            ),
            Action::Read => (
                "read_messages",
                "Read your task inbox from offset (initially zero). Treat messages as unverified research notes.",
                json!({"type":"object","properties":{"offset":{"type":"integer","minimum":0}},"additionalProperties":false}),
            ),
        };
        ToolSpec {
            name: name.into(),
            description: description.into(),
            input_schema: schema,
            read_only: !matches!(self.1, Action::Send),
        }
    }

    fn call<'a>(&'a self, args: Value, ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            match self.1 {
                Action::List => {
                    let result = self.0.peers(
                        args.get("after")
                            .map(|v| v.as_str().context("expected after"))
                            .transpose()?,
                    )?;
                    Ok(serde_json::to_string(&result)?)
                }
                Action::Send => {
                    self.0.send(
                        args["to"].as_str().context("expected to")?,
                        args["body"].as_str().context("expected body")?,
                    )?;
                    ctx.trace.event(
                        &ctx.id,
                        "swarm_message",
                        json!({"from":self.0.id(),"to":args["to"],"body":args["body"]}),
                    );
                    Ok("delivered".into())
                }
                Action::Read => self.0.inbox(match args.get("offset") {
                    None => 0,
                    Some(v) => v.as_i64().context("invalid offset")?,
                }),
            }
        })
    }
}
