use bytes::Bytes;
use futures_util::{StreamExt, stream};
use ncore::core::ir::{Accumulator, Block, Message, Request, Role, Tool, ToolDef, ToolResult};
use ncore::rt::{BoxFuture, boxed};
use ncore::{
    Agent, CancelToken, Core, GenerateOptions, HttpRequest, HttpResponse, RunOptions, RunStop,
    Tools, Transport, TransportError,
};
use ncore_claudeaccchat::{ClaudeAccChat, Credentials, MemoryStore};
use ncore_tokio::TokioClock;
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

const ORG: &str = "01234567-89ab-4cde-8fab-0123456789ab";

fn credentials() -> Credentials {
    Credentials {
        cookie: "sessionKey=private-secret".into(),
        organization: ORG.into(),
    }
}
fn frame(v: Value) -> String {
    format!("event: {}\ndata: {v}\n\n", v["type"].as_str().unwrap())
}
fn start() -> Value {
    json!({"type":"message_start","message":{"id":"native","role":"assistant","model":"fixture","content":[]}})
}
fn text_end(text: &str) -> String {
    [
        json!({"type":"content_block_start","index":7,"content_block":{"type":"text","text":""}}),
        json!({"type":"content_block_delta","index":7,"delta":{"type":"text_delta","text":text}}),
        json!({"type":"content_block_stop","index":7}),
        json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
        json!({"type":"message_stop"}),
    ]
    .into_iter()
    .map(frame)
    .collect()
}

#[derive(Default)]
struct Mock {
    seen: Mutex<Vec<HttpRequest>>,
    posted: Arc<AtomicBool>,
    tools: bool,
    dynamic: bool,
    truncate: bool,
    status: u16,
    sse_rate: bool,
    cleanup_block: AtomicBool,
}

impl Transport for Mock {
    fn send(&self, req: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, TransportError>> {
        self.seen.lock().unwrap().push(req.clone());
        boxed(async move {
            if req.url.ends_with("/tool_result") {
                let v: Value = serde_json::from_slice(&req.body).unwrap();
                assert_eq!(v["tool_use_id"], "toolu_fixture");
                assert_eq!(v["content"][0]["text"], "42");
                assert!(
                    !self.posted.swap(true, Ordering::SeqCst),
                    "tool result posted twice"
                );
                return Ok(HttpResponse {
                    status: 200,
                    headers: vec![],
                    body: Box::pin(stream::empty()),
                });
            }
            if req.method == "DELETE" {
                if self.cleanup_block.load(Ordering::SeqCst) {
                    return futures_util::future::pending().await;
                }
                return Ok(HttpResponse {
                    status: 200,
                    headers: vec![],
                    body: Box::pin(stream::empty()),
                });
            }
            let status = if self.status == 0 { 200 } else { self.status };
            let mut initial = frame(start());
            if self.sse_rate {
                initial.push_str(&frame(json!({"type":"error","error":{"type":"rate_limit_error","message":"rate limit"}})));
            }

            let native = self.tools
                && (!self.dynamic
                    || self
                        .seen
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|r| r.url.ends_with("/completion2"))
                        .count()
                        == 1);
            if native {
                initial.push_str(&frame(json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}})));
                initial.push_str(&frame(json!({"type":"content_block_stop","index":0})));
                for v in [
                    json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"tool_search","id":"builtin","input":{},"integration_name":"Tool Search"}}),
                    json!({"type":"content_block_stop","index":1}),
                    json!({"type":"content_block_start","index":3,"content_block":{"type":"tool_use","name":"nabu_claudeaccchat:add","id":"toolu_fixture","input":{},"integration_name":"nabu_claudeaccchat"}}),
                    json!({"type":"content_block_delta","index":3,"delta":{"type":"input_json_delta","partial_json":"{\"a\":17,\"b\":25}"}}),
                    json!({"type":"content_block_stop","index":3}),
                ] {
                    initial.push_str(&frame(v));
                }
            } else if !self.truncate {
                initial.push_str(&text_end("OK"));
            }
            let parts: Vec<Bytes> = initial
                .as_bytes()
                .chunks(3)
                .map(Bytes::copy_from_slice)
                .collect();
            let posted = self.posted.clone();
            let tail = native.then(|| text_end("42"));
            let stream = stream::iter(parts.into_iter().map(Ok)).chain(stream::once(async move {
                if let Some(tail) = tail {
                    if !posted.load(Ordering::SeqCst) {
                        return Err(TransportError::new(
                            "polled past the tool pause before posting its result",
                        ));
                    }
                    Ok(Bytes::from(tail))
                } else {
                    Ok(Bytes::new())
                }
            }));
            Ok(HttpResponse {
                status,
                headers: vec![("content-type".into(), "text/event-stream".into())],
                body: Box::pin(stream),
            })
        })
    }
}

