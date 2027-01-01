use super::*;
use crate::{
    model_fixture::{Model, Reply, config},
    responses::{ContextLengthExceeded, Wire},
    trace::Trace,
};

fn call(id: &str, name: &str) -> Item {
    Item::FunctionCall {
        call_id: id.into(),
        name: name.into(),
        arguments: "{}".into(),
        rest: Map::new(),
    }
}

#[test]
fn history_becomes_chat_messages_with_one_assistant_message_per_turn() {
    let tool = json!({"type": "function", "name": "shell", "description": "Run a command.",
                      "parameters": {"type": "object"}, "strict": false});
    let input = [
        Item::user("Prove it."),
        Item::WebSearchCall { rest: Map::new() },
        Item::Reasoning { rest: Map::new() },
        Item::assistant("First a check.".into()),
        call("c1", "shell"),
        call("c2", "shell"),
        Item::output("c1", "ok"),
        Item::output("c2", "ok"),
        call("c3", "shell"),
        Item::output("c3", "done"),
    ];
    let body = body(
        &ModelConfig {
            model: "open-model".into(),
            effort: "high".into(),
            max_output_tokens: 4096,
            ..config(Wire::Chat)
        },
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

    let bare = super::body(
        &ModelConfig {
            logprobs: true,
            ..config(Wire::Chat)
        },
        "",
        &[Item::user("Hi.")],
        &[],
    );
    assert!(bare.get("tools").is_none() && bare.get("tool_choice").is_none());
    assert_eq!(bare["logprobs"], true);
}

#[test]
fn a_numeric_effort_is_sent_as_a_number_and_an_empty_one_is_left_out() {
    let effort = |effort: &str| {
        body(
            &ModelConfig {
                effort: effort.into(),
                ..config(Wire::Chat)
            },
            "",
            &[],
            &[],
        )
    };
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
        let sent = messages("open-model", "", &[with(arguments)]);
        assert_eq!(sent[1]["tool_calls"][0]["function"]["arguments"], replayed);
    }
}

#[tokio::test]
async fn streamed_tool_calls_keep_their_reasoning_on_the_next_request() -> Result<()> {
    let chunks = vec![
        json!({"choices":[{"delta":{"reasoning_content":"Check "}}]}),
        json!({"choices":[{"delta":{"reasoning_content":"n=2.","content":"Try it."},
            "logprobs":{"content":[{"token":"Try","logprob":-0.1}]}}]}),
        json!({"choices":[{"delta":{"tool_calls":[
            {"index":0,"id":"a","function":{"name":"lean_check","arguments":"{\"text\":"}},
            {"index":1,"id":"b","function":{"name":"read","arguments":"{}"}}
        ]}}]}),
        json!({"choices":[{"delta":{"tool_calls":[
            {"index":0,"id":"a","function":{"name":"lean_check","arguments":"\"#check Nat\"}"}}
        ]},"finish_reason":"tool_calls"}]}),
        json!({"choices":[],"usage":{"prompt_tokens":30,"completion_tokens":12,
            "prompt_tokens_details":{"cached_tokens":10},"completion_tokens_details":{"reasoning_tokens":5}}}),
    ];
    let mut model = Model::on_wire(Wire::Chat, vec![Reply::Events(chunks)], true).await;
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("tokens.jsonl");
    model.client.tokens = Some(crate::responses::TokenLog::create(
        &log,
        dir.path().to_owned(),
        3,
    )?);
    let trace = Trace::open(&dir.path().join("trace.jsonl"))?;
    let mut input = vec![Item::user("Prove it.")];
    let body = model.client.body("Be careful.", &input, &[], None);
    let result = model
        .client
        .complete(&body, &trace, "t", Some(&trace))
        .await?;
    result.require_logprobs()?;
    assert_eq!(result.usage.input_tokens, 30);
    assert_eq!(result.usage.cached_input_tokens, 10);
    assert_eq!(result.usage.output_tokens, 12);
    assert_eq!(result.usage.reasoning_tokens, 5);
    let row: Value = serde_json::from_slice(&std::fs::read(log)?)?;
    assert_eq!(row["input_tokens"], 30);
    assert_eq!(row["cached_input_tokens"], 10);
    assert_eq!(row["output_tokens"], 12);
    assert_eq!(row["reasoning_tokens"], 5);
    assert_eq!(row["step"], "trace.jsonl");
    assert_eq!(row["status"], "completed");
    assert_eq!(row["model"], model.client.config.model);
    assert_eq!(row["provider"], model.client.config.base_url);
    input.extend(result.items);
    input.extend([Item::output("a", "Nat : Type"), Item::output("b", "done")]);
    let history = messages("deepseek-flash", "Be careful.", &input);
    assert_eq!(history[2]["reasoning_content"], "Check n=2.");
    assert_eq!(history[2]["content"], "Try it.");
    assert_eq!(
        history[2]["tool_calls"][0]["function"]["arguments"],
        r##"{"text":"#check Nat"}"##
    );
    assert_eq!(history[2]["tool_calls"][1]["id"], "b");
    assert_eq!(history[3]["tool_call_id"], "a");
    assert_eq!(model.finish().await, [body]);
    Ok(())
}

