use super::*;
use std::fs;
use tempfile::tempdir;

fn peer(root: &Path) -> tokio::process::Command {
    let mut command = host_server(Path::new("python3"));
    command
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agent_mcp.py"))
        .arg(root);
    command
}

#[tokio::test]
async fn paginated_beam_and_extra_catalogs_preserve_their_workspace_contracts() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("attempt one");
    fs::create_dir(&root).unwrap();
    let schema = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "properties": {"workspace": {"type": "object"}, "query": {"type": "string"}},
        "required": ["workspace", "query"]
    });
    let catalog = json!({
        "instructions": "Check the current workspace.",
        "pages": {
            "": {"tools": [{"name": "beam_stats", "inputSchema": {"type": "object"}}],
                 "nextCursor": "queries"},
            "queries": {"tools": [{"name": "lookup", "description": "Look up a name",
                "inputSchema": schema, "annotations": {"readOnlyHint": true}}]}
        }
    });
    let catalog_file = dir.path().join("catalog.json");
    fs::write(&catalog_file, catalog.to_string()).unwrap();
    fs::write(
        dir.path().join("replies.json"),
        json!([{
            "name": "lookup", "reply": {"content": [{"type": "text", "text": "found"}]}
        }])
        .to_string(),
    )
    .unwrap();
    let peer = || {
        let mut command = peer(dir.path());
        command.arg(&catalog_file);
        command
    };
    let caller_workspace = json!({"root": "catalog"});
    for workspace in [Some(root.clone()), None] {
        let beam = Beam::connect(peer(), workspace.clone()).await.unwrap();
        assert_eq!(beam.instructions(), "Check the current workspace.");
        let tools = beam.tools();
        let names: Vec<_> = tools.iter().map(|tool| tool.name.as_str()).collect();
        let expected = if workspace.is_some() {
            vec!["lookup"]
        } else {
            vec!["beam_stats", "lookup"]
        };
        assert_eq!(names, expected);
        let lookup = tools.last().unwrap();
        assert_eq!(lookup.description, "Look up a name");
        assert!(lookup.read_only);
        assert!(lookup.input_schema.get("$schema").is_none());
        let (properties, required) = if workspace.is_some() {
            (json!({"query": {"type": "string"}}), json!(["query"]))
        } else {
            (schema["properties"].clone(), schema["required"].clone())
        };
        assert_eq!(lookup.input_schema["properties"], properties);
        assert_eq!(lookup.input_schema["required"], required);
        let invalid = beam
            .call("lookup", &json!(["wrong shape"]))
            .await
            .unwrap_err();
        assert!(
            invalid.to_string().contains("arguments must be an object"),
            "{invalid:#}"
        );
        let args = json!({"workspace": caller_workspace, "query": "Nat.add_zero"});
        assert_eq!(beam.call("lookup", &args).await.unwrap(), "found");
        let log = fs::read_to_string(dir.path().join("mcp.jsonl")).unwrap();
        let sent: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
        let effective = workspace
            .map(|path| json!({"root": path}))
            .unwrap_or_else(|| caller_workspace.clone());
        assert_eq!(
            sent["arguments"],
            json!({"workspace": effective, "query": "Nat.add_zero"})
        );
    }
}

#[tokio::test]
async fn stdio_mcp_preserves_request_errors_tool_errors_and_lean_diagnostics() {
    let dir = tempdir().unwrap();
    let diagnostics = json!({
        "success": false,
        "messages": [{"severity": "error", "text": "unknown constant"}],
    });
    fs::write(
        dir.path().join("replies.json"),
        json!([
            {"name":"lean_check", "match":{"text":"diagnostics"}, "reply":{
                "structuredContent": diagnostics,
                "content": [{"type":"text", "text":"different fallback"}],
            }},
            {"name":"lean_check", "match":{"text":"unavailable"}, "error":{
                "code": -32603, "message":"Lean process unavailable",
            }},
            {"name":"lean_check", "match":{"text":"closed"}, "reply":{
                "isError": true,
                "content": [{"type":"text", "text":"workspace closed"}],
            }},
            {"name":"lean_check", "match":{"text":"mixed"}, "reply":{"content":[
                {"type":"text", "text":"first"},
                {"type":"image", "data":"AA==", "mimeType":"image/png"},
                {"type":"text", "text":"second"},
            ]}},
        ])
        .to_string(),
    )
    .unwrap();
    let beam = Beam::spawn(peer(dir.path()), dir.path()).await.unwrap();
    let output = beam
        .call("lean_check", &json!({"text":"diagnostics"}))
        .await
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&output).unwrap(), diagnostics);
    assert_eq!(
        beam.call("lean_check", &json!({"text":"mixed"}))
            .await
            .unwrap(),
        "firstsecond"
    );
    for (text, operation, detail) in [
        (
            "unavailable",
            "MCP call lean_check",
            "Lean process unavailable",
        ),
        ("closed", "MCP tool lean_check", "workspace closed"),
    ] {
        let error = beam
            .call("lean_check", &json!({"text":text}))
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), operation);
        assert!(format!("{error:#}").contains(detail), "{error:#}");
    }
}

#[test]
fn extra_server_configs_validate_names_and_preserve_separate_arguments() {
    let dir = tempdir().unwrap();
    let config = dir.path().join("extra.json");
    for (document, args) in [
        (json!({"name": "Index_2", "command": "lookup"}), vec![]),
        (
            json!({"name": "Index_2", "command": "lookup", "args": ["--index", "my project"]}),
            vec!["--index", "my project"],
        ),
    ] {
        fs::write(&config, document.to_string()).unwrap();
        let server = ExtraServer::load(&config).unwrap();
        assert_eq!(server.name, "Index_2");
        assert_eq!(server.command, "lookup");
        assert_eq!(server.args, args);
    }
    for (document, message) in [
        (json!({"name": "", "command": "lookup"}), "MCP name"),
        (json!({"name": "my-index", "command": "lookup"}), "MCP name"),
        (
            json!({"name": "index", "command": ""}),
            "MCP command is empty",
        ),
        (
            json!({"name": "index", "command": "lookup", "arg": []}),
            "unknown field",
        ),
    ] {
        fs::write(&config, document.to_string()).unwrap();
        let error = ExtraServer::load(&config)
            .err()
            .expect("invalid config accepted");
        assert!(error.to_string().contains(message), "{error:#}");
    }
}
