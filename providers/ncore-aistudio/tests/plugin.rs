use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use futures_util::{StreamExt, stream};
use ncore::core::ir::{Block, Message, Request, Role, StreamEvent, plain_text};
use ncore::rt::{BoxFuture, boxed};
use ncore::{CancelToken, Core, GenerateOptions, HttpRequest, HttpResponse, Transport, TransportError};
use ncore_aistudio::{AiStudio, Browser, Session};
use serde_json::Value;
use sha2::{Digest, Sha256};

const TOOL_CALL: &str = include_str!("fixtures/tool_call.txt");
const MAX_TOKENS: &str = include_str!("fixtures/max_tokens.txt");
const MINUTE_429: &str = include_str!("fixtures/minute_429.txt");
const LIST_MODELS: &str = include_str!("fixtures/list_models.json");
const SERVICE: &str = "https://alkalimakersuite-pa.clients6.google.com/$rpc/google.internal.alkali.applications.makersuite.v1.MakerSuiteService";

#[derive(Default)]
struct Script {
    replies: Mutex<VecDeque<HttpResponse>>,
    requests: Mutex<Vec<HttpRequest>>,
}

impl Transport for Script {
    fn send(&self, req: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, TransportError>> {
        boxed(async move {
            self.requests.lock().unwrap().push(req);
            Ok(self.replies.lock().unwrap().pop_front().expect("unexpected request"))
        })
    }
}

/// Body split in small pieces, the way a slow stream arrives.
fn reply(status: u16, body: &str) -> HttpResponse {
    let pieces: Vec<Result<Bytes, TransportError>> =
        body.as_bytes().chunks(40).map(|c| Ok(Bytes::copy_from_slice(c))).collect();
    HttpResponse { status, headers: vec![("content-type".into(), "application/json+protobuf".into())], body: Box::pin(stream::iter(pieces)) }
}

#[derive(Default)]
struct FakeBrowser {
    hashes: Mutex<Vec<String>>,
    reloads: Mutex<usize>,
}

impl Browser for FakeBrowser {
    fn reload(&self) -> BoxFuture<'_, Result<(), String>> {
        boxed(async {
            *self.reloads.lock().unwrap() += 1;
            Ok(())
        })
    }

    fn proof<'a>(&'a self, hash: &'a str) -> BoxFuture<'a, Result<String, String>> {
        boxed(async move {
            self.hashes.lock().unwrap().push(hash.to_owned());
            Ok(format!("proof-of-{hash}"))
        })
    }

    fn session(&self) -> BoxFuture<'_, Result<Session, String>> {
        boxed(async {
            Ok(Session {
                cookies: ["SAPISID", "__Secure-1PAPISID", "__Secure-3PAPISID", "SID"].iter().map(|n| (n.to_string(), format!("{n}-value"))).collect(),
                user_agent: "Mozilla/5.0 Chrome/158".into(),
                timezone: "Europe/Moscow".into(),
            })
        })
    }
}

fn header<'a>(req: &'a HttpRequest, name: &str) -> Option<&'a str> {
    req.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

fn hi(stream: bool) -> Request {
    Request { model: "gemini-4-hydrogen".into(), messages: vec![Message::new(Role::User, vec![Block::text("Hi")])], stream, ..Default::default() }
}

fn setup() -> (Arc<Script>, Arc<FakeBrowser>, Arc<AiStudio>, Core) {
    let net = Arc::new(Script::default());
    let browser = Arc::new(FakeBrowser::default());
    let plugin = Arc::new(AiStudio::new(browser.clone()));
    let core = Core::builder(net.clone()).build();
    (net, browser, plugin, core)
}

