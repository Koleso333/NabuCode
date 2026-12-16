use std::sync::{Arc, Mutex};
use std::sync::atomic::Ordering;
use nabu_protocol::{Event, ModelRef};
use nabu_route::types::AccountStatus;
use nabu_route::testing::*;
use nabu_route::{BoxFuture, boxed};
use serde_json::{Value, json};
use futures_util::{StreamExt, stream};
#[tokio::test]
#[ignore = "uses the authorized Claude profile, real nabu-server sessions and native file tools"]
async fn live_server_cookie_tools_history_and_restart() {
    use nabu_protocol::{
        Message, Part, Prompt, PromptPart, Reply, Request, SessionStatus, ToolState,
    };
    use std::time::Duration;
    let script = "import sqlite3,pathlib,os; p=pathlib.Path(os.environ.get('NABU_CLAUDEACCCHAT_PROFILE',r'X:\\src\\claude-desktop-patched\\profiles\\code-tab-ui-v1\\UserData'))/'Network'/'Cookies'; c=sqlite3.connect(p.as_uri()+'?mode=ro',uri=True); r=c.execute(\"select name,value from cookies where host_key in ('.claude.ai','claude.ai') and length(value)>0\").fetchall(); print('; '.join(k+'='+v for k,v in r))";
    let imported = std::process::Command::new("python")
        .args(["-c", script])
        .output()
        .unwrap();
    assert!(
        imported.status.success(),
        "profile import failed: {}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let cookie = String::from_utf8(imported.stdout).unwrap();
    let root = std::env::temp_dir().join(format!(
        "nabu-claudeaccchat-live-{}",
        new_key()
    ));
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let nonce = new_key();
    std::fs::write(project.join("fixture.txt"), &nonce).unwrap();
    let server = crate::Server::new(&root.join("data"));
    server
        .handle(Request::ProviderImportCookies {
            provider: ID.into(),
            cookie,
        })
        .await
        .unwrap();
    assert!(!server.router.chat_accounts().provider().unwrap().models.is_empty());
    let Reply::Session(session) = server
        .handle(Request::SessionCreate {
            directory: project.to_string_lossy().into_owned(),
            temporary: false,
            tools: Some(vec!["read".into(), "write".into()]),
            chrome: None,
        })
        .await
        .unwrap()
    else {
        panic!("session missing")
    };
    let model = ModelRef {
        provider_id: ID.into(),
        model_id: "claude-haiku-5-5".into(),
        variant: None,
        fast: false,
    };
    async fn turn(server: &crate::Server, session: &str, model: &ModelRef, text: &str) {
        let mut events = server.subscribe();
        server
            .handle(Request::SessionPrompt(Prompt {
                session_id: session.into(),
                message_id: format!("msg_{}", new_key()),
                agent: "build".into(),
                model: model.clone(),
                parts: vec![PromptPart::Text {
                    id: format!("prt_{}", new_key()),
                    text: text.into(),
                }],
            }))
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(180), async {
            loop {
                match events.recv().await.unwrap() {
                    Event::MessageUpdated {
                        message: Message::Assistant(message),
                        ..
                    } if message.session_id == session => assert!(
                        message.error.is_none(),
                        "server generation failed: {:?}",
                        message.error
                    ),
                    Event::SessionStatus {
                        session_id,
                        status: SessionStatus::Idle,
                        ..
                    } if session_id == session => break,
                    _ => {}
                }
            }
        })
        .await
        .expect("server turn timed out");
    }
    turn(&server, &session.id, &model, "Use read to read fixture.txt. Then use write to create result.txt containing exactly the contents of fixture.txt followed by |OK, without a newline. Do not change fixture.txt. Finally reply DONE.").await;
    assert_eq!(
        std::fs::read_to_string(project.join("result.txt")).unwrap(),
        format!("{nonce}|OK")
    );
    let messages = server.sessions.messages(&session.id).unwrap();
    let count = messages
        .iter()
        .flat_map(|m| &m.parts)
        .filter(|p| matches!(p, Part::Tool(t) if matches!(t.state, ToolState::Completed { .. })))
        .count();
    assert!(count >= 2, "native server tools did not complete");
    assert!(
        !server.router.chat_accounts().quota().is_empty(),
        "SSE quota was not captured"
    );
    drop(server);
    let reloaded = crate::Server::new(&root.join("data"));
    reloaded.router.chat_accounts().check_all().await;
    assert!(
        !reloaded.router.chat_accounts().quota().is_empty(),
        "quota did not persist"
    );
    turn(&reloaded, &session.id, &model, "Without calling tools, what exact contents did you put in result.txt? Reply with only those contents.").await;
    let messages = reloaded.sessions.messages(&session.id).unwrap();
    let text: String = messages
        .last()
        .unwrap()
        .parts
        .iter()
        .filter_map(|p| {
            if let Part::Text(t) = p {
                Some(t.text.as_str())
            } else {
                None
            }
        })
        .collect();
    assert!(
        text.contains(&format!("{nonce}|OK")),
        "history did not survive restart"
    );
    let image = BLUE_PNG;
    std::fs::write(project.join("color.png"), image).unwrap();
    turn(&reloaded, &session.id, &model, "Use read to open color.png. What is its dominant color? Reply only the English color name.").await;
    let messages = reloaded.sessions.messages(&session.id).unwrap();
    assert!(
        messages
            .last()
            .unwrap()
            .parts
            .iter()
            .any(|p| matches!(p,Part::Text(t) if t.text.to_lowercase().contains("blue"))),
        "native read image was not understood"
    );
    let Reply::Session(web_session) = reloaded
        .handle(Request::SessionCreate {
            directory: project.to_string_lossy().into_owned(),
            temporary: true,
            tools: None,
            chrome: None,
        })
        .await
        .unwrap()
    else {
        panic!("session missing")
    };
    let mut effort_model = model.clone();
    effort_model.variant = Some("low".into());
    turn(&reloaded,&web_session.id,&effort_model,"First load the fetch tool with tools. Then use fetch to read https://example.com . Reply with the title of that page.").await;
    let web_messages = reloaded.sessions.messages(&web_session.id).unwrap();
    assert!(web_messages.iter().flat_map(|m|&m.parts).any(|p|matches!(p,Part::Tool(t) if t.tool=="fetch" && matches!(t.state,ToolState::Completed {..}))),"deferred fetch did not complete");
    println!(
        "ClaudeAccChat: cookie import, native read/write, persisted cookies and history after restart passed"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[derive(Default)]
struct FailoverMock {
    completions: Mutex<Vec<String>>,
    posted: Mutex<usize>,
    marker: String,
    all_limited: bool,
}
impl Transport for FailoverMock {
    fn send(&self, req: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, TransportError>> {
        boxed(async move {
            let account = req
                .headers
                .iter()
                .find(|(k, _)| k == "cookie")
                .unwrap()
                .1
                .clone();
            if req.method == "DELETE" {
                return Ok(HttpResponse {
                    status: 200,
                    headers: vec![],
                    body: Box::pin(stream::empty()),
                });
            }
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            if req.url.ends_with("/tool_result") {
                *self.posted.lock().unwrap() += 1;
                assert!(body["content"].to_string().contains(&self.marker));
                return Ok(HttpResponse {
                    status: 429,
                    headers: vec![],
                    body: Box::pin(stream::once(async { Ok("{}".into()) })),
                });
            }
            assert!(req.url.ends_with("/completion2"));
            self.completions.lock().unwrap().push(account.clone());
            if account.contains("sessionKey=a") {
                return Ok(HttpResponse {
                    status: 429,
                    headers: vec![],
                    body: Box::pin(stream::once(async { Ok("{}".into()) })),
                });
            }
            let mut frames =
                vec![json!({"type":"message_start","message":{"role":"assistant","content":[]}})];
            if account.contains("sessionKey=b") {
                frames.extend([json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"read-once","name":"nabu_claudeaccchat:read","integration_name":"nabu_claudeaccchat","input":{}}}),
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"fixture.txt\"}"}}),json!({"type":"content_block_stop","index":0})]);
            } else {
                assert!(
                    body["prompt"].as_str().unwrap().contains(&self.marker),
                    "new account lost completed tool result"
                );
                if self.all_limited {
                    return Ok(HttpResponse {
                        status: 429,
                        headers: vec![],
                        body: Box::pin(stream::once(async { Ok("{}".into()) })),
                    });
                }
                frames.extend([json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"RECOVERED"}}),json!({"type":"content_block_stop","index":0}),json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),json!({"type":"message_stop"})]);
            }
            let bytes: Vec<_> = frames
                .into_iter()
                .map(|v| {
                    Ok(format!("event: {}\ndata: {v}\n\n", v["type"].as_str().unwrap()).into())
                })
                .collect();
            Ok(HttpResponse {
                status: 200,
                headers: vec![("content-type".into(), "text/event-stream".into())],
                body: Box::pin(stream::iter(bytes).chain(stream::pending())),
            })
        })
    }
}

