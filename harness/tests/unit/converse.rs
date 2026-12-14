use super::*;
use crate::responses::{Client, ModelConfig, Wire};
use crate::trace::Trace;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

fn assistant(text: &str) -> Item {
    Item::Message {
        role: "assistant".into(),
        content: vec![Content::OutputText { text: text.into() }],
        rest: Map::new(),
    }
}

fn call(id: &str, arguments: &str) -> Item {
    Item::FunctionCall {
        call_id: id.into(),
        name: "shell".into(),
        arguments: arguments.into(),
        rest: Map::new(),
    }
}

fn thought(block: Option<Value>) -> Item {
    let mut rest = Map::new();
    if let Some(block) = block {
        rest.insert("converse".into(), block);
    }
    Item::Reasoning { rest }
}

#[test]
fn model_ids_and_arns_are_one_path_segment() {
    assert_eq!(
        path("global.anthropic.claude-opus-5-5"),
        "model/global.anthropic.claude-opus-5-5/converse"
    );
    assert_eq!(
        path("arn:aws:bedrock:us-west-2:1:inference-profile/x%y"),
        "model/arn%3Aaws%3Abedrock%3Aus-west-2%3A1%3Ainference-profile%2Fx%25y/converse"
    );
}

#[test]
fn history_becomes_alternating_converse_messages_with_reasoning_sent_back() {
    let tool = json!({"type": "function", "name": "shell", "description": "Run a command.",
                      "parameters": {"type": "object"}, "strict": false});
    let block = json!({"reasoningContent": {"reasoningText": {"text": "Plan.", "signature": "s"}}});
    let input = [
        Item::user("Prove it."),
        thought(Some(block.clone())),
        thought(None),
        assistant("First a check."),
        call("c1", r#"{"cmd": "ls"}"#),
        call("c2", r"\alpha"),
        call("c3", " "),
        Item::output("c1", "ok"),
        Item::output("c2", ""),
        Item::output("c3", "done"),
        Item::user("Go on."),
        assistant("  "),
    ];
    let body = body(
        "global.anthropic.claude-opus-5-5",
        "high",
        4096,
        "Be careful.",
        &input,
        &[tool],
    );
    assert_eq!(
        body["system"],
        json!([{"text": "Be careful."}, {"cachePoint": {"type": "default"}}])
    );
    assert_eq!(
        body["messages"],
        json!([
            {"role": "user", "content": [{"text": "Prove it."}]},
            {"role": "assistant", "content": [
                block,
                {"text": "First a check."},
                {"toolUse": {"toolUseId": "c1", "name": "shell", "input": {"cmd": "ls"}}},
                {"toolUse": {"toolUseId": "c2", "name": "shell", "input": {"invalid_arguments": r"\alpha"}}},
                {"toolUse": {"toolUseId": "c3", "name": "shell", "input": {}}},
            ]},
            {"role": "user", "content": [
                {"toolResult": {"toolUseId": "c1", "content": [{"text": "ok"}]}},
                {"toolResult": {"toolUseId": "c2", "content": [{"text": "(no output)"}]}},
                {"toolResult": {"toolUseId": "c3", "content": [{"text": "done"}]}},
                {"text": "Go on."},
                {"cachePoint": {"type": "default"}},
            ]},
        ])
    );
    assert_eq!(
        body["toolConfig"],
        json!({"tools": [{"toolSpec": {"name": "shell", "description": "Run a command.",
                                       "inputSchema": {"json": {"type": "object"}}}}]})
    );
    assert_eq!(body["inferenceConfig"], json!({"maxTokens": 4096}));
    assert_eq!(
        body["additionalModelRequestFields"],
        json!({"thinking": {"type": "adaptive", "display": "summarized"},
               "output_config": {"effort": "high"}})
    );
}

#[test]
fn reasoning_settings_and_cache_points_depend_on_the_provider() {
    let input = [Item::user("Prove it.")];
    let gpt = body("global.openai.gpt-6.2-astra", "high", 10, "x", &input, &[]);
    assert_eq!(
        gpt["additionalModelRequestFields"],
        json!({"reasoning": {"effort": "high"}})
    );
    assert_eq!(gpt["system"], json!([{"text": "x"}]));
    assert_eq!(
        gpt["messages"],
        json!([{"role": "user", "content": [{"text": "Prove it."}]}])
    );
    assert!(gpt.get("toolConfig").is_none());
    for (model, effort) in [
        ("zai.glm-5", "high"),
        ("global.anthropic.claude-opus-5-5", "none"),
        ("global.openai.gpt-6.2-sol", ""),
    ] {
        let body = body(model, effort, 10, "x", &input, &[]);
        assert!(
            body.get("additionalModelRequestFields").is_none(),
            "{model}"
        );
    }
    // With no messages there is nothing to mark for the cache.
    let empty = body(
        "global.anthropic.claude-opus-5-5",
        "high",
        10,
        "x",
        &[],
        &[],
    );
    assert_eq!(empty["messages"], json!([]));
}

#[test]
fn replies_become_items_with_a_responses_shaped_terminal_response() {
    let block = json!({"reasoningContent": {"reasoningText": {"text": "Plan.", "signature": "s"}}});
    let reply = json!({
        "output": {"message": {"role": "assistant", "content": [
            block,
            {"text": "Checking."},
            {"toolUse": {"toolUseId": "t1", "name": "shell", "input": {"cmd": "ls"}}},
            {"image": {}},
        ]}},
        "stopReason": "tool_use",
        "usage": {"inputTokens": 5, "outputTokens": 7, "cacheReadInputTokens": 100, "cacheWriteInputTokens": 20},
    });
    let (items, response, status) = completion(&reply).unwrap();
    let mut rest = Map::new();
    rest.insert("summary".into(), json!([]));
    rest.insert(
        "content".into(),
        json!([{"type": "reasoning_text", "text": "Plan."}]),
    );
    rest.insert("converse".into(), block);
    assert_eq!(
        items,
        [
            Item::Reasoning { rest },
            assistant("Checking."),
            call("t1", r#"{"cmd":"ls"}"#),
        ]
    );
    assert_eq!(status, "completed");
    assert_eq!(response["status"], "completed");
    assert_eq!(response["output"].as_array().unwrap().len(), 3);
    assert_eq!(
        response["usage"],
        json!({"input_tokens": 125, "input_tokens_details": {"cached_tokens": 100},
               "output_tokens": 7, "output_tokens_details": {"reasoning_tokens": 0}})
    );
    assert_eq!(response["stop_reason"], "tool_use");
    assert!(response.get("incomplete_details").is_none());

    // A reasoning block without text, as when the provider omits it, is still kept.
    let (items, _, _) = completion(&json!({"output": {"message": {"content": [
        {"reasoningContent": {"redactedContent": "e30="}}]}}, "stopReason": "end_turn"}))
    .unwrap();
    assert!(matches!(&items[..], [Item::Reasoning { rest }] if rest["content"][0]["text"] == ""));
}

#[test]
fn stop_reasons_mark_incomplete_replies_and_full_context_windows() {
    let cut = json!({"output": {"message": {"content": [
        {"toolUse": {"toolUseId": "a", "name": "shell", "input": {}}},
        {"toolUse": {"toolUseId": "b", "name": "shell", "input": {}}}]}},
        "stopReason": "max_tokens"});
    let (items, response, status) = completion(&cut).unwrap();
    let statuses: Vec<_> = items
        .iter()
        .map(|item| match item {
            Item::FunctionCall { rest, .. } => rest.get("status").cloned(),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(statuses, [None, Some(json!("incomplete"))]);
    assert_eq!(
        (status, &response["incomplete_details"]["reason"]),
        ("incomplete", &json!("max_output_tokens"))
    );
    for stop in ["guardrail_intervened", "content_filtered", "refusal"] {
        let (items, response, status) =
            completion(&json!({"stopReason": stop, "output": {}})).unwrap();
        assert!(items.is_empty());
        assert_eq!(
            (status, &response["incomplete_details"]["reason"]),
            ("incomplete", &json!("content_filter"))
        );
    }
    let error = completion(&json!({"stopReason": "model_context_window_exceeded"})).unwrap_err();
    assert!(error.to_string().contains("context window"));
    let (items, response, status) = completion(&json!({})).unwrap();
    assert!(items.is_empty());
    assert_eq!(
        (status, &response["usage"]["input_tokens"]),
        ("completed", &json!(0))
    );
}

#[test]
fn bedrock_validation_messages_name_over_long_inputs() {
    for message in [
        "Input is too long for requested model.",
        "prompt is too long: 1200000 tokens > 1000000 maximum",
        "This model's maximum context length is 200000 tokens.",
    ] {
        assert!(context_length_exceeded(&json!({"message": message})));
    }
    assert!(!context_length_exceeded(
        &json!({"message": "Malformed input request"})
    ));
    assert!(!context_length_exceeded(&json!({})));
}

/// Serve one HTTP reply to a Converse request and return the request body.
async fn serve(
    status: &'static str,
    reply: &'static str,
) -> (String, tokio::task::JoinHandle<Value>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(socket);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        assert_eq!(line, "POST /model/zai.glm-5/converse HTTP/1.1\r\n");
        let mut length = 0;
        loop {
            line.clear();
            reader.read_line(&mut line).await.unwrap();
            if line == "\r\n" {
                break;
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).await.unwrap();
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            reply.len()
        );
        reader.get_mut().write_all(head.as_bytes()).await.unwrap();
        reader.get_mut().write_all(reply.as_bytes()).await.unwrap();
        serde_json::from_slice(&body).unwrap()
    });
    (url, server)
}

fn client(url: String, wire: Wire) -> Client {
    Client::new(ModelConfig {
        wire,
        base_url: url,
        api_key: "fixture".into(),
        api_key_file: None,
        model: "zai.glm-5".into(),
        effort: "high".into(),
        max_output_tokens: 20000,
        logprobs: false,
        idle_timeout: Duration::from_secs(5),
        max_attempts: 1,
    })
    .unwrap()
}

#[tokio::test]
async fn the_client_sends_converse_requests_and_reads_the_replies() {
    const DONE: &str = r#"{"output":{"message":{"role":"assistant","content":[{"text":"Proof."}]}},"stopReason":"end_turn","usage":{"inputTokens":9,"outputTokens":2}}"#;
    let dir = tempfile::tempdir().unwrap();
    let trace = Trace::open(&dir.path().join("trace.jsonl")).unwrap();
    let (url, server) = serve("200 OK", DONE).await;
    let model = client(url, Wire::Converse);
    let body = model.body("Be careful.", &[Item::user("Prove it.")], &[], None);
    let completion = model
        .complete(&body, &trace, "t", Some(&trace))
        .await
        .unwrap();
    assert_eq!(completion.items, [assistant("Proof.")]);
    assert_eq!(
        (
            completion.usage.input_tokens,
            completion.usage.output_tokens
        ),
        (9, 2)
    );
    assert_eq!(
        server.await.unwrap()["messages"][0]["content"][0]["text"],
        "Prove it."
    );

    for (status, reply, expected) in [
        ("200 OK", "not json", "the reply is not JSON"),
        (
            "424 Failed Dependency",
            r#"{"message":"model error"}"#,
            r#"HTTP 424 Failed Dependency: {"message":"model error"}"#,
        ),
    ] {
        let (url, server) = serve(status, reply).await;
        let error = client(url, Wire::Converse)
            .complete(&json!({}), &trace, "t", None)
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("model request failed after 1 attempts: {expected}")
        );
        server.await.unwrap();
    }
    for (status, reply) in [
        (
            "400 Bad Request",
            r#"{"message":"Input is too long for requested model."}"#,
        ),
        (
            "200 OK",
            r#"{"stopReason":"model_context_window_exceeded"}"#,
        ),
    ] {
        let (url, server) = serve(status, reply).await;
        let error = client(url, Wire::Converse)
            .complete(&json!({}), &trace, "t", None)
            .await
            .unwrap_err();
        assert!(
            error.is::<crate::responses::ContextLengthExceeded>(),
            "{error:#}"
        );
        server.await.unwrap();
    }
}

#[tokio::test]
async fn summary_requests_are_short_and_forbid_new_tool_calls_on_every_wire() {
    let tool = json!({"type": "function", "name": "shell", "description": "d", "parameters": {}});
    let input = [Item::user("Summarize.")];
    let url = "http://127.0.0.1:9".to_owned();
    let responses = client(url.clone(), Wire::Responses).summary_body(
        "x",
        &input,
        std::slice::from_ref(&tool),
        Some("k"),
    );
    assert_eq!(
        (
            &responses["max_output_tokens"],
            &responses["tool_choice"],
            &responses["prompt_cache_key"]
        ),
        (&json!(8192), &json!("none"), &json!("k"))
    );
    let chat = client(url.clone(), Wire::Chat);
    let with_tools = chat.summary_body("x", &input, std::slice::from_ref(&tool), None);
    assert_eq!(
        (&with_tools["max_tokens"], &with_tools["tool_choice"]),
        (&json!(8192), &json!("none"))
    );
    assert!(
        chat.summary_body("x", &input, &[], None)
            .get("tool_choice")
            .is_none()
    );
    let converse = client(url, Wire::Converse).summary_body("x", &input, &[tool], None);
    assert_eq!(converse["inferenceConfig"]["maxTokens"], 8192);
    assert!(converse.get("toolConfig").is_some());
}