#[tokio::test]
async fn check_reads_tier_verification_and_models() {
    let (net, _, plugin, _) = setup();
    net.replies.lock().unwrap().extend([reply(200, "[1]"), reply(200, "[2]"), reply(200, LIST_MODELS)]);
    let check = plugin.check(&*net).await.unwrap();
    assert!(check.pro);
    assert!(check.verified);
    let ids: Vec<&str> = check.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["gemini-4-hydrogen", "gemini-4-argon", "gemini-3.6-flash", "gemma-4-31b-it"]);
    let model = |id: &str| check.models.iter().find(|m| m.id == id).unwrap().clone();
    assert_eq!(model("gemini-4-hydrogen").efforts, ["low", "medium", "high"]);
    assert_eq!(model("gemini-4-hydrogen").default_effort.as_deref(), Some("high"));
    assert_eq!(model("gemini-4-hydrogen").output, 65_536);
    assert_eq!(model("gemini-3.6-flash").efforts, ["minimal", "low", "medium", "high"]);
    assert_eq!(model("gemma-4-31b-it").efforts, ["minimal", "high"]);
    let requests = net.requests.lock().unwrap();
    assert_eq!(requests[0].url, format!("{SERVICE}/GetAiStudioBenefitTier"));
    assert!(header(&requests[0], "authorization").unwrap().starts_with("SAPISIDHASH "));
    assert!(header(&requests[0], "authorization").unwrap().contains(" SAPISID3PHASH "));
    assert!(header(&requests[0], "cookie").unwrap().contains("SID=SID-value"));
}

#[tokio::test]
async fn streamed_tool_call_reaches_the_caller_with_proof_and_pro_header() {
    let (net, browser, plugin, core) = setup();
    net.replies.lock().unwrap().extend([reply(200, "[1]"), reply(200, "[2]"), reply(200, LIST_MODELS), reply(200, TOOL_CALL)]);
    plugin.check(&*net).await.unwrap();
    let endpoint = AiStudio::endpoint().with_plugin(plugin.clone());
    let mut generation = core.generate(&endpoint, &hi(true), &GenerateOptions::default(), &CancelToken::new()).await.unwrap();
    let mut text = String::new();
    let mut calls = Vec::new();
    while let Some(event) = generation.next().await {
        match event.unwrap() {
            StreamEvent::Delta { delta: ncore::core::ir::Delta::Text(t), .. } => text.push_str(&t),
            StreamEvent::BlockStart { block: ncore::core::ir::BlockStart::ToolCall { name, .. }, .. } => calls.push(name),
            _ => {}
        }
    }
    assert_eq!(text, "Let me check the current time in Paris for you.");
    assert_eq!(calls, ["get_time"]);
    let sent = &net.requests.lock().unwrap()[3];
    assert_eq!(sent.url, format!("{SERVICE}/GenerateContent"));
    assert_eq!(header(sent, "x-aistudio-g1-tier"), Some("TIER1"));
    let hash: String = Sha256::digest(b"Hi").iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(browser.hashes.lock().unwrap().as_slice(), std::slice::from_ref(&hash));
    let body: Value = serde_json::from_slice(&sent.body).unwrap();
    assert_eq!(body[0], "models/gemini-4-hydrogen");
    assert_eq!(body[4], format!("proof-of-{hash}"));
    assert_eq!(body[3][3], 65_536);
}

#[tokio::test]
async fn plain_request_gets_one_joined_reply() {
    let (net, _, plugin, core) = setup();
    net.replies.lock().unwrap().push_back(reply(200, TOOL_CALL));
    let endpoint = AiStudio::endpoint().with_plugin(plugin.clone());
    let mut generation = core.generate(&endpoint, &hi(false), &GenerateOptions::default(), &CancelToken::new()).await.unwrap();
    let response = generation.take_response().unwrap();
    assert_eq!(plain_text(&response.content), "Let me check the current time in Paris for you.");
    assert!(response.content.iter().any(|b| matches!(b, Block::ToolCall(c) if c.name == "get_time")));
}

#[tokio::test]
async fn minute_limit_blocks_every_model_until_the_window_ends() {
    let (net, _, plugin, core) = setup();
    net.replies.lock().unwrap().push_back(reply(429, MINUTE_429));
    let endpoint = AiStudio::endpoint().with_plugin(plugin.clone());
    let error = core.generate(&endpoint, &hi(true), &GenerateOptions::default(), &CancelToken::new()).await.unwrap_err();
    assert!(error.to_string().contains("Generate requests per minute"), "{error}");
    // The fixture's window is long over, so every model waits only the one-second floor.
    let until = plugin.limited_until("gemini-3.8-flash").unwrap();
    assert_eq!(plugin.limited_until("gemma-4-31b-it"), Some(until));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    assert!(until <= now + 1000);
}