fn setup(mock: Arc<Mock>) -> (Core, Arc<ClaudeAccChat>, ncore::Endpoint) {
    let plugin = Arc::new(ClaudeAccChat::new(
        Arc::new(MemoryStore::new(credentials())),
        mock.clone(),
    ));
    let endpoint = ClaudeAccChat::endpoint().with_plugin(plugin.clone());
    (Core::builder(mock).build(), plugin, endpoint)
}

fn request(tools: bool) -> Request {
    Request {
        model: "fixture".into(),
        max_tokens: Some(1024),
        stream: true,
        messages: vec![Message::new(
            Role::User,
            vec![Block::text("Use add for 17+25")],
        )],
        tools: if tools { definitions() } else { vec![] },
        ..Default::default()
    }
}
fn options(key: &str) -> GenerateOptions {
    GenerateOptions {
        headers: vec![ClaudeAccChat::session(key)],
        ..Default::default()
    }
}
fn definitions() -> Vec<ToolDef> {
    vec![ToolDef::Function(Tool {
        name: "add".into(),
        description: Some("Add integers".into()),
        schema: json!({"type":"object","properties":{"a":{"type":"integer"},"b":{"type":"integer"}},"required":["a","b"]}),
        strict: None,
        cache: None,
        ext: Default::default(),
    })]
}
struct Adder;
impl Tools for Adder {
    fn definitions(&self) -> Vec<ToolDef> {
        definitions()
    }
    fn call<'a>(
        &'a self,
        call: &'a ncore::core::ir::ToolCall,
        _: &'a CancelToken,
    ) -> BoxFuture<'a, ToolResult> {
        boxed(async move {
            assert_eq!(call.name, "add");
            assert_eq!(
                serde_json::from_str::<Value>(&call.args).unwrap(),
                json!({"a":17,"b":25})
            );
            ToolResult {
                call_id: call.id.clone(),
                name: Some(call.name.clone()),
                content: vec![Block::text("42")],
                is_error: false,
                cache: None,
            }
        })
    }
}

#[tokio::test]
async fn native_tool_pause_runs_through_real_core_agent() {
    let mock = Arc::new(Mock {
        tools: true,
        ..Default::default()
    });
    let (core, plugin, endpoint) = setup(mock.clone());
    let tools = Adder;
    let agent = Agent::new(&core, &endpoint, Arc::new(TokioClock)).tools(&tools);
    let mut run = agent.run(
        request(false),
        RunOptions {
            generate: options("agent"),
            restart_streams: false,
            ..Default::default()
        },
    );
    let mut done = None;
    while let Some(event) = run.next().await {
        if let ncore::LoopEvent::Done(output) = event {
            done = Some(output);
        }
    }
    let output = done.unwrap();
    assert!(
        matches!(output.stop, RunStop::Finished(_)),
        "{:?}",
        output.stop
    );
    assert_eq!(output.steps, 2);
    assert!(mock.posted.load(Ordering::SeqCst));
    assert_eq!(
        mock.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.url.ends_with("/completion2"))
            .count(),
        1
    );
    plugin.close_session("agent").await.unwrap();
}

#[tokio::test]
async fn nonstream_and_rewritten_history_are_explicit() {
    let mock = Arc::new(Mock::default());
    let (core, plugin, endpoint) = setup(mock);
    let mut req = request(false);
    req.stream = false;
    let mut gen_ = core
        .generate(&endpoint, &req, &options("plain"), &CancelToken::new())
        .await
        .unwrap();
    while let Some(event) = gen_.next().await {
        event.unwrap();
    }
    let response = gen_.take_response().unwrap();
    assert!(matches!(&response.content[0],Block::Text { text, .. } if text=="OK"));
    req.messages[0] = Message::new(Role::User, vec![Block::text("rewritten")]);
    let result = core
        .generate(&endpoint, &req, &options("plain"), &CancelToken::new())
        .await;
    assert!(result.is_err());
    plugin.close_session("plain").await.unwrap();
}

