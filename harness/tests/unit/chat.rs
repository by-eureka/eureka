use super::*;
use crate::responses::{Client, ModelConfig, Wire};
use crate::trace::Trace;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

fn user(text: &str) -> Item {
    Item::user(text)
}

fn assistant(text: &str) -> Item {
    Item::Message {
        role: "assistant".into(),
        content: vec![Content::OutputText { text: text.into() }],
        rest: Map::new(),
    }
}

fn call(id: &str, name: &str) -> Item {
    Item::FunctionCall {
        call_id: id.into(),
        name: name.into(),
        arguments: "{}".into(),
        rest: Map::new(),
    }
}

fn events(stream: &mut Stream, chunks: &[Value]) -> Vec<Step> {
    chunks
        .iter()
        .map(|chunk| stream.push(&chunk.to_string()))
        .collect()
}

#[test]
fn history_becomes_chat_messages_with_one_assistant_message_per_turn() {
    let tool = json!({"type": "function", "name": "shell", "description": "Run a command.",
                      "parameters": {"type": "object"}, "strict": false});
    let input = [
        user("Prove it."),
        Item::Reasoning { rest: Map::new() },
        assistant("First a check."),
        call("c1", "shell"),
        call("c2", "shell"),
        Item::output("c1", "ok"),
        Item::output("c2", "ok"),
        call("c3", "shell"),
        Item::output("c3", "done"),
    ];
    let body = body(
        "open-model",
        "high",
        4096,
        false,
        "Be careful.",
        &input,
        &[tool],
    );
    assert_eq!(
        body["messages"],
        json!([
            {"role": "system", "content": "Be careful."},
            {"role": "user", "content": "Prove it."},
            {"role": "assistant", "content": "First a check.", "tool_calls": [
                {"id": "c1", "type": "function", "function": {"name": "shell", "arguments": "{}"}},
                {"id": "c2", "type": "function", "function": {"name": "shell", "arguments": "{}"}}]},
            {"role": "tool", "tool_call_id": "c1", "content": "ok"},
            {"role": "tool", "tool_call_id": "c2", "content": "ok"},
            {"role": "assistant", "content": null, "tool_calls": [
                {"id": "c3", "type": "function", "function": {"name": "shell", "arguments": "{}"}}]},
            {"role": "tool", "tool_call_id": "c3", "content": "done"},
        ])
    );
    assert_eq!(
        body["tools"],
        json!([{"type": "function", "function": {"name": "shell", "description": "Run a command.",
                                                  "parameters": {"type": "object"}}}])
    );
    for (key, value) in [
        ("model", json!("open-model")),
        ("stream", json!(true)),
        ("stream_options", json!({"include_usage": true})),
        ("max_tokens", json!(4096)),
        ("reasoning_effort", json!("high")),
        ("tool_choice", json!("auto")),
        ("parallel_tool_calls", json!(true)),
    ] {
        assert_eq!(body[key], value, "{key}");
    }
    assert!(body.get("logprobs").is_none());

    let bare = super::body("m", "low", 1, true, "", &[user("Hi.")], &[]);
    assert!(bare.get("tools").is_none() && bare.get("tool_choice").is_none());
    assert_eq!(bare["logprobs"], true);
}

#[test]
fn a_numeric_effort_is_sent_as_a_number_and_an_empty_one_is_left_out() {
    let effort = |effort: &str| super::body("m", effort, 1, false, "", &[user("Hi.")], &[]);
    assert_eq!(effort("60")["reasoning_effort"], json!(60));
    assert_eq!(effort("max")["reasoning_effort"], json!("max"));
    assert_eq!(effort("-1")["reasoning_effort"], json!("-1"));
    assert!(effort("").get("reasoning_effort").is_none());
}

