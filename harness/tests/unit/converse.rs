use super::*;
use crate::{
    model_fixture::{Model, Reply, config},
    responses::Wire,
    trace::Trace,
};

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
        Item::WebSearchCall { rest: Map::new() },
        thought(Some(block.clone())),
        thought(None),
        Item::assistant("First a check.".into()),
        call("c1", r#"{"cmd": "ls"}"#),
        call("c2", r"\alpha"),
        call("c3", " "),
        Item::output("c1", "ok"),
        Item::output("c2", ""),
        Item::output("c3", "done"),
        Item::user("Go on."),
        Item::assistant("  ".into()),
    ];
    let body = body(
        &ModelConfig {
            model: "global.anthropic.claude-opus-5-5".into(),
            effort: "high".into(),
            max_output_tokens: 4096,
            ..config(Wire::Converse)
        },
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
    let request = |model: &str, effort: &str, input: &[Item]| {
        body(
            &ModelConfig {
                model: model.into(),
                effort: effort.into(),
                ..config(Wire::Converse)
            },
            "x",
            input,
            &[],
        )
    };
    let gpt = request("global.openai.gpt-6.2-astra", "high", &input);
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
        let body = request(model, effort, &input);
        assert!(
            body.get("additionalModelRequestFields").is_none(),
            "{model}"
        );
    }
    // With no messages there is nothing to mark for the cache.
    let empty = request("global.anthropic.claude-opus-5-5", "high", &[]);
    assert_eq!(empty["messages"], json!([]));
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

#[tokio::test]
async fn a_signed_converse_reply_survives_a_tool_round_trip() -> Result<()> {
    let content = json!([
        {"reasoningContent":{"reasoningText":{"text":"Plan.","signature":"s"}}},
        {"reasoningContent":{"redactedContent":"e30="}},
        {"text":"Checking."},
        {"toolUse":{"toolUseId":"t1","name":"lean_check","input":{"text":"#check Nat"}}}
    ]);
    let reply = json!({
        "output":{"message":{"role":"assistant","content":content}},
        "stopReason":"tool_use",
        "usage":{"inputTokens":5,"outputTokens":7,"cacheReadInputTokens":100,"cacheWriteInputTokens":20}
    });
    let model = Model::on_wire(Wire::Converse, vec![Reply::Http("200 OK", reply)], false).await;
    let dir = tempfile::tempdir()?;
    let trace = Trace::open(&dir.path().join("trace.jsonl"))?;
    let mut input = vec![Item::user("Prove it.")];
    let body = model.client.body("Be careful.", &input, &[], None);
    let result = model
        .client
        .complete(&body, &trace, "t", Some(&trace))
        .await?;
    assert_eq!(result.usage.input_tokens, 125);
    assert_eq!(result.usage.cached_input_tokens, 100);
    assert_eq!(result.usage.output_tokens, 7);
    input.extend(result.items);
    input.push(Item::output("t1", "Nat : Type"));
    let history = messages(&input);
    assert_eq!(history[1]["content"], content);
    assert_eq!(history[2]["content"][0]["toolResult"]["toolUseId"], "t1");
    assert_eq!(model.finish().await, [body]);
    Ok(())
}

#[test]
fn only_a_finished_tool_use_can_dispatch_actions() -> Result<()> {
    let mut reply = json!({"output":{"message":{"content":[
        {"toolUse":{"toolUseId":"a","name":"submit","input":{}}}
    ]}}});
    for stop in [
        "",
        "malformed_tool_use",
        "malformed_model_output",
        "unknown",
    ] {
        reply["stopReason"] = stop.into();
        assert!(matches!(completion(&reply)?, Attempt::Retry(_)));
    }
    for stop in [
        "guardrail_intervened",
        "content_filtered",
        "refusal",
        "end_turn",
        "stop_sequence",
    ] {
        reply["stopReason"] = stop.into();
        assert!(completion(&reply).is_err());
    }
    reply["stopReason"] = "max_tokens".into();
    let Attempt::Done(result) = completion(&reply)? else {
        panic!("expected clipped turn")
    };
    assert!(result.items.is_empty());
    assert_eq!(result.incomplete.as_deref(), Some("max_output_tokens"));
    reply["stopReason"] = "tool_use".into();
    reply["output"]["message"]["content"][0]["toolUse"]["input"] = json!("broken");
    assert!(completion(&reply).is_err());
    assert!(completion(&json!({"stopReason":"end_turn"})).is_err());
    Ok(())
}

#[tokio::test]
async fn context_failures_compact_while_other_http_errors_keep_their_meaning() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let trace = Trace::open(&dir.path().join("trace.jsonl"))?;
    for (reply, expected) in [
        (
            Reply::Http(
                "400 Bad Request",
                json!({"message":"Input is too long for requested model."}),
            ),
            "too long",
        ),
        (
            Reply::Http(
                "200 OK",
                json!({"stopReason":"model_context_window_exceeded"}),
            ),
            "context window",
        ),
        (
            Reply::Http("424 Failed Dependency", json!({"message":"model error"})),
            "HTTP 424",
        ),
        (
            Reply::Http("400 Bad Request", json!({"message":"bad model"})),
            "HTTP 400",
        ),
        (
            Reply::Stream {
                bytes: b"not json",
                hold_open: false,
            },
            "not JSON",
        ),
    ] {
        let model = Model::on_wire(Wire::Converse, vec![reply], false).await;
        let error = model
            .client
            .complete(&json!({}), &trace, "t", None)
            .await
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error:#}");
        assert_eq!(
            error.is::<ContextLengthExceeded>(),
            matches!(expected, "too long" | "context window")
        );
        model.finish().await;
    }
    Ok(())
}
