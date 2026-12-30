use super::*;
use crate::model_fixture::{Model, Reply, call, message};
use crate::trace::Trace;
use serde_json::json;
use std::{fs, path::Path};

fn trace_events(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[tokio::test]
async fn provider_terminal_events_match_the_wire_contract() {
    let contract: Value =
        serde_json::from_str(include_str!("../../contracts/v1/model-stream.json")).unwrap();
    assert_eq!(contract["version"], 1);
    let mut failures = Vec::new();
    for case in contract["cases"].as_array().unwrap() {
        let event = &case["event"];
        let model = Model::new(vec![Reply::Events(vec![event.clone()])], false).await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("trace.jsonl");
        let trace = Trace::open(&path).unwrap();
        let outcome = model
            .client
            .complete(&json!({}), &trace, "test", None)
            .await;
        let retried = trace_events(&path)
            .iter()
            .any(|e| e["event"] == "request_retry");
        let (action, actual) = match outcome {
            Ok(c) => {
                assert_eq!(c.response.as_ref(), event.get("response"));
                assert_eq!(
                    c.usage.input_tokens,
                    event["response"]["usage"]["input_tokens"]
                        .as_u64()
                        .unwrap_or(0)
                );
                assert_eq!(
                    c.usage.output_tokens,
                    event["response"]["usage"]["output_tokens"]
                        .as_u64()
                        .unwrap_or(0)
                );
                match c.incomplete {
                    Some(reason) => ("continue", reason),
                    None => ("complete", String::new()),
                }
            }
            Err(e) if e.is::<ContextLengthExceeded>() => ("compact", e.to_string()),
            Err(e) if retried => ("retry", e.to_string()),
            Err(e) => ("stop", e.to_string()),
        };
        assert_eq!(model.finish().await.len(), 1);
        if case["outcome"] != action || !actual.contains(case["detail"].as_str().unwrap_or("")) {
            failures.push(format!(
                "{}: expected {} {}, got {action} {actual}",
                case["name"], case["outcome"], case["detail"]
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[tokio::test]
async fn retried_stream_capture_matches_the_live_preview_contract() {
    let mut model = Model::new(
        vec![
            Reply::Events(vec![
                json!({"type": "response.reasoning_summary_text.delta", "delta": "Try induction."}),
            ]),
            Reply::Events(vec![
                json!({"type": "response.output_text.delta", "delta": "Use "}),
                json!({"type": "response.output_text.delta", "delta": "λ."}),
                json!({"type": "response.completed"}),
            ]),
        ],
        false,
    )
    .await;
    model.client.config.max_attempts = 2;
    let dir = tempfile::tempdir().unwrap();
    let trace = Trace::open(&dir.path().join("trace.jsonl")).unwrap();
    let path = dir.path().join("stream-0001.jsonl");
    let capture = Trace::open(&path).unwrap();
    model
        .client
        .complete(&json!({}), &trace, "lead", Some(&capture))
        .await
        .unwrap();
    assert_eq!(model.finish().await, [json!({}), json!({})]);

    let expected: Vec<Value> = include_str!("../../contracts/v1/retried-stream.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let actual = trace_events(&path);
    assert_eq!(actual.len(), expected.len());
    for (mut row, mut known) in actual.into_iter().zip(expected) {
        assert!(
            row.as_object_mut()
                .unwrap()
                .remove("ts_ms")
                .unwrap()
                .is_number()
        );
        if known["event"] == "sse" {
            for record in [&mut row, &mut known] {
                record["data"] = serde_json::from_str(record["data"].as_str().unwrap()).unwrap();
            }
        }
        assert_eq!(row, known);
    }
}

#[tokio::test]
async fn retry_discards_abandoned_calls_and_keeps_the_provider_diagnostic_in_the_trace() {
    let abandoned = call("submit", "abandoned", json!({}));
    let good = call("read_file", "received", json!({"path":"Main.lean"}));
    let mut unfinished = call("submit", "unfinished", json!({}));
    unfinished["status"] = "incomplete".into();
    let mut model = Model::new(
        vec![
            Reply::Events(vec![
                json!({"type":"response.output_item.done","item":abandoned}),
                json!({"type":"error","message":"gateway restarted"}),
            ]),
            Reply::Items(vec![unfinished, good.clone()]),
        ],
        false,
    )
    .await;
    model.client.config.max_attempts = 2;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trace.jsonl");
    let trace = Trace::open(&path).unwrap();
    let body = model.client.body("rules", &[Item::user("task")], &[], None);
    let c = model
        .client
        .complete(&body, &trace, "agent", Some(&trace))
        .await
        .unwrap();
    assert_eq!(serde_json::to_value(c.items).unwrap(), json!([good]));
    assert_eq!((c.usage.input_tokens, c.usage.output_tokens), (11, 7));
    assert_eq!(model.finish().await, [body.clone(), body]);
    let events = trace_events(&path);
    let retry: Vec<_> = events
        .iter()
        .filter(|e| e["event"] == "request_retry")
        .collect();
    assert_eq!(retry.len(), 1);
    assert_eq!(retry[0]["try"], 1);
    assert_eq!(retry[0]["reason"], "gateway restarted");
    let captures: Vec<_> = events
        .iter()
        .filter(|e| e["event"] == "sse")
        .map(|e| {
            (
                e["try"].as_u64().unwrap(),
                serde_json::from_str::<Value>(e["data"].as_str().unwrap()).unwrap(),
            )
        })
        .collect();
    assert_eq!(
        captures[0],
        (
            1,
            json!({"type":"response.output_item.done","item":abandoned})
        )
    );
    assert_eq!(captures.last().unwrap().0, 2);
}

#[tokio::test]
async fn dropped_connections_replay_the_request_without_returning_abandoned_items() {
    let abandoned = call("read_file", "abandoned", json!({"path":"old.lean"}));
    let accepted = call("read_file", "accepted", json!({"path":"current.lean"}));
    let mut model = Model::new(
        vec![
            Reply::DisconnectBeforeHeaders,
            Reply::Events(vec![
                json!({"type":"response.output_item.done","item":abandoned}),
            ]),
            Reply::Items(vec![accepted.clone()]),
        ],
        false,
    )
    .await;
    model.client.config.max_attempts = 3;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trace.jsonl");
    let trace = Trace::open(&path).unwrap();
    let body = model.client.body("rules", &[Item::user("task")], &[], None);
    let completion = model
        .client
        .complete(&body, &trace, "proof", None)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(completion.items).unwrap(),
        json!([accepted])
    );
    assert_eq!(
        (
            completion.usage.input_tokens,
            completion.usage.output_tokens
        ),
        (11, 7)
    );
    assert_eq!(model.finish().await, [body.clone(), body.clone(), body]);

    let events = trace_events(&path);
    let retries: Vec<_> = events
        .iter()
        .filter(|e| e["event"] == "request_retry")
        .collect();
    assert_eq!(retries.len(), 2);
    assert_eq!(retries[0]["try"], 1);
    assert!(
        retries[0]["reason"]
            .as_str()
            .unwrap()
            .starts_with("transport:")
    );
    assert_eq!(retries[1]["try"], 2);
    assert_eq!(
        retries[1]["reason"],
        "stream closed before response.completed"
    );
}

#[tokio::test]
async fn http_failures_keep_their_status_and_retry_only_for_transient_errors() {
    for (status, code, retry) in [
        ("400 Bad Request", 400, false),
        ("401 Unauthorized", 401, false),
        ("429 Too Many Requests", 429, true),
        ("503 Service Unavailable", 503, true),
    ] {
        let model = Model::new(
            vec![Reply::Http(
                status,
                json!({"error":{"message":"test diagnostic"}}),
            )],
            false,
        )
        .await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("trace.jsonl");
        let trace = Trace::open(&path).unwrap();
        let e = model
            .client
            .complete(&json!({}), &trace, "test", Some(&trace))
            .await
            .unwrap_err();
        assert!(!e.is::<ContextLengthExceeded>());
        assert!(e.to_string().contains(status) && e.to_string().contains("test diagnostic"));
        let events = trace_events(&path);
        assert!(
            events
                .iter()
                .any(|e| e["event"] == "http_error" && e["status"] == code && e["try"] == 1)
        );
        assert_eq!(events.iter().any(|e| e["event"] == "request_retry"), retry);
        assert_eq!(model.finish().await.len(), 1);
    }
}

#[test]
fn cached_responses_use_the_same_terminal_and_tool_statuses_as_live_streams() {
    let saved = |response: Value, incomplete: Option<String>| {
        let items = ["completed", "incomplete", "in_progress"]
            .into_iter()
            .map(|status| {
                let mut item = call("submit", status, json!({}));
                item["status"] = status.into();
                serde_json::from_value(item).unwrap()
            })
            .collect();
        Completion {
            response: Some(response),
            items,
            incomplete,
            usage: Usage {
                input_tokens: 21,
                ..Usage::default()
            },
        }
        .for_replay()
    };
    let c = saved(
        json!({"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"}}),
        None,
    )
    .unwrap();
    assert_eq!(c.incomplete.as_deref(), Some("max_output_tokens"));
    assert_eq!(c.usage.input_tokens, 21);
    assert!(
        matches!(c.items.as_slice(), [Item::FunctionCall {call_id,..}] if call_id=="completed")
    );
    assert_eq!(
        saved(json!({}), Some("max_output_tokens".into()))
            .unwrap()
            .incomplete
            .as_deref(),
        Some("max_output_tokens")
    );
    assert!(saved(json!({"status":"failed"}), None).is_none());
    assert!(
        saved(
            json!({"status":"incomplete","incomplete_details":{"reason":"content_filter"}}),
            None
        )
        .is_none()
    );
}

#[tokio::test]
async fn silent_and_corrupt_streams_retry_and_unrelated_events_allow_completion() {
    let valid = concat!(
        "data: malformed\n\n",
        "data: {\"type\":\"response.created\"}\n\n",
        "data: {\"type\":\"response.output_item.done\",\"item\":null}\n\n",
        "data: {\"type\":\"response.output_item.done\",\"item\":{\"type\":\"function_call\",\"name\":\"submit\"}}\n\n",
        "data: {\"type\":\"response.completed\"}\n\n",
    );
    for (bytes, hold_open, failure) in [
        (&b"data: \xff\n\n"[..], false, Some("stream:")),
        (&b": keepalive\n\n"[..], true, Some("idle timeout")),
        (valid.as_bytes(), false, None),
    ] {
        let mut model = Model::new(vec![Reply::Stream { bytes, hold_open }], false).await;
        model.client.config.idle_timeout = Duration::from_millis(150);
        let dir = tempfile::tempdir().unwrap();
        let trace = Trace::open(&dir.path().join("trace.jsonl")).unwrap();
        let result = model
            .client
            .complete(&json!({}), &trace, "test", None)
            .await;
        match failure {
            Some(reason) => {
                let error = result.unwrap_err();
                assert!(
                    error.to_string().contains(reason),
                    "expected {reason}, got {error}"
                );
            }
            None => assert!(result.unwrap().items.is_empty()),
        }
        assert_eq!(model.finish().await.len(), 1);
    }
}

#[tokio::test]
async fn gateway_redirect_returns_the_original_error_without_forwarding_provider_headers() {
    let destination = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    destination.set_nonblocking(true).unwrap();
    let model = Model::new(
        vec![Reply::Redirect {
            location: format!("http://{}/redirected", destination.local_addr().unwrap()),
            expected_header: "x-provider-token: loopback-fixture",
        }],
        false,
    )
    .await;
    let mut config = model.client.config.clone();
    config.idle_timeout = Duration::from_secs(1);
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-provider-token",
        HeaderValue::from_static("loopback-fixture"),
    );
    let client = Client::new_with_headers(
        ModelConfig {
            auth: Auth::None,
            ..config
        },
        headers,
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trace.jsonl");
    let trace = Trace::open(&path).unwrap();
    let error = client
        .complete(&json!({}), &trace, "redirect", Some(&trace))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("HTTP 307"), "{error:#}");
    assert!(error.to_string().contains("route moved"), "{error:#}");
    assert_eq!(
        destination.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(model.finish().await, [json!({})]);
    let events = trace_events(&path);
    assert!(
        events
            .iter()
            .any(|event| event["event"] == "http_error" && event["status"] == 307)
    );
    assert!(!events.iter().any(|event| event["event"] == "request_retry"));
    assert!(
        !fs::read_to_string(path)
            .unwrap()
            .contains("loopback-fixture")
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn request_capture_write_failure_stops_before_sending_to_the_model() {
    let model = Model::new(vec![], false).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trace.jsonl");
    let trace = Trace::open(&path).unwrap();
    let capture = Trace::open(Path::new("/dev/full")).unwrap();
    let error = model
        .client
        .complete(&json!({}), &trace, "capture", Some(&capture))
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("trace write failed"),
        "{error:#}"
    );
    assert!(model.finish().await.is_empty());
    let events = trace_events(&path);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["event"], "request_start");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn response_capture_write_failure_keeps_http_errors_and_tools_unprocessed() {
    for reply in [
        Reply::Http("503 Service Unavailable", json!({"error":"provider down"})),
        Reply::Items(vec![call("submit", "not-captured", json!({}))]),
    ] {
        let model = Model::new(vec![reply], false).await;
        let capture = Trace::open(Path::new("/dev/full")).unwrap();
        let error = model
            .client
            .once(
                model.client.request(&json!({})).unwrap(),
                &json!({}),
                Some(&capture),
                "capture",
                1,
                None,
            )
            .await
            .expect_err("failed capture must take precedence over interpreting the reply");
        assert!(
            error.to_string().contains("trace write failed"),
            "{error:#}"
        );
        assert_eq!(model.finish().await, [json!({})]);
    }
}

#[tokio::test]
async fn missing_usage_never_refunds_a_bedrock_request() -> Result<()> {
    let chat = Reply::Stream {
        bytes: br#"data: {"choices":[{"delta":{"content":"Done"},"finish_reason":"stop"}]}

data: [DONE]

"#,
        hold_open: false,
    };
    let converse = Reply::Http(
        "200 OK",
        json!({
            "output": {"message": {"content": [{"text": "Done"}]}},
            "stopReason": "end_turn",
        }),
    );
    for (wire, reply) in [(Wire::Chat, chat), (Wire::Converse, converse)] {
        let mut model = Model::on_wire(wire, vec![reply], false).await;
        let dir = tempfile::tempdir()?;
        let trace = Trace::open(&dir.path().join("trace.jsonl"))?;
        model.client.budget =
            crate::budget::OutputBudget::open(dir.path().join("budget.json"), Some(10))?;
        let body = model
            .client
            .body("rules", &[Item::user("question")], &[], None);
        let result = model.client.complete(&body, &trace, "t", None).await?;
        assert_eq!(result.items, [Item::assistant("Done".into())]);
        assert!(model.client.budget.as_ref().unwrap().exhausted());
        assert_eq!(model.finish().await.len(), 1);
    }
    Ok(())
}

#[tokio::test]
async fn a_refused_connection_leaves_the_proof_budget_for_a_retry() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let ledger = dir.path().join("ledger.json");
    let trace = Trace::open(&dir.path().join("trace.jsonl"))?;
    // Keep the port bound but do not listen. No other process can accept the request.
    let socket = tokio::net::TcpSocket::new_v4()?;
    socket.bind("127.0.0.1:0".parse()?)?;
    let mut client = Client::new(ModelConfig {
        base_url: format!("http://{}/v1", socket.local_addr()?),
        max_attempts: 2,
        ..crate::model_fixture::config(Wire::Chat)
    })?;
    client.budget = OutputBudget::open(ledger.clone(), Some(10))?;
    let body = client.body("rules", &[], &[], None);
    tokio::time::pause();
    let started = Instant::now();
    let error = client.complete(&body, &trace, "t", None).await.unwrap_err();
    assert!(started.elapsed() >= RECONNECT);
    assert_eq!(OutputBudget::open(ledger, None)?.unwrap().remaining(), 10);
    assert!(error.to_string().contains("after 2 attempts"), "{error:#}");
    Ok(())
}

#[tokio::test]
async fn a_request_outlasts_a_model_server_that_reloads_for_minutes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let trace = Trace::open(&dir.path().join("trace.jsonl"))?;
    let mut model = Model::new(vec![Reply::Items(vec![message("Done")])], false).await;
    let url = std::mem::take(&mut model.client.config.base_url);
    // Keep the port bound but do not listen, like a server that is still loading.
    let socket = tokio::net::TcpSocket::new_v4()?;
    socket.bind("127.0.0.1:0".parse()?)?;
    model.client.config.base_url = format!("http://{}/v1", socket.local_addr()?);
    model.client.config.max_attempts = 2;
    let body = model.client.body("rules", &[], &[], None);
    tokio::time::pause();
    let (reply, ()) = tokio::join!(model.client.complete(&body, &trace, "t", None), async {
        tokio::time::sleep(Duration::from_secs(400)).await;
        tokio::time::resume();
        let listener = socket.listen(4).unwrap();
        let address = url.trim_start_matches("http://").trim_end_matches("/v1");
        // The check that the server is back, then the request itself.
        for _ in 0..2 {
            let (mut front, _) = listener.accept().await.unwrap();
            let mut back = tokio::net::TcpStream::connect(address).await.unwrap();
            let _ = tokio::io::copy_bidirectional(&mut front, &mut back).await;
        }
    });
    assert_eq!(reply?.items, [Item::assistant("Done".into())]);
    assert_eq!(model.finish().await.len(), 1);
    Ok(())
}

#[tokio::test]
async fn a_dropped_connection_is_retried_once_the_server_answers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let trace = Trace::open(&dir.path().join("trace.jsonl"))?;
    let replies = vec![
        Reply::DisconnectBeforeHeaders,
        Reply::Items(vec![message("Done")]),
    ];
    let mut model = Model::new(replies, false).await;
    model.client.config.max_attempts = 2;
    let body = model.client.body("rules", &[], &[], None);
    let reply = model.client.complete(&body, &trace, "t", None).await?;
    assert_eq!(reply.items, [Item::assistant("Done".into())]);
    assert_eq!(model.finish().await.len(), 2);
    Ok(())
}

#[tokio::test]
async fn chat_recognizes_top_level_context_errors_without_masking_other_bad_requests() -> Result<()>
{
    let overflow = json!({
        "object":"error", "type":"BadRequestError", "code":400,
        "message":"The input (600000 tokens) is longer than the model's context length (524288 tokens)."
    });
    for (wire, body, expected) in [
        (Wire::Responses, overflow.clone(), false),
        (Wire::Chat, overflow, true),
        (
            Wire::Chat,
            json!({"message":"This model's maximum context length is 4096 tokens."}),
            true,
        ),
        (
            Wire::Chat,
            json!({"error":{"code":"context_length_exceeded"}}),
            true,
        ),
        (Wire::Chat, json!({"message":"unknown model"}), false),
    ] {
        let reply = Reply::Http("400 Bad Request", body);
        let model = Model::on_wire(wire, vec![reply], false).await;
        let dir = tempfile::tempdir()?;
        let trace = Trace::open(&dir.path().join("trace.jsonl"))?;
        let request = model
            .client
            .body("rules", &[Item::user("question")], &[], None);
        let error = model
            .client
            .complete(&request, &trace, "t", None)
            .await
            .unwrap_err();
        assert_eq!(error.is::<ContextLengthExceeded>(), expected, "{error:#}");
        assert!(error.to_string().contains("HTTP 400"));
        assert_eq!(model.finish().await.len(), 1);
    }
    Ok(())
}

#[tokio::test]
async fn a_drop_after_dispatch_keeps_the_reservation_even_without_headers() -> Result<()> {
    let mut model = Model::on_wire(Wire::Chat, vec![Reply::DisconnectBeforeHeaders], false).await;
    let dir = tempfile::tempdir()?;
    let trace = Trace::open(&dir.path().join("trace.jsonl"))?;
    model.client.budget = OutputBudget::open(dir.path().join("budget.json"), Some(10))?;
    let body = model.client.body("rules", &[], &[], None);
    assert!(
        model
            .client
            .complete(&body, &trace, "t", None)
            .await
            .is_err()
    );
    assert!(model.client.budget.as_ref().unwrap().exhausted());
    assert_eq!(model.finish().await.len(), 1);
    Ok(())
}

#[tokio::test]
async fn redirect_to_an_unreachable_server_is_still_a_dispatched_request() -> Result<()> {
    let socket = tokio::net::TcpSocket::new_v4()?;
    socket.bind("127.0.0.1:0".parse()?)?;
    let redirect = Reply::Redirect {
        location: format!("http://{}/redirected", socket.local_addr()?),
        expected_header: "content-type: application/json",
    };
    let mut model = Model::new(vec![redirect], false).await;
    let dir = tempfile::tempdir()?;
    let trace = Trace::open(&dir.path().join("trace.jsonl"))?;
    model.client.budget = OutputBudget::open(dir.path().join("budget.json"), Some(10))?;
    let body = model.client.body("rules", &[], &[], None);
    let error = model
        .client
        .complete(&body, &trace, "t", None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("HTTP 307"), "{error:#}");
    assert!(model.client.budget.as_ref().unwrap().exhausted());
    assert_eq!(model.finish().await.len(), 1);
    Ok(())
}

#[tokio::test]
async fn a_withdrawn_key_stops_before_dispatch_and_releases_the_reservation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let trace = Trace::open(&dir.path().join("trace.jsonl"))?;
    let mut model = Model::on_wire(Wire::Converse, vec![], false).await;
    model.client.config.auth = Auth::KeyFile(dir.path().join("removed"));
    model.client.budget =
        crate::budget::OutputBudget::open(dir.path().join("budget.json"), Some(10))?;
    let body = model.client.body("rules", &[], &[], None);
    let error = model
        .client
        .complete(&body, &trace, "t", None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("read the API key"));
    assert!(!model.client.budget.as_ref().unwrap().exhausted());
    assert!(model.finish().await.is_empty());
    Ok(())
}

#[test]
fn converse_models_with_identical_bodies_do_not_share_cached_completions() -> Result<()> {
    let mut client = Client::new(crate::model_fixture::config(Wire::Converse))?;
    let first = client.cache_endpoint().into_owned();
    let body = client.body("rules", &[], &[], None);
    client.config.model = "another-model".into();
    assert_eq!(client.body("rules", &[], &[], None), body);
    assert_ne!(client.cache_endpoint(), first);
    Ok(())
}

#[tokio::test]
async fn a_context_stop_charges_generated_tokens_but_an_interrupted_stream_holds_the_cap()
-> Result<()> {
    let dir = tempfile::tempdir()?;
    let trace = Trace::open(&dir.path().join("trace.jsonl"))?;
    let path = dir.path().join("ledger.json");
    let first = Reply::Http(
        "200 OK",
        json!({
            "stopReason":"model_context_window_exceeded", "usage":{"outputTokens":4}
        }),
    );
    let mut model = Model::on_wire(Wire::Converse, vec![first, Reply::TruncatedBody], false).await;
    model.client.budget = crate::budget::OutputBudget::open(path.clone(), Some(10))?;
    let body = model
        .client
        .body("rules", &[Item::user("question")], &[], None);
    let error = model
        .client
        .complete(&body, &trace, "t", None)
        .await
        .unwrap_err();
    assert!(error.is::<ContextLengthExceeded>());
    let error = model
        .client
        .complete(&body, &trace, "t", None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("reply:"), "{error:#}");
    let requests = model.finish().await;
    assert_eq!(requests[1]["inferenceConfig"]["maxTokens"], 6);
    let balance: Value = serde_json::from_slice(&fs::read(path)?)?;
    assert_eq!(balance, json!({"limit":10,"charged":10,"reported":4}));
    Ok(())
}
