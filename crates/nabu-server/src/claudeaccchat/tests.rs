use super::*;
use futures_util::{StreamExt, stream};
use ncore::{HttpRequest, HttpResponse, TransportError};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
struct Mock {
    expired: AtomicBool,
    usage: Mutex<Value>,
    pause: AtomicBool,
    entered: tokio::sync::Notify,
    resume: tokio::sync::Notify,
}

impl Transport for Mock {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, TransportError>> {
        boxed(async move {
            if request.url.ends_with("/api/bootstrap") && self.pause.swap(false, Ordering::SeqCst) {
                self.entered.notify_one();
                self.resume.notified().await;
            }
            assert!(
                request.url.ends_with("/api/bootstrap")
                    || request.url.ends_with("/model_selector/chat")
                    || request.url.ends_with("/usage?via=plan")
            );
            let account = if self.expired.load(Ordering::SeqCst) {
                Value::Null
            } else {
                json!({"email_address":"test@example.com","memberships":[{"organization":{"uuid":"11111111-1111-4111-8111-111111111111","claude_ai_bootstrap_models_config":[{"model":"claude-test","name":"Test","hard_limit":200000}]}}]})
            };
            let body = if request.url.ends_with("/usage?via=plan") {
                self.usage.lock().unwrap().to_string()
            } else {
                json!({"account":account,"model_selector_config":[{"id":"chat","models":[{"id":"claude-test","capabilities":{"mm_images":true},"thinking":{"effort_options":[{"id":"low"},{"id":"high"}]}}]}]}).to_string()
            };
            Ok(HttpResponse {
                status: 200,
                headers: vec![
                    ("content-type".into(), "application/json".into()),
                    (
                        "set-cookie".into(),
                        "sessionKey=rotated; Path=/; Max-Age=3600; Secure; HttpOnly".into(),
                    ),
                ],
                body: Box::pin(stream::once(async move { Ok(body.into()) })),
            })
        })
    }
}