#[test]
fn replayed_tool_arguments_are_always_valid_json() {
    let with = |arguments: &str| Item::FunctionCall {
        call_id: "c".into(),
        name: "lean_check".into(),
        arguments: arguments.into(),
        rest: Map::new(),
    };
    for (arguments, replayed) in [
        (r#"{"text": "1 + 1"}"#, r#"{"text": "1 + 1"}"#),
        (" ", "{}"),
        (
            r#"{"text": "$\alpha$"}"#,
            r#"{"invalid_arguments":"{\"text\": \"$\\alpha$\"}"}"#,
        ),
    ] {
        let sent = messages("", &[with(arguments)]);
        assert_eq!(sent[1]["tool_calls"][0]["function"]["arguments"], replayed);
    }
}

#[test]
fn a_streamed_completion_becomes_responses_items() {
    let mut stream = Stream::default();
    let steps = events(
        &mut stream,
        &[
            json!({"choices": [{"delta": {"role": "assistant", "reasoning": "Try n=2. "}}]}),
            json!({"choices": [{"delta": {"reasoning_content": "Works."}}]}),
            json!({"choices": [{"delta": {"content": "Check:"},
                                "logprobs": {"content": [{"token": "Check", "logprob": -0.1}]}}]}),
            json!({"choices": [{"delta": {"tool_calls": [
                {"index": 0, "id": "a", "function": {"name": "shell", "arguments": "{\"command\""}}]}}]}),
            json!({"choices": [{"delta": {"tool_calls": [
                {"index": 0, "id": "a", "function": {"name": "shell", "arguments": ":\"ls\"}"}}]}}]}),
            json!({"choices": [{"delta": {"tool_calls": [{"function": {"name": "read", "arguments": "{}"}}]}}]}),
            json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}]}),
            json!({"choices": [], "usage": {"prompt_tokens": 30, "completion_tokens": 12,
                   "prompt_tokens_details": {"cached_tokens": 10},
                   "completion_tokens_details": {"reasoning_tokens": 5}}}),
        ],
    );
    assert!(steps.iter().all(|step| *step == Step::Continue));
    assert!(stream.finished());
    assert_eq!(stream.push(" [DONE] "), Step::Done);
    let (items, response, status) = stream.finish();
    assert_eq!(status, "completed");
    assert_eq!(
        serde_json::to_value(&items).unwrap(),
        json!([
            {"type": "reasoning", "summary": [], "content": [{"type": "reasoning_text", "text": "Try n=2. Works."}]},
            {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Check:"}]},
            {"type": "function_call", "call_id": "a", "name": "shell", "arguments": "{\"command\":\"ls\"}"},
            {"type": "function_call", "call_id": "call_1", "name": "read", "arguments": "{}"},
        ])
    );
    assert_eq!(response["status"], "completed");
    assert_eq!(
        response["output"][1]["content"][0]["logprobs"],
        json!([{"token": "Check", "logprob": -0.1}])
    );
    assert_eq!(response["output"].as_array().unwrap().len(), 4);
    assert_eq!(
        response["usage"],
        json!({"input_tokens": 30, "input_tokens_details": {"cached_tokens": 10},
               "output_tokens": 12, "output_tokens_details": {"reasoning_tokens": 5}})
    );
    assert_eq!(response["provider_usage"]["prompt_tokens"], 30);
    assert!(response.get("incomplete_details").is_none());
}