#[tokio::test]
async fn server_failover_carries_completed_tools_to_next_account() {
    run_failover_fixture(false).await;
}
#[tokio::test]
async fn server_failover_stops_when_every_account_is_limited() {
    run_failover_fixture(true).await;
}
async fn run_failover_fixture(all_limited: bool) {
    use nabu_protocol::{Part, Prompt, PromptPart, Reply, Request, SessionStatus, ToolState};
    let root = std::env::temp_dir().join(format!(
        "nabu-chat-failover-{}",
        new_key()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let marker = new_key();
    std::fs::write(root.join("fixture.txt"), &marker).unwrap();
    let mock = Arc::new(FailoverMock {
        marker,
        all_limited,
        ..Default::default()
    });
    let server = crate::Server::with_transport(
        &root.join("data"),
        Arc::new(nabu_route::testing::HyperTransport::new()),
        mock.clone(),
    );
    add_fixture(server.router.chat_accounts(), "a", Some(0.9));
    add_fixture(server.router.chat_accounts(), "b", Some(0.8));
    add_fixture(server.router.chat_accounts(), "c", Some(0.7));
    let Reply::Session(session) = server
        .handle(Request::SessionCreate {
            directory: root.to_string_lossy().into_owned(),
            temporary: false,
            tools: Some(vec!["read".into()]),
            chrome: None,
        })
        .await
        .unwrap()
    else {
        panic!("missing session")
    };
    let mut events = server.subscribe();
    server
        .handle(Request::SessionPrompt(Prompt {
            session_id: session.id.clone(),
            message_id: "msg_failover".into(),
            agent: "build".into(),
            model: ModelRef {
                provider_id: ID.into(),
                model_id: "fixture".into(),
                variant: None,
                fast: false,
            },
            parts: vec![PromptPart::Text {
                id: "prt_failover".into(),
                text: "Read fixture.txt and report it".into(),
            }],
        }))
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10),async {
        loop {if matches!(events.recv().await.unwrap(),Event::SessionStatus {session_id,status:SessionStatus::Idle,..} if session_id==session.id) {break;}}
    }).await.unwrap();
    let messages = server.sessions.messages(&session.id).unwrap();
    if all_limited {
        assert!(
            matches!(&messages.last().unwrap().info,nabu_protocol::Message::Assistant(m) if m.error.is_some()),
            "all exhausted accounts must end with the refusal"
        );
    } else {
        assert!(
            messages.iter().any(|m| m
                .parts
                .iter()
                .any(|p| matches!(p,Part::Text(t) if t.text=="RECOVERED"))),
            "failover did not finish: {:?}",
            messages.iter().map(|m| &m.info).collect::<Vec<_>>()
        );
    }
    assert_eq!(messages.iter().flat_map(|m|&m.parts).filter(|p|matches!(p,Part::Tool(t) if t.tool=="read" && matches!(t.state,ToolState::Completed {..}))).count(),1);
    assert_eq!(*mock.posted.lock().unwrap(), 1);
    assert_eq!(
        *mock.completions.lock().unwrap(),
        ["sessionKey=a", "sessionKey=b", "sessionKey=c"]
    );
    assert!(matches!(
        server.router.chat_accounts().list()[0].status,
        AccountStatus::Limit { .. }
    ));
    assert!(matches!(
        server.router.chat_accounts().list()[1].status,
        AccountStatus::Limit { .. }
    ));
    drop(server);
    std::fs::remove_dir_all(root).unwrap();
}