#[tokio::test]
async fn import_persistence_rotation_invalid_session_and_removal() {
    let root = std::env::temp_dir().join(format!(
        "nabu-claudeaccchat-{}",
        crate::accounts_file::new_key()
    ));
    let (events, _) = broadcast::channel(32);
    let net = Arc::new(Mock::default());
    let accounts = Accounts::load(&root, net.clone(), events.clone());
    assert!(accounts.import("invalid").await.is_err());
    assert!(accounts.file.list().is_empty());
    accounts.import("sessionKey=initial").await.unwrap();
    let replaced = accounts.entries.lock().unwrap()[0].plugin.clone();
    accounts.import("sessionKey=replacement").await.unwrap();
    assert!(replaced.bootstrap().await.is_err());
    assert_eq!(accounts.list().len(), 1);
    assert!(matches!(accounts.list()[0].status, AccountStatus::Work));
    let model = accounts.provider().unwrap().models.remove(0);
    assert_eq!(model.id, "claude-test");
    assert_eq!(model.efforts, ["low", "high"]);
    assert!(model.images);
    let saved = accounts.file.list();
    assert_eq!(
        saved[0]
            .credentials
            .cookies
            .iter()
            .find(|c| c.name == "sessionKey")
            .unwrap()
            .value,
        "rotated"
    );
    assert!(
        saved[0]
            .credentials
            .cookies
            .iter()
            .find(|c| c.name == "sessionKey")
            .unwrap()
            .expires
            .is_some()
    );
    let loaded = Accounts::load(&root, net.clone(), events);
    loaded.check_all().await;
    assert!(matches!(loaded.list()[0].status, AccountStatus::Work));
    net.expired.store(true, Ordering::SeqCst);
    loaded.check_all().await;
    assert!(
        matches!(&loaded.list()[0].status, AccountStatus::Error { message } if message.contains("expired"))
    );
    assert!(loaded.provider().is_none());
    loaded.remove(None, None).unwrap();
    assert!(loaded.file.list().is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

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
        crate::accounts_file::new_key()
    ));
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let nonce = crate::accounts_file::new_key();
    std::fs::write(project.join("fixture.txt"), &nonce).unwrap();
    let server = crate::Server::new(&root.join("data"));
    server
        .handle(Request::ProviderImportCookies {
            provider: ID.into(),
            cookie,
        })
        .await
        .unwrap();
    assert!(!server.claudeaccchat.provider().unwrap().models.is_empty());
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
                message_id: format!("msg_{}", crate::accounts_file::new_key()),
                agent: "build".into(),
                model: model.clone(),
                parts: vec![PromptPart::Text {
                    id: format!("prt_{}", crate::accounts_file::new_key()),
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
        !server.claudeaccchat.quota().is_empty(),
        "SSE quota was not captured"
    );
    drop(server);
    let reloaded = crate::Server::new(&root.join("data"));
    reloaded.claudeaccchat.check_all().await;
    assert!(
        !reloaded.claudeaccchat.quota().is_empty(),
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
    let image = include_bytes!("../../../../providers/ncore-claudeaccchat/tests/fixtures/blue.png");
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

#[test]
fn usage_windows_keep_real_reset_and_utilization() {
    let quotas = quota_from_limits(
        &json!({"remaining":null,"windows":{"5h":{"utilization":0.11,"resets_at":1795996800},"7d":{"utilization":0.0,"resets_at":1796554800},"unknown":{"utilization":null}}}),
    );
    assert_eq!(quotas.len(), 2);
    assert_eq!(quotas[0].remaining, 0.89);
    assert_eq!(
        quotas[0].reset.as_deref(),
        Some("2026-11-30T00:00:00+00:00")
    );
}

fn add_fixture(accounts: &Accounts, name: &str, remaining: Option<f64>) -> String {
    let saved = SavedAccount {
        generation: crate::accounts_file::new_key(),
        cookies: cookies::import(&format!("sessionKey={name}")).unwrap(),
        organization: "11111111-1111-4111-8111-111111111111".into(),
        quota: remaining
            .map(|r| {
                vec![nabu_protocol::Quota {
                    family: "5h".into(),
                    remaining: r,
                    reset: Some((chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339()),
                }]
            })
            .unwrap_or_default(),
        limited_until: None,
    };
    let key = accounts.file.try_add(saved.clone()).unwrap();
    let mut entry = make_entry(
        &accounts.file,
        accounts.net.clone(),
        key.clone(),
        format!("{name}@example.test"),
        saved,
    );
    entry.models = vec![nabu_protocol::Model {
        id: "fixture".into(),
        name: "Fixture".into(),
        family: "claude".into(),
        efforts: vec![],
        context: 200000,
        output: 0,
        images: true,
        fast: false,
        older: false,
    }];
    entry.status = AccountStatus::Work;
    accounts.entries.lock().unwrap().push(entry);
    key
}

#[test]
fn combined_quota_affinity_failover_and_expired_limits() {
    let root = std::env::temp_dir().join(format!(
        "nabu-chat-routing-{}",
        crate::accounts_file::new_key()
    ));
    let (events, _) = broadcast::channel(16);
    let accounts = Accounts::load(&root, Arc::new(Mock::default()), events);
    let a = add_fixture(&accounts, "a", Some(0.8));
    let b = add_fixture(&accounts, "b", Some(0.4));
    assert!((accounts.quota()[0].remaining - 0.6).abs() < 1e-8);
    let model = ModelRef {
        provider_id: ID.into(),
        model_id: "fixture".into(),
        variant: None,
        fast: false,
    };
    let route = |chat: &str| {
        accounts
            .route(chat, &model, &mut ir::Request::default(), 0)
            .map(|r| r.account.unwrap())
    };
    assert_eq!(route("existing").unwrap(), a);
    accounts.entries.lock().unwrap()[0]
        .store
        .current
        .lock()
        .unwrap()
        .quota[0]
        .remaining = 0.2;
    assert_eq!(route("existing").unwrap(), a);
    assert_eq!(route("new").unwrap(), b);
    accounts.limited(&a, "rate limit");
    assert_eq!(route("existing").unwrap(), b);
    accounts.limited(&b, "rate limit");
    assert!(route("none").is_err());
    assert!(
        accounts
            .list()
            .iter()
            .all(|a| matches!(a.status, AccountStatus::Limit { .. }))
    );
    assert_eq!(
        accounts.quota().len(),
        1,
        "limited accounts must remain in combined usage"
    );
    accounts.entries.lock().unwrap()[1]
        .store
        .current
        .lock()
        .unwrap()
        .limited_until = Some(0);
    assert_eq!(route("after-reset").unwrap(), b);
    let unknown = add_fixture(&accounts, "unknown", None);
    accounts.limited(&unknown, "limit");
    let restored = Accounts::load(&root, Arc::new(Mock::default()), broadcast::channel(16).0);
    assert!(
        restored
            .file
            .credentials(&a)
            .unwrap()
            .limited_until
            .is_some()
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
        crate::accounts_file::new_key()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let marker = crate::accounts_file::new_key();
    std::fs::write(root.join("fixture.txt"), &marker).unwrap();
    let mock = Arc::new(FailoverMock {
        marker,
        all_limited,
        ..Default::default()
    });
    let server = crate::Server::with_transport(
        &root.join("data"),
        Arc::new(ncore_tokio::HyperTransport::new()),
        mock.clone(),
    );
    add_fixture(&server.claudeaccchat, "a", Some(0.9));
    add_fixture(&server.claudeaccchat, "b", Some(0.8));
    add_fixture(&server.claudeaccchat, "c", Some(0.7));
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
        server.claudeaccchat.list()[0].status,
        AccountStatus::Limit { .. }
    ));
    assert!(matches!(
        server.claudeaccchat.list()[1].status,
        AccountStatus::Limit { .. }
    ));
    drop(server);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn catalog_hides_disabled_upgrade_and_unknown_models() {
    let org = json!({"organization":{"claude_ai_bootstrap_models_config":[{"model":"free"},{"model":"opus"},{"model":"fable"},{"model":"missing"}]}});
    let selector = json!({"model_selector_config":[{"id":"chat","models":[{"id":"free"},{"id":"opus","disabled":true},{"id":"fable","disabled_reason":{"type":"upgrade_required"}}]}]});
    assert_eq!(
        catalog(&org, &selector)
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["free"]
    );
    assert!(catalog(&org, &json!({})).is_empty());
    let paid = json!({"model_selector_config":[{"id":"chat","models":[{"id":"free"},{"id":"opus"},{"id":"fable"}]}]});
    assert_eq!(catalog(&org, &paid).len(), 3);
}
#[test]
fn usage_endpoint_percentages_are_normalized_and_null_is_unknown() {
    assert!(quota_from_usage(&json!({"five_hour":null,"seven_day":null})).is_empty());
    let quota = quota_from_usage(
        &json!({"five_hour":{"utilization":21.0,"resets_at":"2026-11-30T00:00:00Z"}}),
    );
    assert_eq!(quota.len(), 1);
    assert_eq!(quota[0].family, "5h");
    assert!((quota[0].remaining - 0.79).abs() < 1e-8);
}

#[tokio::test]
async fn background_usage_updates_without_erasing_sse_cache_on_free() {
    let root = std::env::temp_dir().join(format!(
        "nabu-chat-usage-{}",
        crate::accounts_file::new_key()
    ));
    let mock = Arc::new(Mock::default());
    let accounts = Accounts::load(&root, mock.clone(), broadcast::channel(32).0);
    accounts.import("sessionKey=initial").await.unwrap();
    let reset = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    *mock.usage.lock().unwrap() = json!({"five_hour":{"utilization":21.0,"resets_at":reset}});
    accounts.check_all().await;
    assert!((accounts.quota()[0].remaining - 0.79).abs() < 1e-8);
    *mock.usage.lock().unwrap() = json!({"five_hour":null,"seven_day":null});
    accounts.check_all().await;
    assert!((accounts.quota()[0].remaining - 0.79).abs() < 1e-8);
    *mock.usage.lock().unwrap() = json!({"five_hour":{"utilization":100.0,"resets_at":reset}});
    accounts.check_all().await;
    assert!(matches!(
        accounts.list()[0].status,
        AccountStatus::Limit { .. }
    ));
    // Usage only drops in a new window, so the reading after the limit has a later reset
    let next = (chrono::Utc::now() + chrono::Duration::hours(6)).to_rfc3339();
    *mock.usage.lock().unwrap() = json!({"five_hour":{"utilization":20.0,"resets_at":next}});
    accounts.check_all().await;
    assert!(matches!(accounts.list()[0].status, AccountStatus::Work));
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
        crate::accounts_file::new_key()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let marker = crate::accounts_file::new_key();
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
        Arc::new(ncore_tokio::HyperTransport::new()),
        mock.clone(),
    );
    add_fixture(&server.claudeaccchat, "queue", Some(0.9));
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
async fn refresh_keeps_models_quota_and_routes_until_replacement_is_ready() {
    let root = std::env::temp_dir().join(format!(
        "nabu-chat-refresh-{}",
        crate::accounts_file::new_key()
    ));
    let mock = Arc::new(Mock::default());
    let accounts = Accounts::load(&root, mock.clone(), broadcast::channel(32).0);
    add_fixture(&accounts, "refresh", Some(0.7));
    mock.pause.store(true, Ordering::SeqCst);
    let checking = accounts.clone();
    let task = tokio::spawn(async move {
        checking.check_all().await;
    });
    tokio::time::timeout(std::time::Duration::from_secs(3), mock.entered.notified())
        .await
        .unwrap();
    assert!(matches!(accounts.list()[0].status, AccountStatus::Checking));
    assert_eq!(accounts.provider().unwrap().models[0].id, "fixture");
    assert!((accounts.quota()[0].remaining - 0.7).abs() < 1e-8);
    let model = ModelRef {
        provider_id: ID.into(),
        model_id: "fixture".into(),
        variant: None,
        fast: false,
    };
    assert!(
        accounts
            .route("during-refresh", &model, &mut ir::Request::default(), 0)
            .is_ok()
    );
    mock.resume.notify_one();
    task.await.unwrap();
    assert_eq!(accounts.provider().unwrap().models[0].id, "claude-test");
    assert!(matches!(accounts.list()[0].status, AccountStatus::Work));
    assert!((accounts.quota()[0].remaining - 0.7).abs() < 1e-8);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn window_without_reset_is_kept_and_merged_by_family() {
    let mut saved = quota_from_limits(&json!({"windows":{"5h":{"utilization":0.0},"7d":{"utilization":0.2,"resets_at":1796554800}}}));
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0].reset, None);
    merge_quota(
        &mut saved,
        quota_from_limits(&json!({"windows":{"5h":{"utilization":0.5,"resets_at":1796554800}}})),
    );
    assert_eq!(saved.len(), 2);
    assert_eq!(saved.iter().find(|q| q.family == "5h").unwrap().remaining, 0.5);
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
        crate::accounts_file::new_key()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let marker = crate::accounts_file::new_key();
    std::fs::write(root.join("fixture.txt"), &marker).unwrap();
    let reset_at = chrono::Utc::now().timestamp() + 3600;
    let mock = Arc::new(SseLimitMock {
        marker,
        posted: Arc::default(),
        reset_at,
    });
    let server = crate::Server::with_transport(
        &root.join("data"),
        Arc::new(ncore_tokio::HyperTransport::new()),
        mock,
    );
    let a = add_fixture(&server.claudeaccchat, "a", Some(0.9));
    let b = add_fixture(&server.claudeaccchat, "b", Some(0.8));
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
    let list = server.claudeaccchat.list();
    assert!(matches!(
        list.iter().find(|acc| acc.email == "a@example.test").unwrap().status,
        AccountStatus::Limit { .. }
    ));
    assert!(matches!(
        list.iter().find(|acc| acc.email == "b@example.test").unwrap().status,
        AccountStatus::Work
    ));
    assert_eq!(
        server.claudeaccchat.file.credentials(&a).unwrap().limited_until,
        Some(reset_at)
    );
    assert!(server.claudeaccchat.file.credentials(&b).unwrap().limited_until.is_none());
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
        crate::accounts_file::new_key()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let server = crate::Server::with_transport(
        &root.join("data"),
        Arc::new(ncore_tokio::HyperTransport::new()),
        Arc::new(VerifyMock),
    );
    add_fixture(&server.claudeaccchat, "a", Some(0.9));
    add_fixture(&server.claudeaccchat, "b", Some(0.5));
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
        .claudeaccchat
        .list()
        .into_iter()
        .find(|acc| acc.email == "a@example.test")
        .unwrap();
    assert!(
        matches!(&acc_a.status, AccountStatus::Error { message } if message.contains("Anthropic Verification Portal")),
        "expected Error status with verification message, got {:?}",
        acc_a.status
    );
    server.claudeaccchat.check_periodic().await;
    let acc_a_after_periodic = server
        .claudeaccchat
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
        crate::accounts_file::new_key()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let server = crate::Server::with_transport(
        &root.join("data"),
        Arc::new(ncore_tokio::HyperTransport::new()),
        Arc::new(PartialLimitMock),
    );
    add_fixture(&server.claudeaccchat, "a", Some(0.9));
    add_fixture(&server.claudeaccchat, "b", Some(0.8));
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

#[test]
fn import_picks_chat_organization_over_api_console() {
    let api = json!({"organization":{"uuid":"api","capabilities":["api","api_individual"]}});
    let chat = json!({"organization":{"uuid":"chat","capabilities":["chat","claude_max"]}});
    let members = [api.clone(), chat.clone()];
    assert_eq!(chat_member(&members, "missing").unwrap(), &chat);
    assert_eq!(chat_member(&members, "api").unwrap(), &chat);
    assert_eq!(chat_member(&[api.clone()], "missing").unwrap(), &api);
}

#[test]
fn netscape_cookie_file_is_imported() {
    let file = "# Netscape HTTP Cookie File\r\n\
        .claude.ai\tTRUE\t/\tTRUE\t9999999999\tsessionKey\tsession-key-x\r\n\
        #HttpOnly_.claude.ai\tTRUE\t/\tTRUE\t0\tlastActiveOrg\torg\n\
        .example.com\tTRUE\t/\tTRUE\t0\tother\ty\n\n";
    let imported = cookies::import(file).unwrap();
    let header = cookies::header(&imported, "/");
    assert_eq!(header, "sessionKey=session-key-x; lastActiveOrg=org");
    assert!(cookies::import(".claude.ai\tTRUE\t/\tsessionKey\tx").is_err());
}

#[test]
fn model_week_comes_named_from_usage_and_codename_windows_are_dropped() {
    let reset = (chrono::Utc::now() + chrono::Duration::days(1)).to_rfc3339();
    let usage = json!({"seven_day":{"utilization":47.0,"resets_at":reset},"limits":[
        {"kind":"weekly_all","percent":47,"resets_at":reset,"scope":null},
        {"kind":"weekly_scoped","percent":68,"percent_precise":67.2,"resets_at":reset,"scope":{"model":{"id":null,"display_name":"Fable"},"surface":null}}]});
    let from_usage = quota_from_usage(&usage);
    let fable = from_usage.iter().find(|q| q.family == "7d Fable").unwrap();
    assert!((fable.remaining - 0.328).abs() < 1e-8);
    assert_eq!(from_usage.len(), 2);
    let sse = json!({"windows":{"5h":{"utilization":1.0,"resets_at":100},"7d_oi":{"utilization":1.0,"resets_at":200}}});
    let mut quota = quota_from_limits(&sse);
    assert_eq!(quota.iter().map(|q| q.family.as_str()).collect::<Vec<_>>(), ["5h"]);
    assert_eq!(exceeded_reset(&sse), Some(200));
    quota.push(nabu_protocol::Quota { family: "7d_oi".into(), remaining: 0.5, reset: None });
    drop_missing_scoped(&mut quota, &from_usage);
    assert_eq!(quota.iter().map(|q| q.family.as_str()).collect::<Vec<_>>(), ["5h"]);
}

#[test]
fn free_context_limit_moves_big_chats_to_paid_accounts() {
    let root = std::env::temp_dir().join(format!("nabu-chat-free-{}", crate::accounts_file::new_key()));
    let (events, _) = broadcast::channel(16);
    let accounts = Accounts::load(&root, Arc::new(Mock::default()), events);
    let free = add_fixture(&accounts, "free", Some(0.9));
    let paid = add_fixture(&accounts, "paid", Some(0.1));
    for entry in accounts.entries.lock().unwrap().iter_mut() {
        entry.models[0].id = "claude-sonnet-x".into();
        entry.tier = Some(if entry.key == free { "free" } else { "pro" });
    }
    let model = ModelRef { provider_id: ID.into(), model_id: "claude-sonnet-x".into(), variant: None, fast: false };
    let route = |chat: &str, size: u64| accounts.route(chat, &model, &mut ir::Request::default(), size).unwrap().account.unwrap();

    // Free first without a limit: Free at any size
    accounts.set_prefer_free(true).unwrap();
    assert_eq!(route("a", 400_000), free);
    assert_eq!(accounts.context("a", "claude-sonnet-x"), Some(200_000));

    // Free first with the limit: Free until the chat outgrows 150k
    accounts.set_free_limit(true).unwrap();
    assert_eq!(route("b", 100_000), free);
    assert!(!accounts.outranked("b", "claude-sonnet-x", 100_000, &free));
    assert!(accounts.outranked("b", "claude-sonnet-x", 150_000, &free));
    assert_eq!(route("b", 150_000), paid);
    assert_eq!(accounts.context("b", "claude-sonnet-x"), Some(200_000));

    // No Free priority: the window follows the account the chat sits on
    accounts.set_prefer_free(false).unwrap();
    assert_eq!(route("c", 0), free);
    assert_eq!(accounts.context("c", "claude-sonnet-x"), Some(150_000));
    assert_eq!(route("d", 0), free);
    assert!(!accounts.outranked("d", "claude-sonnet-x", 180_000, &free));
}

#[test]
fn account_tier_comes_from_organization_capabilities() {
    let tier = |caps: serde_json::Value| tier_of(&json!({"organization":{"capabilities":caps}}));
    assert_eq!(tier(json!(["chat"])), Some("free"));
    assert_eq!(tier(json!(["chat", "claude_pro"])), Some("pro"));
    assert_eq!(tier(json!(["chat", "claude_max"])), Some("max"));
    assert_eq!(tier(json!(["chat", "raven"])), Some("team"));
    assert_eq!(tier_of(&json!({"organization":{}})), None);
}
