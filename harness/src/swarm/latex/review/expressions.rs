//! A reviewer can inspect a kernel term without acquiring a workspace or
//! learning anything outside the detector's blind packet.
use anyhow::{Context, Result, ensure};
use harness::{
    agent::{Reference, Report},
    beam::ToolSpec,
};
use serde::Deserialize;
use serde_json::{Value, json};

pub(super) struct Reading<'a> {
    pub form: &'a dyn Report,
    pub packet: Option<&'a Value>,
}

impl Report for Reading<'_> {
    fn description(&self) -> &str {
        self.form.description()
    }

    fn schema(&self) -> Value {
        self.form.schema()
    }

    fn accept(&self, args: Value) -> Result<String> {
        self.form.accept(args)
    }

    fn reference(&self) -> Option<&dyn Reference> {
        self.packet.map(|_| self as &dyn Reference)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    declaration: String,
    field: String,
    #[serde(default)]
    start_byte: usize,
    find: Option<String>,
}

impl Reference for Reading<'_> {
    fn spec(&self) -> ToolSpec {
        let names: Vec<_> = self
            .packet
            .and_then(|p| p["declarations"].as_array())
            .into_iter()
            .flatten()
            .map(|d| &d["name"])
            .collect();
        ToolSpec {
            name: "read_expression".into(),
            description: "Inspect an exact Lean kernel expression. Use the declaration name and \
                a field from compact (type, definition or a constructor name). Optionally find \
                a literal substring at or after start_byte. Omit find to read consecutive pages."
                .into(),
            input_schema: json!({
                "type":"object", "additionalProperties":false,
                "properties":{
                    "declaration":{"type":"string","enum":names},
                    "field":{"type":"string"},
                    "start_byte":{"type":"integer","minimum":0},
                    "find":{"type":"string","minLength":1,"maxLength":512}
                },
                "required":["declaration","field"]
            }),
            read_only: true,
        }
    }

    fn read(&self, args: Value) -> Result<String> {
        let Query {
            declaration,
            field,
            start_byte,
            find,
        } = serde_json::from_value(args)?;
        let term = self.packet.context("no packet")?["declarations"]
            .as_array()
            .context("missing declarations")?
            .iter()
            .find(|d| d["name"] == declaration)
            .context("use a declaration name from compact")?[&field]["kernel"]
            .as_str()
            .context("use an expression field from that declaration")?;
        let rest = term
            .get(start_byte..)
            .context("invalid UTF-8 byte offset")?;
        let start = if let Some(needle) = find {
            ensure!(
                (1..=512).contains(&needle.chars().count()),
                "find needs 1–512 characters"
            );
            let offset = rest.find(&needle).context("no match after this offset")?;
            term.ceil_char_boundary(start_byte + offset.saturating_sub(1024))
        } else {
            start_byte
        };
        let end = term.floor_char_boundary((start + 8192).min(term.len()));
        Ok(json!({
            "start_byte":start, "next_byte":(end < term.len()).then_some(end),
            "total_bytes":term.len(), "kernel":&term[start..end]
        })
        .to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::super::Readback;
    use super::*;

    #[test]
    fn exact_pages_are_confined_to_the_blind_declaration() -> Result<()> {
        let term = format!("{}∀ x, x = x", "a".repeat(8191));
        let packet = json!({"declarations":[{"name":"E","E.mk":{"kernel":term}}]});
        let reading = Reading {
            form: &Readback,
            packet: Some(&packet),
        };
        let lookup = reading.reference().unwrap();
        assert_eq!(
            lookup.spec().input_schema["properties"]["declaration"]["enum"],
            json!(["E"])
        );
        let mut args = json!({"declaration":"E","field":"E.mk"});
        let page = |args| -> Result<Value> { Ok(serde_json::from_str(&lookup.read(args)?)?) };
        let first = page(args.clone())?;
        assert_eq!(first["next_byte"], 8191);
        args["start_byte"] = first["next_byte"].clone();
        let last = page(args.clone())?;
        assert_eq!(last["kernel"], "∀ x, x = x");
        assert!(last["next_byte"].is_null());
        args["start_byte"] = 8192.into();
        assert!(page(args.clone()).is_err());
        args["start_byte"] = 0.into();
        args["find"] = "∀".into();
        assert!(
            page(args.clone())?["kernel"]
                .as_str()
                .unwrap()
                .ends_with("∀ x, x = x")
        );
        args["field"] = "source".into();
        assert!(page(args).is_err());
        assert!(Readback.reference().is_none());
        Ok(())
    }
}
