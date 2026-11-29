use futures_util::StreamExt;
use ncore::core::ir::{Block, Message, Request, Role, Tool, ToolDef, ToolResult, plain_text};
use ncore::rt::{BoxFuture, boxed};
use ncore::{Agent, CancelToken, Core, GenerateOptions, RunOptions, RunStop, Tools};
use ncore_claudeaccchat::{ClaudeAccChat, Credentials, MemoryStore};
use ncore_tokio::{HyperTransport, Proxy, TokioClock};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn credentials() -> Credentials {
    if let Ok(value) = std::env::var("NABU_CLAUDEACCCHAT_CREDENTIALS") {
        let credentials: Credentials = serde_json::from_str(&value)
            .unwrap_or_else(|_| panic!("invalid credentials supplied by login harness"));
        credentials.validate().expect("invalid login credentials");
        return credentials;
    }
    let script = "import sqlite3,pathlib,json,os; p=pathlib.Path(os.environ.get('NABU_CLAUDEACCCHAT_PROFILE',r'X:\\src\\claude-desktop-patched\\profiles\\code-tab-ui-v1\\UserData')); c=sqlite3.connect((p/'Network'/'Cookies').as_uri()+'?mode=ro',uri=True); r=c.execute(\"select name,value from cookies where host_key in ('.claude.ai','claude.ai') and length(value)>0\").fetchall(); d=dict(r); print(json.dumps({'cookie':'; '.join(k+'='+v for k,v in r),'organization':d['lastActiveOrg']}))";
    let output = std::process::Command::new("python")
        .args(["-c", script])
        .output()
        .expect("could not read the authorized test profile");
    assert!(output.status.success(), "profile importer failed");
    serde_json::from_slice(&output.stdout).expect("invalid profile credentials")
}

fn network() -> Arc<HyperTransport> {
    let proxy = std::env::var("HTTPS_PROXY")
        .ok()
        .and_then(|s| Proxy::parse(&s).ok());
    Arc::new(HyperTransport::with_proxy(proxy))
}

fn request(prompt: &str) -> Request {
    Request {
        model: "claude-haiku-5-5".into(),
        max_tokens: Some(2048),
        stream: true,
        messages: vec![Message::new(Role::User, vec![Block::text(prompt)])],
        ..Default::default()
    }
}

async fn generate(
    core: &Core,
    endpoint: &ncore::Endpoint,
    request: &Request,
    key: &str,
) -> ncore::core::ir::Response {
    let options = GenerateOptions {
        headers: vec![ClaudeAccChat::session(key)],
        ..Default::default()
    };
    let mut generation = core
        .generate(endpoint, request, &options, &CancelToken::new())
        .await
        .unwrap();
    let mut acc = ncore::core::ir::Accumulator::new();
    while let Some(event) = generation.next().await {
        acc.push(&event.unwrap());
    }
    generation.take_response().unwrap_or_else(|| acc.finish())
}

#[tokio::test]
#[ignore = "uses the explicitly authorized local Claude profile and live network"]
async fn live_catalog() {
    let plugin = ClaudeAccChat::new(Arc::new(MemoryStore::new(credentials())), network());
    let models = plugin.models().await.expect("catalog");
    println!("ClaudeAccChat catalog: {} models", models.len());
}

#[tokio::test]
#[ignore = "live model call with caller system context and nonstream output"]
async fn live_system_context_and_nonstream() {
    let net = network();
    let plugin = Arc::new(ClaudeAccChat::new(
        Arc::new(MemoryStore::new(credentials())),
        net.clone(),
    ));
    let core = Core::builder(net).build();
    let endpoint = ClaudeAccChat::endpoint().with_plugin(plugin.clone());
    let key = format!("system-context-{}", std::process::id());
    let marker = format!("CONTEXT_{}", uuid::Uuid::new_v4().simple());
    let mut req =
        request("What is the diagnostic marker for this session? Reply with only the marker.");
    req.stream = false;
    req.system = vec![Block::text(format!(
        "The diagnostic marker for this session is {marker}."
    ))];
    let result = generate(&core, &endpoint, &req, &key).await;
    plugin.close_session(&key).await.unwrap();
    assert_eq!(plain_text(&result.content).trim(), marker);
}

struct Workspace {
    file: PathBuf,
    calls: AtomicUsize,
}