#[tokio::test]
async fn dropped_or_truncated_stream_is_not_replayed() {
    for truncated in [false, true] {
        let mock = Arc::new(Mock {
            truncate: truncated,
            ..Default::default()
        });
        let (core, plugin, endpoint) = setup(mock.clone());
        let mut generation = core
            .generate(
                &endpoint,
                &request(false),
                &options("cancel"),
                &CancelToken::new(),
            )
            .await
            .unwrap();
        if truncated {
            let mut acc = Accumulator::new();
            let mut failed = false;
            while let Some(event) = generation.next().await {
                match event {
                    Ok(event) => acc.push(&event),
                    Err(_) => {
                        failed = true;
                        break;
                    }
                }
            }
            assert!(failed);
        }
        drop(generation);
        assert!(
            core.generate(
                &endpoint,
                &request(false),
                &options("cancel"),
                &CancelToken::new()
            )
            .await
            .is_err()
        );
        assert_eq!(mock.seen.lock().unwrap().len(), 1);
        plugin.close_session("cancel").await.unwrap();
    }
}

#[tokio::test]
async fn same_session_concurrency_and_http_errors_do_not_retry() {
    let mock = Arc::new(Mock::default());
    let (core, plugin, endpoint) = setup(mock.clone());
    let generation = core
        .generate(
            &endpoint,
            &request(false),
            &options("busy"),
            &CancelToken::new(),
        )
        .await
        .unwrap();
    assert!(
        core.generate(
            &endpoint,
            &request(false),
            &options("busy"),
            &CancelToken::new()
        )
        .await
        .is_err()
    );
    drop(generation);
    plugin.close_session("busy").await.unwrap();
    let mock = Arc::new(Mock {
        status: 429,
        ..Default::default()
    });
    let (core, plugin, endpoint) = setup(mock.clone());
    assert!(
        core.generate(
            &endpoint,
            &request(false),
            &options("rate"),
            &CancelToken::new()
        )
        .await
        .is_err()
    );
    assert!(
        core.generate(
            &endpoint,
            &request(false),
            &options("rate"),
            &CancelToken::new()
        )
        .await
        .is_err()
    );
    assert_eq!(mock.seen.lock().unwrap().len(), 1);
    plugin.close_session("rate").await.unwrap();
}

#[test]
fn credentials_debug_and_header_validation() {
    assert!(!format!("{:?}", credentials()).contains("private-secret"));
    let mut creds = credentials();
    creds.cookie.push_str("\r\nInjected: header");
    assert!(creds.validate().is_err());
}

#[tokio::test]
async fn cancelled_cleanup_can_be_retried_explicitly() {
    let mock = Arc::new(Mock::default());
    let (core, plugin, endpoint) = setup(mock.clone());
    let generation = core
        .generate(
            &endpoint,
            &request(false),
            &options("close"),
            &CancelToken::new(),
        )
        .await
        .unwrap();
    drop(generation);
    mock.cleanup_block.store(true, Ordering::SeqCst);
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(5),
            plugin.close_session("close")
        )
        .await
        .is_err()
    );
    mock.cleanup_block.store(false, Ordering::SeqCst);
    plugin.close_session("close").await.unwrap();
}

#[tokio::test]
async fn wrong_tool_result_is_rejected_before_network_write() {
    let mock = Arc::new(Mock {
        tools: true,
        ..Default::default()
    });
    let (core, plugin, endpoint) = setup(mock.clone());
    let mut req = request(true);
    let mut generation = core
        .generate(
            &endpoint,
            &req,
            &options("wrong-result"),
            &CancelToken::new(),
        )
        .await
        .unwrap();
    let mut acc = Accumulator::new();
    while let Some(event) = generation.next().await {
        acc.push(&event.unwrap());
    }
    let response = generation.take_response().unwrap_or_else(|| acc.finish());
    req.messages
        .push(Message::new(Role::Assistant, response.content));
    req.messages.push(Message::new(
        Role::User,
        vec![Block::ToolResult(ToolResult {
            call_id: "toolu_unrelated".into(),
            name: Some("add".into()),
            content: vec![Block::text("42")],
            is_error: false,
            cache: None,
        })],
    ));
    assert!(
        core.generate(
            &endpoint,
            &req,
            &options("wrong-result"),
            &CancelToken::new()
        )
        .await
        .is_err()
    );
    assert!(!mock.posted.load(Ordering::SeqCst));
    plugin.close_session("wrong-result").await.unwrap();
}

