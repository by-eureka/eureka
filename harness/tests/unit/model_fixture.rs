use super::responses::{Auth, Client, ModelConfig, Wire};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    task::JoinHandle,
};

pub(crate) enum Reply {
    ForRequest(fn(&Value) -> Vec<Value>),
    Items(Vec<Value>),
    Terminal(&'static str, Vec<Value>, Value),
    Events(Vec<Value>),
    DisconnectBeforeHeaders,
    Stream {
        bytes: &'static [u8],
        hold_open: bool,
    },
    Http(&'static str, Value),
    Redirect {
        location: String,
        expected_header: &'static str,
    },
    ContextLimit,
    Wait(tokio::sync::oneshot::Sender<()>),
    /// Promise a longer JSON body than this and close the connection.
    Truncated(&'static str),
}

fn stream(terminal: &str, items: Vec<Value>, mut data: Value) -> String {
    data["usage"] = json!({"input_tokens":11,"output_tokens":7});
    let mut events = String::new();
    for item in items {
        let event = json!({"type":"response.output_item.done","item":item});
        events.push_str(&format!("data: {event}\n\n"));
    }
    let event = json!({"type":terminal,"response":data});
    events.push_str(&format!("data: {event}\n\n"));
    events
}

pub(crate) fn call(name: &str, id: &str, args: Value) -> Value {
    json!({"type":"function_call","call_id":id,"name":name,"arguments":args.to_string()})
}
pub(crate) fn message(text: &str) -> Value {
    json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]})
}

/// Render one complete tool turn on the selected API. The default Responses
/// fixture also reports seven output tokens per turn.
pub(crate) fn tool_turn(wire: Wire, calls: Vec<Value>) -> Reply {
    match wire {
        Wire::Responses => Reply::Items(calls),
        Wire::Chat => {
            let tools: Vec<_> = calls
                .iter()
                .enumerate()
                .map(|(index, call)| {
                    json!({
                        "index": index,
                        "id": call["call_id"],
                        "type": "function",
                        "function": {"name": call["name"], "arguments": call["arguments"]},
                    })
                })
                .collect();
            Reply::Events(vec![json!({
                "choices": [{"delta": {"tool_calls": tools}, "finish_reason": "tool_calls"}],
                "usage": {"completion_tokens": 7},
            })])
        }
        Wire::Converse => {
            let content: Vec<_> = calls
                .iter()
                .map(|call| {
                    let args: Value =
                        serde_json::from_str(call["arguments"].as_str().unwrap()).unwrap();
                    json!({"toolUse": {
                        "toolUseId": call["call_id"], "name": call["name"], "input": args,
                    }})
                })
                .collect();
            Reply::Http(
                "200 OK",
                json!({
                    "output": {"message": {"role": "assistant", "content": content}},
                    "stopReason": "tool_use",
                    "usage": {"outputTokens": 7},
                }),
            )
        }
    }
}

pub(crate) struct Model {
    pub(crate) client: Client,
    server: JoinHandle<Vec<Value>>,
}

pub(crate) fn config(wire: Wire) -> ModelConfig {
    ModelConfig {
        base_url: "http://127.0.0.1:1/v1".into(),
        auth: Auth::Bearer("fixture".into()),
        wire,
        model: "proof-model".into(),
        effort: "low".into(),
        max_output_tokens: 16384,
        logprobs: false,
        idle_timeout: Duration::from_secs(5),
        max_attempts: 1,
    }
}

impl Model {
    pub(crate) async fn new(replies: Vec<Reply>, logprobs: bool) -> Self {
        Self::on_wire(Wire::Responses, replies, logprobs).await
    }

    pub(crate) async fn on_wire(wire: Wire, replies: Vec<Reply>, logprobs: bool) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for reply in replies {
                let (socket, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(socket);
                let mut length = None;
                let mut headers = Vec::new();
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                let path = match wire {
                    Wire::Responses => "responses",
                    Wire::Chat => "chat/completions",
                    Wire::Converse => "model/proof-model/converse",
                };
                assert_eq!(line, format!("POST /v1/{path} HTTP/1.1\r\n"));
                loop {
                    line.clear();
                    assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    headers.push(line.trim_end().to_owned());
                    if let Some((name, value)) = line.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        length = Some(value.trim().parse::<usize>().unwrap());
                    }
                }
                let mut body = vec![0; length.unwrap()];
                reader.read_exact(&mut body).await.unwrap();
                requests.push(serde_json::from_slice(&body).unwrap());
                let (status, mime, response) = match reply {
                    Reply::ForRequest(answer) => ("200 OK", "text/event-stream", stream("response.completed", answer(requests.last().unwrap()), json!({}))),
                    Reply::DisconnectBeforeHeaders => continue,
                    Reply::Events(events) => ("200 OK", "text/event-stream", events.iter().map(|event| format!("data: {event}\n\n")).collect()),
                    Reply::Http(status, body) => (status, "application/json", body.to_string()),
                    Reply::Redirect {location, expected_header} => {
                        assert!(headers.iter().any(|header| header == expected_header));
                        reader.get_mut().write_all(format!(
                            "HTTP/1.1 307 Temporary Redirect\r\nLocation: {location}\r\nContent-Length: 11\r\nConnection: close\r\n\r\nroute moved"
                        ).as_bytes()).await.unwrap();
                        continue;
                    }
                    Reply::ContextLimit => ("400 Bad Request", "application/json",
                        json!({"error":{"code":"context_length_exceeded","message":"input is too long"}}).to_string()),
                    Reply::Items(items) => ("200 OK", "text/event-stream", stream("response.completed", items, json!({}))),
                    Reply::Terminal(event, items, data) => ("200 OK", "text/event-stream", stream(event, items, data)),
                    Reply::Stream {bytes, hold_open} => {
                        reader.get_mut().write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").await.unwrap();
                        reader.get_mut().write_all(bytes).await.unwrap();
                        if hold_open {
                            assert_eq!(reader.read(&mut [0]).await.unwrap(), 0);
                        }
                        continue;
                    }
                    Reply::Truncated(partial) => {
                        reader.get_mut().write_all(format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{partial}",
                            partial.len() + 64
                        ).as_bytes()).await.unwrap();
                        continue;
                    }
                    Reply::Wait(started) => {
                        started.send(()).unwrap();
                        assert_eq!(reader.read(&mut [0]).await.unwrap(), 0, "the cancelled request must close");
                        continue;
                    }
                };
                let http = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                    response.len()
                );
                reader.get_mut().write_all(http.as_bytes()).await.unwrap();
            }
            requests
        });
        let client = Client::new(ModelConfig {
            base_url: url,
            logprobs,
            ..config(wire)
        })
        .unwrap();
        Self { client, server }
    }
    pub(crate) async fn finish(self) -> Vec<Value> {
        tokio::time::timeout(Duration::from_secs(5), self.server)
            .await
            .expect("unused scripted model response")
            .unwrap()
    }
}