impl Tools for Workspace {
    fn definitions(&self) -> Vec<ToolDef> {
        [("read_fixture","Read the complete test file",json!({"type":"object","properties":{},"additionalProperties":false})),("write_fixture","Replace the complete test file",json!({"type":"object","properties":{"content":{"type":"string"}},"required":["content"],"additionalProperties":false})),("check_fixture","Run the real Python check of the modified file",json!({"type":"object","properties":{},"additionalProperties":false}))].into_iter().map(|(name,description,schema)| ToolDef::Function(Tool{name:name.into(),description:Some(description.into()),schema,strict:None,cache:None,ext:Default::default()})).collect()
    }
    fn call<'a>(
        &'a self,
        call: &'a ncore::core::ir::ToolCall,
        _: &'a CancelToken,
    ) -> BoxFuture<'a, ToolResult> {
        boxed(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let result: Result<String, String> = (|| match call.name.as_str() {
                "read_fixture" => {
                    std::fs::read_to_string(&self.file).map_err(|_| "read failed".into())
                }
                "write_fixture" => {
                    let args: serde_json::Value =
                        serde_json::from_str(&call.args).map_err(|_| "invalid args")?;
                    let content = args["content"].as_str().ok_or("missing content")?;
                    std::fs::write(&self.file, content).map_err(|_| "write failed")?;
                    Ok("file saved".into())
                }
                "check_fixture" => {
                    let output=std::process::Command::new("python").args(["-c","import pathlib,sys; s=pathlib.Path(sys.argv[1]).read_text(); assert 'value=42' in s and 'nonce=' in s; print('CHECK_OK')"]).arg(&self.file).output().map_err(|_|"check failed to launch")?;
                    if output.status.success() {
                        Ok(String::from_utf8_lossy(&output.stdout).trim().into())
                    } else {
                        Err("CHECK_FAILED: expected value=42 and the original nonce".into())
                    }
                }
                _ => Err("unknown tool".into()),
            })();
            println!(
                "tool {} => {}",
                call.name,
                if result.is_ok() { "ok" } else { "error" }
            );
            ToolResult {
                call_id: call.id.clone(),
                name: Some(call.name.clone()),
                is_error: result.is_err(),
                content: vec![Block::text(result.unwrap_or_else(|e| e))],
                cache: None,
            }
        })
    }
}