#[test]
fn stops_and_bad_chunks_are_reported_without_running_a_cut_off_call() {
    let mut stream = Stream::default();
    assert_eq!(stream.push("not json"), Step::Continue);
    assert!(!stream.finished());
    events(
        &mut stream,
        &[
            json!({"choices": [{"delta": {"tool_calls": [{"function": {"name": "a", "arguments": "{}"}}]}}]}),
            json!({"choices": [{"delta": {"tool_calls": [{"function": {"arguments": ""}}]}}]}),
            json!({"choices": [{"delta": {"tool_calls": [{"id": "b", "function": {"name": "b", "arguments": "{\"x"}}]}}]}),
            json!({"choices": [{"delta": {}, "finish_reason": "length"}]}),
        ],
    );
    let (items, response, status) = stream.finish();
    assert_eq!(
        (status, &response["status"]),
        ("incomplete", &json!("incomplete"))
    );
    assert_eq!(
        response["incomplete_details"]["reason"],
        "max_output_tokens"
    );
    assert_eq!(response["usage"]["input_tokens"], 0);
    let statuses: Vec<_> = items
        .iter()
        .map(|item| match item {
            Item::FunctionCall { call_id, rest, .. } => {
                (call_id.clone(), rest.get("status").cloned())
            }
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(
        statuses,
        [
            ("call_0".to_owned(), None),
            ("b".to_owned(), Some(json!("incomplete")))
        ]
    );

    let mut filtered = Stream::default();
    filtered.push(
        &json!({"choices": [{"delta": {"content": "x"}, "finish_reason": "content_filter"}]})
            .to_string(),
    );
    let (_, response, status) = filtered.finish();
    assert_eq!(
        (status, &response["incomplete_details"]["reason"]),
        ("incomplete", &json!("content_filter"))
    );

    let mut anonymous = Stream::default();
    anonymous.push(
        &json!({"choices": [{"delta": {"tool_calls": [{"function": {"arguments": "{}"}}]}}]})
            .to_string(),
    );
    let (items, _, _) = anonymous.finish();
    assert!(
        matches!(&items[..], [Item::FunctionCall { call_id, name, .. }] if call_id == "call_0" && name.is_empty())
    );

    let mut skipped = Stream::default();
    assert_eq!(
        skipped.push(&json!({"choices": [{"delta": {"tool_calls": [{"index": 2}]}}]}).to_string()),
        Step::Error(json!({"message": "tool call index 2 skips a call"}))
    );
    assert_eq!(
        Stream::default().push(r#"{"error": {"message": "overloaded"}}"#),
        Step::Error(json!({"message": "overloaded"}))
    );
    let (items, response, status) = Stream::default().finish();
    assert!(items.is_empty());
    assert_eq!(
        (status, response["output"].clone()),
        ("completed", json!([]))
    );
}

/// Serve one chat completion and return the request body.
async fn serve(sse: &'static str) -> (String, tokio::task::JoinHandle<Value>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(socket);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        assert_eq!(line, "POST /v1/chat/completions HTTP/1.1\r\n");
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
        let head =
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
        reader.get_mut().write_all(head.as_bytes()).await.unwrap();
        reader.get_mut().write_all(sse.as_bytes()).await.unwrap();
        serde_json::from_slice(&body).unwrap()
    });
    (url, server)
}

fn client(url: String) -> Client {
    Client::new(ModelConfig {
        wire: Wire::Chat,
        base_url: url,
        api_key: "fixture".into(),
        api_key_file: None,
        model: "open-model".into(),
        effort: "high".into(),
        max_output_tokens: 100,
        logprobs: false,
        idle_timeout: Duration::from_secs(5),
        max_attempts: 1,
    })
    .unwrap()
}

#[tokio::test]
async fn the_client_streams_chat_completions_to_the_end() {
    const DONE: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"Proof.\"},\"finish_reason\":\"stop\"}]}\n\n\
                        data: {\"choices\":[],\"usage\":{\"prompt_tokens\":9,\"completion_tokens\":2}}\n\ndata: [DONE]\n\n";
    const CLOSED: &str =
        "data: {\"choices\":[{\"delta\":{\"content\":\"Proof.\"},\"finish_reason\":\"stop\"}]}\n\n";
    const FAILED: &str = "data: {\"error\":{\"message\":\"overloaded\"}}\n\ndata: [DONE]\n\n";
    const CUT: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"Pro\"}}]}\n\n";
    const LONG: &str =
        "data: {\"error\":{\"code\":\"context_length_exceeded\",\"message\":\"too long\"}}\n\n";
    let dir = tempfile::tempdir().unwrap();
    let trace = Trace::open(&dir.path().join("trace.jsonl")).unwrap();
    for sse in [DONE, CLOSED] {
        let (url, server) = serve(sse).await;
        let model = client(url);
        let body = model.body("Be careful.", &[Item::user("Prove it.")], &[], None);
        let completion = model
            .complete(&body, &trace, "t", Some(&trace))
            .await
            .unwrap();
        assert_eq!(completion.items, [assistant("Proof.")]);
        assert_eq!(server.await.unwrap()["messages"][1]["content"], "Prove it.");
        if sse == DONE {
            assert_eq!(
                (
                    completion.usage.input_tokens,
                    completion.usage.output_tokens
                ),
                (9, 2)
            );
        }
    }
    for (sse, expected) in [
        (FAILED, "overloaded"),
        (CUT, "stream closed before response.completed"),
    ] {
        let (url, server) = serve(sse).await;
        let error = client(url)
            .complete(&json!({}), &trace, "t", None)
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("model request failed after 1 attempts: {expected}")
        );
        server.await.unwrap();
    }
    let (url, server) = serve(LONG).await;
    let error = client(url)
        .complete(&json!({}), &trace, "t", None)
        .await
        .unwrap_err();
    assert!(
        error.is::<crate::responses::ContextLengthExceeded>(),
        "{error:#}"
    );
    server.await.unwrap();
}