#[test]
fn a_length_stop_confirms_no_calls_even_when_some_arguments_parse() -> Result<()> {
    let mut stream = Stream::default();
    stream.push(
        r#"{"choices":[{"delta":{"reasoning":"trace","tool_calls":[
        {"id":"a","function":{"name":"submit","arguments":"{}"}},
        {"id":"b","function":{"name":"read","arguments":"{"}}
    ]},"finish_reason":"length"}]}"#,
    )?;
    let Attempt::Done(result) = stream.finish()? else {
        panic!("expected clipped turn")
    };
    assert_eq!(result.incomplete.as_deref(), Some("max_output_tokens"));
    assert!(matches!(&result.items[..], [Item::Reasoning { .. }]));
    assert_eq!(messages("deepseek-flash", "", &result.items).len(), 1);
    Ok(())
}

#[test]
fn only_deepseek_tool_continuations_accept_the_reasoning_alias() {
    let state = Item::Reasoning {
        rest: Map::from_iter([("reasoning".into(), json!("opaque"))]),
    };
    let input = [
        state.clone(),
        Item::assistant("Checking.".into()),
        call("a", "lean_check"),
        call("b", "lean_check"),
        Item::output("a", "done"),
        Item::output("b", "done"),
        state.clone(),
        call("c", "lean_check"),
    ];
    let sent = messages("DeepSeek-V4.1-Flash", "", &input);
    assert_eq!(sent[1]["reasoning_content"], "opaque");
    assert_eq!(sent[1]["tool_calls"].as_array().unwrap().len(), 2);
    assert_eq!(sent[4]["reasoning_content"], "opaque");
    assert!(
        !messages("open-model", "", &input)
            .iter()
            .any(|m| m.get("reasoning_content").is_some())
    );
    let text = messages(
        "deepseek-flash",
        "",
        &[state, Item::assistant("Done.".into())],
    );
    assert!(text[1].get("reasoning_content").is_none());
}

#[test]
fn ambiguous_or_malformed_deltas_are_rejected() -> Result<()> {
    let seed = r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"read"}}]}}]}"#;
    for data in [
        "not json",
        r#"{"choices":[{"index":1,"delta":{}}]}"#,
        r#"{"choices":[{"delta":{"tool_calls":[{"index":2,"function":{}}]}}]}"#,
        r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"b","function":{}}]}}]}"#,
        r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"submit"}}]}}]}"#,
    ] {
        let mut stream = Stream::default();
        stream.push(seed)?;
        assert!(stream.push(data).is_err(), "{data}");
    }
    for calls in [
        json!([{"function":{"name":"read"}}]),
        json!([{"id":"a","function":{"name":"read"}},{"id":"a","function":{"name":"read"}}]),
    ] {
        let mut stream = Stream::default();
        stream.push(
            &json!({"choices":[{"delta":{"tool_calls":calls},"finish_reason":"tool_calls"}]})
                .to_string(),
        )?;
        assert!(stream.finish().is_err());
    }
    Ok(())
}

#[test]
fn openrouter_repeats_the_finished_choice_next_to_the_usage() -> Result<()> {
    let text = r#"{"choices":[{"index":0,"delta":{"role":"assistant","content":"Done"},"finish_reason":null}]}"#;
    let tool = r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"read","arguments":"{}"}}]},"finish_reason":null}]}"#;
    for (first, stop, items) in [
        (text, "stop", [Item::assistant("Done".into())]),
        (tool, "tool_calls", [call("a", "read")]),
    ] {
        let end = json!({"choices": [{"index": 0, "delta": {"role": "assistant", "content": ""},
                                      "finish_reason": stop, "native_finish_reason": stop}]});
        for repeated in [json!(stop), Value::Null] {
            let mut last = end.clone();
            last["choices"][0]["finish_reason"] = repeated;
            last["usage"] = json!({"prompt_tokens": 7, "completion_tokens": 5});
            let mut stream = Stream::default();
            stream.push(first)?;
            stream.push(&end.to_string())?;
            stream.push(&last.to_string())?;
            let Attempt::Done(result) = stream.finish()? else {
                panic!("expected a finished reply")
            };
            assert_eq!(result.items, items);
            assert_eq!(result.usage.output_tokens, 5);
        }
        // Anything new after the end would belong to another reply.
        for (delta, reason) in [(json!({"content": "more"}), stop), (json!({}), "length")] {
            let mut stream = Stream::default();
            stream.push(first)?;
            stream.push(&end.to_string())?;
            let other = json!({"choices": [{"index": 0, "delta": delta, "finish_reason": reason}]});
            assert!(stream.push(&other.to_string()).is_err());
        }
    }
    Ok(())
}