#[tokio::test]
async fn daily_limit_blocks_only_its_model() {
    let (net, _, plugin, core) = setup();
    net.replies.lock().unwrap().push_back(reply(429, r#"[,[8,"You exceeded your current quota. Please retry in 3h35m12s.",[]]]"#));
    let endpoint = AiStudio::endpoint().with_plugin(plugin.clone());
    assert!(core.generate(&endpoint, &hi(true), &GenerateOptions::default(), &CancelToken::new()).await.is_err());
    assert!(plugin.limited_until("gemini-4-hydrogen").is_some());
    assert_eq!(plugin.limited_until("gemini-3.8-flash"), None);
}

#[tokio::test]
async fn verification_request_marks_the_account() {
    let (net, _, plugin, core) = setup();
    net.replies.lock().unwrap().push_back(reply(403, r#"[,[7,"Your account must be verified before it can continue using the Gemini API."]]"#));
    let endpoint = AiStudio::endpoint().with_plugin(plugin.clone());
    assert!(core.generate(&endpoint, &hi(true), &GenerateOptions::default(), &CancelToken::new()).await.is_err());
    assert!(plugin.needs_verification());
    net.replies.lock().unwrap().push_back(reply(200, "[2]"));
    assert!(plugin.verified(&*net).await.unwrap());
    assert!(!plugin.needs_verification());
}

#[tokio::test]
async fn only_status_one_asks_for_verification() {
    let (net, _, plugin, _) = setup();
    for (status, verified) in [("[1]", false), ("[2]", true), ("[3]", true)] {
        net.replies.lock().unwrap().push_back(reply(200, status));
        assert_eq!(plugin.verified(&*net).await.unwrap(), verified, "{status}");
    }
}

const REFUSED: &str = r#"[,[7,"The caller does not have permission"]]"#;

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64
}

#[tokio::test]
async fn refusal_is_tried_again_on_a_reloaded_page() {
    let (net, browser, plugin, core) = setup();
    let endpoint = AiStudio::endpoint().with_plugin(plugin.clone());
    net.replies.lock().unwrap().extend([reply(403, REFUSED), reply(200, TOOL_CALL)]);
    let response = core.generate(&endpoint, &hi(false), &GenerateOptions::default(), &CancelToken::new()).await.unwrap().take_response().unwrap();
    assert!(!plain_text(&response.content).is_empty());
    assert_eq!(*browser.reloads.lock().unwrap(), 1);
    assert_eq!(browser.hashes.lock().unwrap().len(), 2);
    assert_eq!(plugin.denied_until("gemini-4-hydrogen"), None);
}

#[tokio::test]
async fn refusal_on_the_reloaded_page_turns_the_model_off() {
    let (net, browser, plugin, core) = setup();
    let endpoint = AiStudio::endpoint().with_plugin(plugin.clone());
    net.replies.lock().unwrap().extend([reply(403, REFUSED), reply(403, REFUSED)]);
    assert!(core.generate(&endpoint, &hi(true), &GenerateOptions::default(), &CancelToken::new()).await.is_err());
    assert_eq!(*browser.reloads.lock().unwrap(), 1);
    let until = plugin.denied_until("gemini-4-hydrogen").unwrap();
    assert!(until > now_ms() + 50_000 && until <= now_ms() + 60_000);
    assert_eq!(plugin.denied_until("gemini-3.8-flash"), None);
    assert!(!plugin.needs_verification());
    net.replies.lock().unwrap().extend([reply(200, "[]"), reply(200, "[2]"), reply(200, LIST_MODELS)]);
    plugin.check(&*net).await.unwrap();
    assert_eq!(plugin.denied_until("gemini-4-hydrogen"), None);
}

#[tokio::test]
async fn limits_without_a_time_wait_longer_each_time() {
    let (net, _, plugin, core) = setup();
    let endpoint = AiStudio::endpoint().with_plugin(plugin.clone());
    let mut waits = Vec::new();
    for _ in 0..3 {
        net.replies.lock().unwrap().push_back(reply(429, r#"[,[8,"Resource has been exhausted.",[]]]"#));
        assert!(core.generate(&endpoint, &hi(true), &GenerateOptions::default(), &CancelToken::new()).await.is_err());
        waits.push(plugin.limited_until("gemini-4-hydrogen").unwrap().saturating_sub(now_ms()).div_ceil(60_000));
    }
    assert_eq!(waits, [1, 5, 15]);
}

#[tokio::test]
async fn daily_or_zero_limit_lasts_until_the_quota_day_ends() {
    for message in ["You reached your daily limit for this model.", "Quota exceeded for metric x, limit: 0, model: gemini-4-hydrogen"] {
        let (net, _, plugin, core) = setup();
        net.replies.lock().unwrap().push_back(reply(429, &format!(r#"[,[8,"{message}",[]]]"#)));
        let endpoint = AiStudio::endpoint().with_plugin(plugin.clone());
        assert!(core.generate(&endpoint, &hi(true), &GenerateOptions::default(), &CancelToken::new()).await.is_err());
        // Pacific midnight falls on a whole UTC hour within the next day.
        let until = plugin.limited_until("gemini-4-hydrogen").unwrap();
        assert!(until % 3_600_000 == 0 && until - now_ms() <= 25 * 3_600_000, "{message}: {until}");
    }
}

#[tokio::test]
async fn thoughts_cut_at_max_tokens_end_in_an_error() {
    let (net, _, plugin, core) = setup();
    net.replies.lock().unwrap().push_back(reply(200, MAX_TOKENS));
    let endpoint = AiStudio::endpoint().with_plugin(plugin.clone());
    let mut generation = core.generate(&endpoint, &hi(true), &GenerateOptions::default(), &CancelToken::new()).await.unwrap();
    let mut failed = None;
    while let Some(event) = generation.next().await {
        if let Err(error) = event {
            failed = Some(error.to_string());
        }
    }
    assert!(failed.is_some_and(|e| e.contains("MAX_TOKENS")));
}

async fn failure_of(body: &str) -> ncore::Error {
    let (net, _, plugin, core) = setup();
    net.replies.lock().unwrap().push_back(reply(200, body));
    let endpoint = AiStudio::endpoint().with_plugin(plugin.clone());
    let mut generation = core.generate(&endpoint, &hi(true), &GenerateOptions::default(), &CancelToken::new()).await.unwrap();
    while let Some(event) = generation.next().await {
        if let Err(error) = event {
            return error;
        }
    }
    panic!("the stream went through");
}

#[tokio::test]
async fn a_refused_prompt_names_the_reason_and_keeps_the_answer() {
    let ncore::Error::Provider(error) = failure_of("[[[null,[4],[5]]]]").await else { panic!("a provider error") };
    assert_eq!((error.kind, error.code.as_deref()), (ncore::core::ErrorKind::Blocked, Some("PROHIBITED_CONTENT")));
    assert!(String::from_utf8_lossy(&error.raw).contains("[null,[4],[5]]"));
}

#[tokio::test]
async fn a_cut_answer_keeps_what_the_site_sent_last() {
    let body = r#"[[[[[[[null,"hi"]],"model"]]]],null,[13,"Internal error"]]"#;
    let ncore::Error::Transport(error) = failure_of(body).await else { panic!("a transport error") };
    let last = String::from_utf8(error.last.unwrap().to_vec()).unwrap();
    assert!(error.cut && last.contains("hi") && last.contains("Internal error"), "{last}");

    let ncore::Error::Transport(error) = failure_of("[[[null,null,nu").await else { panic!("a transport error") };
    assert!(error.cut && error.last.unwrap().ends_with(b"nu"));
}