struct QueueMock {
    force: bool,
    during_tool: bool,
    entered: Arc<tokio::sync::Notify>,
    resume: Arc<tokio::sync::Notify>,
    requests: Mutex<Vec<Value>>,
    marker: String,
}
impl Transport for QueueMock {
    fn send(&self, req: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, TransportError>> {
        boxed(async move {
            if req.method == "DELETE" {
                return Ok(HttpResponse {
                    status: 200,
                    headers: vec![],
                    body: Box::pin(stream::empty()),
                });
            }
            assert!(
                req.url.ends_with("/completion2"),
                "unexpected request: {}",
                req.url
            );
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            let first = {
                let mut requests = self.requests.lock().unwrap();
                requests.push(body.clone());
                requests.len() == 1
            };
            let frame = |v: Value| format!("event: {}\ndata: {v}\n\n", v["type"].as_str().unwrap());
            let mut data =
                frame(json!({"type":"message_start","message":{"role":"assistant","content":[]}}));
            if first {
                if self.force && !self.during_tool {
                    data += &frame(
                        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                    );
                    data += &frame(
                        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"OLD_RESPONSE"}}),
                    );
                } else {
                    data += &frame(
                        json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"queued-read","name":"nabu_claudeaccchat:read","integration_name":"nabu_claudeaccchat","input":{}}}),
                    );
                    data += &frame(
                        json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"fixture.txt\"}"}}),
                    );
                }
                let entered = self.entered.clone();
                let resume = self.resume.clone();
                let stop = frame(json!({"type":"content_block_stop","index":0}));
                let tail = stream::once(async move {
                    entered.notify_one();
                    resume.notified().await;
                    Ok(stop.into())
                });
                return Ok(HttpResponse {
                    status: 200,
                    headers: vec![("content-type".into(), "text/event-stream".into())],
                    body: Box::pin(
                        stream::once(async move { Ok(data.into()) })
                            .chain(tail)
                            .chain(stream::pending()),
                    ),
                });
            }
            assert!(
                body["prompt"].as_str().unwrap().contains("USER_UPDATE"),
                "queued update missing"
            );
            assert!(
                body["prompt"]
                    .as_str()
                    .unwrap()
                    .contains(if self.force && !self.during_tool {
                        "OLD_RESPONSE"
                    } else if self.force {
                        "queued-read"
                    } else {
                        &self.marker
                    }),
                "completed context missing"
            );
            for v in [
                json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"FINISHED"}}),
                json!({"type":"content_block_stop","index":0}),
                json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
                json!({"type":"message_stop"}),
            ] {
                data += &frame(v);
            }
            Ok(HttpResponse {
                status: 200,
                headers: vec![("content-type".into(), "text/event-stream".into())],
                body: Box::pin(stream::once(async move { Ok(data.into()) })),
            })
        })
    }
}
#[tokio::test]
async fn queued_message_arrives_with_completed_native_tool_result() {
    run_queue_fixture(false, false).await;
}
#[tokio::test]
async fn forced_message_interrupts_native_stream_and_continues() {
    run_queue_fixture(true, false).await;
}
#[tokio::test]
async fn forced_message_interrupts_pending_native_tool_call() {
    run_queue_fixture(true, true).await;
}
async fn run_queue_fixture(force: bool, during_tool: bool) {
    use nabu_protocol::{Part, Prompt, PromptPart, Reply, Request, SessionStatus, ToolState};
    let root = std::env::temp_dir().join(format!(
        "nabu-chat-queue-{}",
        new_key()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let marker = new_key();
    std::fs::write(root.join("fixture.txt"), &marker).unwrap();
    let mock = Arc::new(QueueMock {
        force,
        during_tool,
        entered: Arc::default(),
        resume: Arc::default(),
        requests: Mutex::default(),
        marker,
    });
    let server = crate::Server::with_transport(
        &root.join("data"),
        Arc::new(nabu_route::testing::HyperTransport::new()),
        mock.clone(),
    );
    add_fixture(server.router.chat_accounts(), "queue", Some(0.9));
    let Reply::Session(session) = server
        .handle(Request::SessionCreate {
            directory: root.to_string_lossy().into_owned(),
            temporary: false,
            tools: Some(vec!["read".into()]),
            chrome: None,
        })
        .await
        .unwrap()
    else {
        panic!("session missing")
    };
    let prompt = |id: &str, text: &str| {
        Request::SessionPrompt(Prompt {
            session_id: session.id.clone(),
            message_id: id.into(),
            agent: "build".into(),
            model: ModelRef {
                provider_id: ID.into(),
                model_id: "fixture".into(),
                variant: None,
                fast: false,
            },
            parts: vec![PromptPart::Text {
                id: format!("prt_{id}"),
                text: text.into(),
            }],
        })
    };
    let mut events = server.subscribe();
    server
        .handle(prompt(
            "msg_initial",
            "Read fixture.txt and continue working",
        ))
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), mock.entered.notified())
        .await
        .unwrap();
    server
        .handle(prompt(
            "msg_update",
            "USER_UPDATE: stop the old plan and answer this update",
        ))
        .await
        .unwrap();
    if force {
        server
            .handle(Request::SessionInterrupt {
                session_id: session.id.clone(),
                message_id: "msg_update".into(),
            })
            .await
            .unwrap();
    } else {
        mock.resume.notify_one();
    }
    tokio::time::timeout(std::time::Duration::from_secs(10),async {loop {if matches!(events.recv().await.unwrap(),Event::SessionStatus {session_id,status:SessionStatus::Idle,..} if session_id==session.id) {break;}}}).await.unwrap();
    let messages = server.sessions.messages(&session.id).unwrap();
    assert!(
        messages.iter().any(|m| m
            .parts
            .iter()
            .any(|p| matches!(p,Part::Text(t) if t.text=="FINISHED"))),
        "update failed: {:?}",
        messages.iter().map(|m| &m.info).collect::<Vec<_>>()
    );
    assert_eq!(messages.iter().flat_map(|m|&m.parts).filter(|p|matches!(p,Part::Tool(t) if t.tool=="read" && matches!(t.state,ToolState::Completed {..}))).count(),if force {0} else {1});
    assert!(server.sessions.queue(&session.id).is_empty());
    assert_eq!(mock.requests.lock().unwrap().len(), 2);
    drop(server);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn server_failover_on_sse_usage_limit_after_tool_call() {
    use nabu_protocol::{Part, Prompt, PromptPart, Reply, Request, SessionStatus, ToolState};
    fn frame(v: Value) -> String {
        format!("event: {}\ndata: {v}\n\n", v["type"].as_str().unwrap())
    }
    struct SseLimitMock {
        marker: String,
        posted: Arc<std::sync::atomic::AtomicBool>,
        reset_at: i64,
    }
    impl Transport for SseLimitMock {
        fn send(&self, req: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, TransportError>> {
            boxed(async move {
                let account = req
                    .headers
                    .iter()
                    .find(|(k, _)| k == "cookie")
                    .unwrap()
                    .1
                    .clone();
                if req.method == "DELETE" {
                    return Ok(HttpResponse {
                        status: 200,
                        headers: vec![],
                        body: Box::pin(stream::empty()),
                    });
                }
                if req.url.ends_with("/tool_result") {
                    self.posted.store(true, Ordering::SeqCst);
                    return Ok(HttpResponse {
                        status: 200,
                        headers: vec![],
                        body: Box::pin(stream::empty()),
                    });
                }
                let body: Value = serde_json::from_slice(&req.body).unwrap();
                if account.contains("sessionKey=a") {
                    let initial = [
                        json!({"type":"message_start","message":{"role":"assistant","content":[]}}),
                        json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"read-once","name":"nabu_claudeaccchat:read","integration_name":"nabu_claudeaccchat","input":{}}}),
                        json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"fixture.txt\"}"}}),
                        json!({"type":"content_block_stop","index":0}),
                    ]
                    .into_iter()
                    .map(|v| Ok(frame(v).into()))
                    .collect::<Vec<_>>();
                    let posted = self.posted.clone();
                    let reset_at = self.reset_at;
                    let tail = stream::once(async move {
                        assert!(posted.load(Ordering::SeqCst));
                        let data: String = [
                            json!({"type":"message_delta","delta":{"stop_reason":"stop_sequence","stop_sequence":"usage_limit","stop_details":null}}),
                            json!({"type":"message_limit","message_limit":{"type":"exceeded_limit","windows":{"5h":{"status":"exceeded_limit","resets_at":reset_at,"utilization":1.0}}}}),
                            json!({"type":"message_stop"}),
                        ]
                        .into_iter()
                        .map(frame)
                        .collect();
                        Ok(data.into())
                    });
                    return Ok(HttpResponse {
                        status: 200,
                        headers: vec![("content-type".into(), "text/event-stream".into())],
                        body: Box::pin(stream::iter(initial).chain(tail)),
                    });
                }
                assert!(
                    body["prompt"].as_str().unwrap().contains(&self.marker),
                    "next account must receive completed tool result"
                );
                let data: String = [
                    json!({"type":"message_start","message":{"role":"assistant","content":[]}}),
                    json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"RECOVERED"}}),
                    json!({"type":"content_block_stop","index":0}),
                    json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
                    json!({"type":"message_stop"}),
                ]
                .into_iter()
                .map(frame)
                .collect();
                Ok(HttpResponse {
                    status: 200,
                    headers: vec![("content-type".into(), "text/event-stream".into())],
                    body: Box::pin(stream::once(async move { Ok(data.into()) })),
                })
            })
        }
    }
    let root = std::env::temp_dir().join(format!(
        "nabu-chat-sse-limit-{}",
        new_key()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let marker = new_key();
    std::fs::write(root.join("fixture.txt"), &marker).unwrap();
    let reset_at = chrono::Utc::now().timestamp() + 3600;
    let mock = Arc::new(SseLimitMock {
        marker,
        posted: Arc::default(),
        reset_at,
    });
    let server = crate::Server::with_transport(
        &root.join("data"),
        Arc::new(nabu_route::testing::HyperTransport::new()),
        mock,
    );
    let a = add_fixture(server.router.chat_accounts(), "a", Some(0.9));
    let b = add_fixture(server.router.chat_accounts(), "b", Some(0.8));
    let Reply::Session(session) = server
        .handle(Request::SessionCreate {
            directory: root.to_string_lossy().into_owned(),
            temporary: false,
            tools: Some(vec!["read".into()]),
            chrome: None,
        })
        .await
        .unwrap()
    else {
        panic!("missing session")
    };
    let mut events = server.subscribe();
    server
        .handle(Request::SessionPrompt(Prompt {
            session_id: session.id.clone(),
            message_id: "msg_sse_limit".into(),
            agent: "build".into(),
            model: ModelRef {
                provider_id: ID.into(),
                model_id: "fixture".into(),
                variant: None,
                fast: false,
            },
            parts: vec![PromptPart::Text {
                id: "prt_sse_limit".into(),
                text: "Read fixture.txt and report it".into(),
            }],
        }))
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if matches!(
                events.recv().await.unwrap(),
                Event::SessionStatus { session_id, status: SessionStatus::Idle, .. } if session_id == session.id
            ) {
                break;
            }
        }
    })
    .await
    .unwrap();
    let messages = server.sessions.messages(&session.id).unwrap();
    assert!(
        messages.iter().any(|m| m
            .parts
            .iter()
            .any(|p| matches!(p, Part::Text(t) if t.text == "RECOVERED"))),
        "expected RECOVERED on next account: {:?}",
        messages.iter().map(|m| &m.info).collect::<Vec<_>>()
    );
    assert_eq!(
        messages
            .iter()
            .flat_map(|m| &m.parts)
            .filter(|p| matches!(p, Part::Tool(t) if t.tool == "read" && matches!(t.state, ToolState::Completed { .. })))
            .count(),
        1
    );
    let list = server.router.chat_accounts().list();
    assert!(matches!(
        list.iter().find(|acc| acc.email == "a@example.test").unwrap().status,
        AccountStatus::Limit { .. }
    ));
    assert!(matches!(
        list.iter().find(|acc| acc.email == "b@example.test").unwrap().status,
        AccountStatus::Work
    ));
    assert_eq!(
        server.router.chat_accounts().limited_until(&a),
        Some(reset_at)
    );
    assert!(server.router.chat_accounts().limited_until(&b).is_none());
    drop(server);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn verification_required_marks_account_error_removes_from_pool_and_survives_periodic_check() {
    use nabu_protocol::{Part, Prompt, PromptPart, Reply, Request, SessionStatus};
    fn frame(v: Value) -> String {
        format!("event: {}\ndata: {v}\n\n", v["type"].as_str().unwrap())
    }
    struct VerifyMock;
    impl Transport for VerifyMock {
        fn send(&self, req: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, TransportError>> {
            boxed(async move {
                if req.url.ends_with("/api/bootstrap") {
                    let body = json!({
                        "account": {
                            "email_address": "a@example.test",
                            "memberships": [{"organization": {"uuid": "11111111-1111-4111-8111-111111111111", "claude_ai_bootstrap_models_config": [{"model": "claude-test", "name": "Test", "hard_limit": 200000}]}}]
                        },
                        "model_selector_config": [{"id": "chat", "models": [{"id": "claude-test"}]}]
                    });
                    return Ok(HttpResponse {
                        status: 200,
                        headers: vec![("content-type".into(), "application/json".into())],
                        body: Box::pin(stream::once(async move { Ok(body.to_string().into()) })),
                    });
                }
                if req.url.contains("/model_selector/chat") {
                    let body = json!({"models":[{"model":"claude-test","name":"Claude Test","disabled":false}]});
                    return Ok(HttpResponse {
                        status: 200,
                        headers: vec![("content-type".into(), "application/json".into())],
                        body: Box::pin(stream::once(async move { Ok(body.to_string().into()) })),
                    });
                }
                if req.url.contains("/usage") {
                    return Ok(HttpResponse {
                        status: 200,
                        headers: vec![("content-type".into(), "application/json".into())],
                        body: Box::pin(stream::once(async { Ok("{}".into()) })),
                    });
                }
                if req.method == "DELETE" {
                    return Ok(HttpResponse {
                        status: 200,
                        headers: vec![],
                        body: Box::pin(stream::empty()),
                    });
                }
                let account = req
                    .headers
                    .iter()
                    .find(|(k, _)| k == "cookie")
                    .unwrap()
                    .1
                    .clone();
                if account.contains("sessionKey=a") {
                    let body = json!({
                        "type": "error",
                        "error": {
                            "type": "permission_error",
                            "message": "Your account can't receive replies from Claude right now. You can find the next step in the Anthropic Verification Portal: https://portal.anthropic.com/verify?org=test",
                            "details": {
                                "capability": "avocado",
                                "error_code": "verification_required"
                            }
                        }
                    });
                    return Ok(HttpResponse {
                        status: 403,
                        headers: vec![("content-type".into(), "application/json".into())],
                        body: Box::pin(stream::once(async move { Ok(body.to_string().into()) })),
                    });
                }
                let data: String = [
                    json!({"type":"message_start","message":{"role":"assistant","content":[]}}),
                    json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"OK_FROM_B"}}),
                    json!({"type":"content_block_stop","index":0}),
                    json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
                    json!({"type":"message_stop"}),
                ]
                .into_iter()
                .map(frame)
                .collect();
                Ok(HttpResponse {
                    status: 200,
                    headers: vec![("content-type".into(), "text/event-stream".into())],
                    body: Box::pin(stream::once(async move { Ok(data.into()) })),
                })
            })
        }
    }
    let root = std::env::temp_dir().join(format!(
        "nabu-chat-verify-{}",
        new_key()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let server = crate::Server::with_transport(
        &root.join("data"),
        Arc::new(nabu_route::testing::HyperTransport::new()),
        Arc::new(VerifyMock),
    );
    add_fixture(server.router.chat_accounts(), "a", Some(0.9));
    add_fixture(server.router.chat_accounts(), "b", Some(0.5));
    let Reply::Session(session) = server
        .handle(Request::SessionCreate {
            directory: root.to_string_lossy().into_owned(),
            temporary: false,
            tools: Some(vec![]),
            chrome: None,
        })
        .await
        .unwrap()
    else {
        panic!("missing session")
    };
    let mut events = server.subscribe();
    server
        .handle(Request::SessionPrompt(Prompt {
            session_id: session.id.clone(),
            message_id: "msg_verify".into(),
            agent: "build".into(),
            model: ModelRef {
                provider_id: ID.into(),
                model_id: "fixture".into(),
                variant: None,
                fast: false,
            },
            parts: vec![PromptPart::Text {
                id: "prt_verify".into(),
                text: "Hello".into(),
            }],
        }))
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if matches!(
                events.recv().await.unwrap(),
                Event::SessionStatus { session_id, status: SessionStatus::Idle, .. } if session_id == session.id
            ) {
                break;
            }
        }
    })
    .await
    .unwrap();
    let messages = server.sessions.messages(&session.id).unwrap();
    assert!(
        messages.iter().any(|m| m
            .parts
            .iter()
            .any(|p| matches!(p, Part::Text(t) if t.text == "OK_FROM_B"))),
        "expected failover to B: {:?}",
        messages.iter().map(|m| &m.info).collect::<Vec<_>>()
    );
    let acc_a = server
        .router.chat_accounts()
        .list()
        .into_iter()
        .find(|acc| acc.email == "a@example.test")
        .unwrap();
    assert!(
        matches!(&acc_a.status, AccountStatus::Error { message } if message.contains("Anthropic Verification Portal")),
        "expected Error status with verification message, got {:?}",
        acc_a.status
    );
    server.router.chat_accounts().check_periodic().await;
    let acc_a_after_periodic = server
        .router.chat_accounts()
        .list()
        .into_iter()
        .find(|acc| acc.email == "a@example.test")
        .unwrap();
    assert!(
        matches!(acc_a_after_periodic.status, AccountStatus::Error { .. }),
        "periodic check must not clear generation Error"
    );
    drop(server);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn server_failover_on_sse_usage_limit_after_partial_text() {
    use nabu_protocol::{Part, Prompt, PromptPart, Reply, Request, SessionStatus};
    fn frame(v: Value) -> String {
        format!("event: {}\ndata: {v}\n\n", v["type"].as_str().unwrap())
    }
    struct PartialLimitMock;
    impl Transport for PartialLimitMock {
        fn send(&self, req: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, TransportError>> {
            boxed(async move {
                if req.method == "DELETE" {
                    return Ok(HttpResponse {
                        status: 200,
                        headers: vec![],
                        body: Box::pin(stream::empty()),
                    });
                }
                let account = req
                    .headers
                    .iter()
                    .find(|(k, _)| k == "cookie")
                    .unwrap()
                    .1
                    .clone();
                let body: Value = serde_json::from_slice(&req.body).unwrap();
                let frames = if account.contains("sessionKey=a") {
                    vec![
                        json!({"type":"message_start","message":{"role":"assistant","content":[]}}),
                        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"PARTIAL_TEXT"}}),
                        json!({"type":"content_block_stop","index":0}),
                        json!({"type":"message_delta","delta":{"stop_reason":"stop_sequence","stop_sequence":"usage_limit","stop_details":null}}),
                        json!({"type":"message_limit","message_limit":{"type":"exceeded_limit","windows":{"5h":{"status":"exceeded_limit","resets_at":chrono::Utc::now().timestamp() + 3600,"utilization":1.0}}}}),
                        json!({"type":"message_stop"}),
                    ]
                } else {
                    assert!(
                        body["prompt"].as_str().unwrap().contains("PARTIAL_TEXT"),
                        "next account must receive partial text in history"
                    );
                    vec![
                        json!({"type":"message_start","message":{"role":"assistant","content":[]}}),
                        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"CONTINUED"}}),
                        json!({"type":"content_block_stop","index":0}),
                        json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
                        json!({"type":"message_stop"}),
                    ]
                };
                let data: String = frames.into_iter().map(frame).collect();
                Ok(HttpResponse {
                    status: 200,
                    headers: vec![("content-type".into(), "text/event-stream".into())],
                    body: Box::pin(stream::once(async move { Ok(data.into()) })),
                })
            })
        }
    }
    let root = std::env::temp_dir().join(format!(
        "nabu-chat-partial-limit-{}",
        new_key()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let server = crate::Server::with_transport(
        &root.join("data"),
        Arc::new(nabu_route::testing::HyperTransport::new()),
        Arc::new(PartialLimitMock),
    );
    add_fixture(server.router.chat_accounts(), "a", Some(0.9));
    add_fixture(server.router.chat_accounts(), "b", Some(0.8));
    let Reply::Session(session) = server
        .handle(Request::SessionCreate {
            directory: root.to_string_lossy().into_owned(),
            temporary: false,
            tools: Some(vec![]),
            chrome: None,
        })
        .await
        .unwrap()
    else {
        panic!("missing session")
    };
    let mut events = server.subscribe();
    server
        .handle(Request::SessionPrompt(Prompt {
            session_id: session.id.clone(),
            message_id: "msg_partial_limit".into(),
            agent: "build".into(),
            model: ModelRef {
                provider_id: ID.into(),
                model_id: "fixture".into(),
                variant: None,
                fast: false,
            },
            parts: vec![PromptPart::Text {
                id: "prt_partial_limit".into(),
                text: "Continue".into(),
            }],
        }))
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if matches!(
                events.recv().await.unwrap(),
                Event::SessionStatus { session_id, status: SessionStatus::Idle, .. } if session_id == session.id
            ) {
                break;
            }
        }
    })
    .await
    .unwrap();
    let messages = server.sessions.messages(&session.id).unwrap();
    assert!(
        messages.iter().any(|m| m
            .parts
            .iter()
            .any(|p| matches!(p, Part::Text(t) if t.text == "CONTINUED"))),
        "expected CONTINUED on next account: {:?}",
        messages.iter().map(|m| &m.info).collect::<Vec<_>>()
    );
    assert!(
        messages.iter().all(|m| !matches!(&m.info, nabu_protocol::Message::Assistant(a) if a.error.is_some())),
        "partial message must not carry an error when failover succeeds"
    );
    drop(server);
    std::fs::remove_dir_all(root).unwrap();
}