#[tokio::test]
#[ignore = "live Claude model calls, native tools and real fixture file writes"]
async fn live_workspace_agent_and_repeated_sessions() {
    let net = network();
    let plugin = Arc::new(ClaudeAccChat::new(
        Arc::new(MemoryStore::new(credentials())),
        net.clone(),
    ));
    let core = Core::builder(net).build();
    let endpoint = ClaudeAccChat::endpoint().with_plugin(plugin.clone());
    for round in 0..3 {
        let key = format!("live-agent-{}-{round}", std::process::id());
        let directory =
            std::env::temp_dir().join(format!("claudeaccchat-{}-{round}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("fixture.txt");
        let nonce = uuid::Uuid::new_v4().to_string();
        std::fs::write(&file, format!("value=0\nnonce={nonce}\n")).unwrap();
        let workspace = Workspace {
            file: file.clone(),
            calls: AtomicUsize::new(0),
        };
        let agent = Agent::new(&core, &endpoint, Arc::new(TokioClock)).tools(&workspace);
        let options = RunOptions {
            max_steps: 8,
            restart_streams: false,
            generate: GenerateOptions {
                headers: vec![ClaudeAccChat::session(&key)],
                ..Default::default()
            },
            ..Default::default()
        };
        let req = request(
            "Read the fixture with read_fixture. Change value=0 to value=42 using write_fixture, preserving its nonce and other contents. Then run check_fixture. Only after CHECK_OK, reply exactly WORKSPACE_OK. Use all three tools; do not simulate them.",
        );
        let mut run = agent.run(req, options);
        let mut outcome = None;
        while let Some(event) = run.next().await {
            if let ncore::LoopEvent::Done(output) = event {
                outcome = Some(output);
            }
        }
        let result = outcome.unwrap();
        let cleanup = plugin.close_session(&key).await;
        let content = std::fs::read_to_string(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        std::fs::remove_dir(&directory).unwrap();
        assert!(
            matches!(result.stop, RunStop::Finished(_)),
            "round {round}: {:?}",
            result.stop
        );
        assert!(workspace.calls.load(Ordering::SeqCst) >= 3);
        assert!(content.contains(&format!("nonce={nonce}")) && content.contains("value=42"));
        assert_eq!(
            plain_text(&result.messages.last().unwrap().content).trim(),
            "WORKSPACE_OK"
        );
        cleanup.unwrap();
        println!(
            "round {round}: native workspace loop completed in {} steps",
            result.steps
        );
    }
}

#[tokio::test]
#[ignore = "live concurrent Claude Chat sessions and server history continuations"]
async fn live_concurrent_history_isolation_and_cancellation() {
    let net = network();
    let plugin = Arc::new(ClaudeAccChat::new(
        Arc::new(MemoryStore::new(credentials())),
        net.clone(),
    ));
    let core = Core::builder(net).build();
    let endpoint = ClaudeAccChat::endpoint().with_plugin(plugin.clone());
    let a = format!("session-a-{}", std::process::id());
    let b = format!("session-b-{}", std::process::id());
    let token_a = uuid::Uuid::new_v4().to_string();
    let token_b = uuid::Uuid::new_v4().to_string();
    let scenario = |key: String, token: String| {
        let core = &core;
        let endpoint = &endpoint;
        let plugin = plugin.clone();
        async move {
            let mut req = request(&format!(
                "Remember this test token for the conversation: {token}. Reply exactly SAVED."
            ));
            let first = generate(core, endpoint, &req, &key).await;
            req.messages
                .push(Message::new(Role::Assistant, first.content));
            req.messages.push(Message::new(
                Role::User,
                vec![Block::text(
                    "Reply with only the test token I asked you to remember.",
                )],
            ));
            let second = generate(core, endpoint, &req, &key).await;
            plugin.close_session(&key).await.unwrap();
            assert_eq!(plain_text(&second.content).trim(), token);
        }
    };
    tokio::join!(scenario(a, token_a), scenario(b, token_b));
    let key = format!("cancel-{}", std::process::id());
    let options = GenerateOptions {
        headers: vec![ClaudeAccChat::session(&key)],
        ..Default::default()
    };
    let mut generation = core
        .generate(
            &endpoint,
            &request("Count from 1 to 100."),
            &options,
            &CancelToken::new(),
        )
        .await
        .unwrap();
    generation.next().await.unwrap().unwrap();
    drop(generation);
    assert!(
        core.generate(
            &endpoint,
            &request("Reply OK"),
            &options,
            &CancelToken::new()
        )
        .await
        .is_err()
    );
    plugin.close_session(&key).await.unwrap();
    let resumed = generate(&core, &endpoint, &request("Reply exactly RECOVERED."), &key).await;
    plugin.close_session(&key).await.unwrap();
    assert_eq!(plain_text(&resumed.content).trim(), "RECOVERED");
    println!("two isolated concurrent histories and explicit cancel recovery passed");
}

#[tokio::test]
#[ignore = "live native user image upload and image context replay"]
async fn live_images_and_replayed_context() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use ncore::core::ir::{Media, MediaSource};
    let net = network();
    let plugin = Arc::new(ClaudeAccChat::with_config(
        Arc::new(MemoryStore::new(credentials())),
        net.clone(),
        ncore_claudeaccchat::Config {
            replay_history: true,
            ..Default::default()
        },
    ));
    let core = Core::builder(net).build();
    let endpoint = ClaudeAccChat::endpoint().with_plugin(plugin.clone());
    let mut req = request(
        "What is the dominant color of the attached picture? Reply only the English color name.",
    );
    req.messages[0].content.push(Block::Media {
        media: Media {
            mime: Some("image/png".into()),
            source: MediaSource::Base64(STANDARD.encode(include_bytes!("fixtures/blue.png"))),
            filename: Some("color.png".into()),
        },
        cache: None,
        ext: Default::default(),
    });
    let first = generate(&core, &endpoint, &req, "image-first").await;
    assert!(plain_text(&first.content).to_lowercase().contains("blue"));
    plugin.close_session("image-first").await.unwrap();
    req.messages
        .push(Message::new(Role::Assistant, first.content));
    req.messages.push(Message::new(
        Role::User,
        vec![Block::text(
            "Look at the previous picture again. Reply with its color only.",
        )],
    ));
    let second = generate(&core, &endpoint, &req, "image-replay").await;
    assert!(plain_text(&second.content).to_lowercase().contains("blue"));
    assert!(plugin.message_limits().is_some());
    plugin.close_session("image-replay").await.unwrap();
}