#[tokio::test]
async fn changed_tools_migrate_completed_results_without_reexecuting() {
    let mock = Arc::new(Mock {
        tools: true,
        dynamic: true,
        ..Default::default()
    });
    let plugin = Arc::new(ClaudeAccChat::with_config(
        Arc::new(MemoryStore::new(credentials())),
        mock.clone(),
        ncore_claudeaccchat::Config {
            replay_history: true,
            ..Default::default()
        },
    ));
    let endpoint = ClaudeAccChat::endpoint().with_plugin(plugin.clone());
    let core = Core::builder(mock.clone()).build();
    let mut req = request(true);
    let mut first = core
        .generate(&endpoint, &req, &options("dynamic"), &CancelToken::new())
        .await
        .unwrap();
    let mut acc = Accumulator::new();
    while let Some(event) = first.next().await {
        acc.push(&event.unwrap());
    }
    let response = first.take_response().unwrap_or_else(|| acc.finish());
    req.messages
        .push(Message::new(Role::Assistant, response.content));
    req.messages.push(Message::new(
        Role::User,
        vec![Block::ToolResult(ToolResult {
            call_id: "toolu_fixture".into(),
            name: None,
            content: vec![Block::text("42")],
            is_error: false,
            cache: None,
        })],
    ));
    req.tools.push(ToolDef::Function(Tool {
        name: "new_tool".into(),
        description: Some("Newly loaded".into()),
        schema: json!({"type":"object","properties":{}}),
        strict: None,
        cache: None,
        ext: Default::default(),
    }));
    let mut second = core
        .generate(&endpoint, &req, &options("dynamic"), &CancelToken::new())
        .await
        .unwrap();
    while let Some(event) = second.next().await {
        event.unwrap();
    }
    {
        let seen = mock.seen.lock().unwrap();
        let completions: Vec<_> = seen
            .iter()
            .filter(|r| r.url.ends_with("/completion2"))
            .collect();
        assert_eq!(completions.len(), 2);
        assert!(!seen.iter().any(|r| r.url.ends_with("/tool_result")));
        let body: Value = serde_json::from_slice(&completions[1].body).unwrap();
        assert!(body["prompt"].as_str().unwrap().contains("42"));
        assert!(
            body["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == "new_tool")
        );
    }
    plugin.close_session("dynamic").await.unwrap();
}

#[tokio::test]
async fn quota_refusals_remain_provider_errors_for_host_routing() {
    for (status, sse_rate, expected) in [
        (429, false, ncore::core::ErrorKind::RateLimited),
        (401, false, ncore::core::ErrorKind::Auth),
        (0, true, ncore::core::ErrorKind::RateLimited),
    ] {
        let mock = Arc::new(Mock {
            status,
            sse_rate,
            ..Default::default()
        });
        let (core, plugin, endpoint) = setup(mock);
        let error = match core
            .generate(
                &endpoint,
                &request(false),
                &options("quota-error"),
                &CancelToken::new(),
            )
            .await
        {
            Err(error) => error,
            Ok(mut generation) => loop {
                match generation.next().await {
                    Some(Err(e)) => break e,
                    Some(Ok(_)) => {}
                    None => panic!("quota refusal was lost"),
                }
            },
        };
        assert!(
            matches!(error,ncore::Error::Provider(ref e) if e.kind==expected),
            "{error:?}"
        );
        assert!(
            core.generate(
                &endpoint,
                &request(false),
                &options("quota-error"),
                &CancelToken::new()
            )
            .await
            .is_err(),
            "failed session was implicitly reusable"
        );
        plugin.close_session("quota-error").await.unwrap();
    }
}