#[tokio::test]
async fn done_requires_a_finished_choice_and_never_clears_an_error() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let trace = Trace::open(&dir.path().join("trace.jsonl"))?;
    for (bytes, expected) in [
        (&b"data: [DONE]\n\n"[..], "finish reason"),
        (
            b"data: {\"choices\":[{\"delta\":{\"content\":\"cut\"}}]}\n\n",
            "finish reason",
        ),
        (
            b"data: {\"error\":{\"message\":\"busy\"}}\n\ndata: [DONE]\n\n",
            "busy",
        ),
        (
            b"data: {\"error\":{\"code\":\"context_length_exceeded\"}}\n\n",
            "context_length_exceeded",
        ),
        (
            b"data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"content_filter\"}]}\n\n",
            "content_filter",
        ),
        (
            b"data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"unknown\"}]}\n\n",
            "finish reason",
        ),
    ] {
        let model = Model::on_wire(
            Wire::Chat,
            vec![Reply::Stream {
                bytes,
                hold_open: false,
            }],
            false,
        )
        .await;
        let error = model
            .client
            .complete(&json!({}), &trace, "t", None)
            .await
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error:#}");
        assert_eq!(
            error.is::<ContextLengthExceeded>(),
            expected == "context_length_exceeded"
        );
        model.finish().await;
    }
    Ok(())
}

#[test]
fn an_unindexed_continuation_needs_one_unambiguous_call() -> Result<()> {
    let start = json!({"id": "a", "function": {"name": "read", "arguments": "{"}});
    let mut stream = Stream::default();
    let first = json!({"choices": [{"delta": {"tool_calls": [start]}}]});
    let last = json!({"choices": [{
        "delta": {"tool_calls": [{"function": {"arguments": "}"}}]},
        "finish_reason": "tool_calls",
    }]});
    stream.push(&first.to_string())?;
    stream.push(&last.to_string())?;
    let Attempt::Done(result) = stream.finish()? else {
        panic!("expected completed call")
    };
    assert_eq!(result.items, [call("a", "read")]);

    let mut stream = Stream::default();
    stream.push(&first.to_string())?;
    let second = json!({"id": "b", "function": {"name": "read", "arguments": "{"}});
    stream.push(&json!({"choices": [{"delta": {"tool_calls": [second]}}]}).to_string())?;
    assert!(stream.push(&last.to_string()).is_err());
    Ok(())
}

fn finished(text: &str, names: &[&str], stop: &str) -> Result<Vec<Item>> {
    let schema = json!({"type": "object", "properties": {"note": {"type": "string"}},
                        "required": ["note"], "additionalProperties": false});
    let tools: Vec<Value> = names
        .iter()
        .map(|name| json!({"type": "function", "function": {"name": name, "parameters": schema}}))
        .collect();
    let mut stream = Stream::new(&json!({"tools": tools}));
    stream.push(
        &json!({"choices": [{"delta": {"content": text}, "finish_reason": stop}]}).to_string(),
    )?;
    let Attempt::Done(result) = stream.finish()? else {
        panic!("expected a finished reply")
    };
    Ok(result.items)
}

#[test]
fn a_message_that_is_exactly_one_written_call_becomes_that_call() -> Result<()> {
    let note = r#"{"note":"For all n, n + 0 = n."}"#;
    let expected = |name: &str| Item::FunctionCall {
        call_id: "text-call".into(),
        name: name.into(),
        arguments: note.into(),
        rest: Map::new(),
    };
    let named = format!(r#"{{"name": "finish_report", "arguments": {note}}}"#);
    for (text, names) in [
        (
            format!("<tool_calls>\n{named}\n</tool_calls>"),
            vec!["read", "finish_report"],
        ),
        (format!("<tool_calls>\n{named}"), vec!["finish_report"]),
        (named.clone(), vec!["read", "finish_report"]),
        (format!("\n{note}\n"), vec!["finish_report"]),
    ] {
        assert_eq!(
            finished(&text, &names, "stop")?,
            [expected("finish_report")],
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn prose_or_a_near_miss_stays_text() -> Result<()> {
    let note = r#"{"note":"For all n."}"#;
    for (text, names) in [
        (format!("Here is my report: {note}"), vec!["finish_report"]),
        (
            format!(r#"{{"name": "submit", "arguments": {note}}}"#),
            vec!["finish_report"],
        ),
        (
            r#"{"name": "finish_report", "arguments": "{}"}"#.to_string(),
            vec!["finish_report"],
        ),
        (
            format!(r#"{{"name": "finish_report", "arguments": {note}, "id": 1}}"#),
            vec!["finish_report"],
        ),
        (note.to_owned(), vec!["read", "finish_report"]),
        (
            format!("<tool_calls>{note}</tool_calls>"),
            vec!["finish_report"],
        ),
        (
            r#"{"note":"For all n.","verdict":"faithful"}"#.to_owned(),
            vec!["finish_report"],
        ),
        (
            r#"{"summary":"For all n."}"#.to_owned(),
            vec!["finish_report"],
        ),
        (r#"["For all n."]"#.to_owned(), vec!["finish_report"]),
        (note.to_owned(), vec![]),
    ] {
        assert_eq!(
            finished(&text, &names, "stop")?,
            [Item::assistant(text.clone())],
            "{text}"
        );
    }
    // A clipped reply is never completed into a call.
    let clipped = finished(note, &["finish_report"], "length")?;
    assert_eq!(clipped, [Item::assistant(note.to_owned())]);
    Ok(())
}
