use super::*;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use nabu_protocol::{ClientMessage, Reply, Request};
use ncore::core::ir::{self, Block, Delta, Message, Role, StreamEvent};
use ncore_tokio::HyperTransport;
use serde_json::json;

#[derive(Default)]
struct Upstream {
    calls: Vec<String>,
    failures: HashMap<String, (StatusCode, &'static str)>,
}

fn bearer(headers: &HeaderMap) -> String {
    headers["authorization"].to_str().unwrap().strip_prefix("Bearer ").unwrap().into()
}

async fn completion(State(upstream): State<Arc<Mutex<Upstream>>>, headers: HeaderMap, Json(input): Json<Value>) -> Response {
    assert_eq!(input["model"], "example-model");
    assert_eq!(headers["x-test"], "custom header");
    let key = bearer(&headers);
    let mut upstream = upstream.lock().unwrap();
    upstream.calls.push(key.clone());
    if let Some(&(status, delay)) = upstream.failures.get(&key) {
        return (status, [("retry-after", delay)], Json(json!({"error": {"message": "test failure"}}))).into_response();
    }
    ([("content-type", "text/event-stream")], concat!(
        "data: {\"id\":\"completion\",\"model\":\"example-model\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"OK\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"completion\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n"
    ))
        .into_response()
}

async fn model_list(headers: HeaderMap) -> Response {
    match bearer(&headers).as_str() {
        "test-one" => Json(json!({"data": [
            {"id": "example-model", "name": "Vendor: Example", "context_length": 200000, "architecture": {"input_modalities": ["text", "image"]}, "supported_parameters": ["reasoning"]},
            {"id": "vendor/known-model"},
        ]}))
        .into_response(),
        _ => (StatusCode::UNAUTHORIZED, Json(json!({"error": {"message": "bad key"}}))).into_response(),
    }
}

fn temp_dir() -> PathBuf {
    let mut suffix = [0; 8];
    getrandom::fill(&mut suffix).unwrap();
    std::env::temp_dir().join(format!("nabu-custom-{:x}", u64::from_ne_bytes(suffix)))
}

async fn serve(upstream: Arc<Mutex<Upstream>>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/proxy/v2", listener.local_addr().unwrap());
    let app = Router::new()
        .route("/proxy/v2/chat/completions", post(completion))
        .route("/proxy/v2/models", get(model_list))
        .with_state(upstream);
    tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
    url
}

fn known() -> Vec<Model> {
    vec![Model {
        id: "known-model".into(),
        name: "Known".into(),
        family: "known".into(),
        efforts: vec!["low".into(), "high".into()],
        context: 1_000_000,
        output: 64_000,
        images: true,
        fast: false,
        older: false,
    }]
}

#[tokio::test]
async fn saves_lists_edits_and_routes_through_a_local_provider() {
    let dir = temp_dir();
    let upstream = Arc::new(Mutex::new(Upstream::default()));
    let url = serve(upstream.clone()).await;

    let server = crate::Server::new(&dir);
    let request: ClientMessage = serde_json::from_value(json!({
        "id": 1, "method": "saveCustomProvider", "params": {
            "id": "", "name": "Локальный провайдер", "kind": "advanced", "protocol": "openAiChat",
            "baseUrl": format!("{url}/chat/completions/"), "smartRouting": true,
            "models": [{"id": " example-model ", "name": "", "context": 128000, "input": 96000, "output": 4096}],
            "headers": {"X-Test": "custom header"},
            "keys": [{"type": "value", "value": "test-one"}, {"type": "value", "value": "test-two"}, {"type": "value", "value": "test-one"}],
            "edit": false,
        }
    }))
    .unwrap();
    let mut events = server.subscribe();
    server.handle(request.request).await.unwrap();
    assert!(matches!(events.try_recv(), Ok(nabu_protocol::Event::ProvidersChanged)));
    server.start().await;
    let Reply::Providers(providers) = server.handle(Request::Providers).await.unwrap() else { panic!("catalog reply") };
    let provider = providers.iter().find(|provider| provider.custom).unwrap();
    assert_eq!(provider.id, "lokalnyy-provayder");
    assert_eq!(provider.models[0].name, "example-model");
    assert_eq!(provider.models[0].context, 96_000);

    let saved = CustomProviders::load(&dir).get("lokalnyy-provayder").unwrap();
    assert_eq!(saved.config.base_url, url);
    assert_eq!(saved.keys.len(), 2);
    let saved_json = serde_json::to_string(&saved).unwrap();
    assert!(!saved_json.contains("test-one") && !saved_json.contains("test-two"));
    let model = ModelRef { provider_id: saved.config.id.clone(), model_id: "example-model".into(), variant: None, fast: false };
    let core = Core::builder(Arc::new(HyperTransport::new())).build();
    let send = |session| {
        let mut request = ir::Request {
            model: model.model_id.clone(),
            messages: vec![Message::new(Role::User, vec![Block::text("Hello")])],
            stream: true,
            ..Default::default()
        };
        let route = server.models.route(session, &model, &mut request).unwrap();
        let core = &core;
        async move {
            let mut stream = core.generate(&route.endpoint, &request, &route.options, &CancelToken::new()).await.unwrap();
            let mut text = String::new();
            while let Some(event) = stream.next().await {
                if let StreamEvent::Delta { delta: Delta::Text(part), .. } = event.unwrap() {
                    text.push_str(&part);
                }
            }
            assert_eq!(text, "OK");
        }
    };
    send("first").await;
    send("second").await;
    send("first").await;
    assert_eq!(std::mem::take(&mut upstream.lock().unwrap().calls), ["test-one", "test-two", "test-one"]);

    let mut config = saved.config;
    config.smart_routing = false;
    let keys = saved.keys.into_iter().map(|key| CustomKeyInput::Keep(key.id)).collect();
    server.handle(Request::SaveCustomProvider(SaveCustomProvider { config, keys, edit: true })).await.unwrap();
    send("third").await;
    send("fourth").await;
    upstream.lock().unwrap().failures.insert("test-one".into(), (StatusCode::TOO_MANY_REQUESTS, "0"));
    send("third").await;
    upstream.lock().unwrap().failures.remove("test-one");
    send("fourth").await;
    upstream.lock().unwrap().failures.insert("test-two".into(), (StatusCode::UNAUTHORIZED, "0"));
    send("fourth").await;
    send("third").await;
    assert_eq!(
        std::mem::take(&mut upstream.lock().unwrap().calls),
        ["test-one", "test-one", "test-one", "test-two", "test-two", "test-two", "test-one", "test-one"],
    );
    let statuses: Vec<AccountStatus> =
        server.models.custom.get("lokalnyy-provayder").unwrap().keys.into_iter().map(|key| key.status).collect();
    assert!(matches!(statuses[..], [AccountStatus::Work, AccountStatus::Error { .. }]));

    server.models.custom.check_keys(&core, "lokalnyy-provayder", || {}).await.unwrap();
    let statuses: Vec<AccountStatus> =
        server.models.custom.get("lokalnyy-provayder").unwrap().keys.into_iter().map(|key| key.status).collect();
    assert!(matches!(statuses[..], [AccountStatus::Work, AccountStatus::Error { .. }]));

    server.handle(Request::RemoveCustomProvider { id: "lokalnyy-provayder".into() }).await.unwrap();
    assert!(CustomProviders::load(&dir).get("lokalnyy-provayder").is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn probes_the_models_list_and_fills_known_limits() {
    let url = serve(Arc::default()).await;
    let providers = CustomProviders::load(&temp_dir());
    let core = Core::builder(Arc::new(HyperTransport::new())).build();
    let probe = |key: &str| ProbeCustomProvider {
        provider: None,
        base_url: format!("{url}/models"),
        key: Some(key.into()),
        protocol: None,
        headers: BTreeMap::new(),
    };
    let found = providers.probe(&core, &known(), probe("test-one")).await.unwrap();
    assert_eq!(found.protocol, ProviderProtocol::OpenAiChat);
    assert_eq!(found.base_url, url);
    let [first, second] = &found.models[..] else { panic!("two models") };
    assert_eq!((first.name.as_str(), first.context, first.images), ("Example", 200_000, true));
    assert_eq!((second.name.as_str(), second.context, second.output, second.images), ("Known Model", 1_000_000, 64_000, true));
    assert_eq!(first.efforts, ["low", "medium", "high"]);
    assert_eq!(second.efforts, ["low", "high"]);

    let refused = providers.probe(&core, &known(), probe("wrong")).await.unwrap_err();
    assert!(refused.contains("401"), "{refused}");
}

#[test]
fn reads_providers_saved_by_older_versions() {
    let raw = json!({"old": {
        "config": {"id": "old", "name": "Old", "protocol": "openAiChat", "baseUrl": "https://example.com/v1", "smartRouting": true,
            "models": [{"id": "gpt-x", "family": "GPT", "developer": "OpenAI", "version": "X"}, {"id": "plain"}]},
        "keys": [{"id": "a", "credential": {"Value": "secret"}}, {"id": "b", "credential": {"Env": "NABU_TEST_MISSING_ENV"}}],
    }});
    let saved = read_saved(raw.to_string().as_bytes()).unwrap();
    let old = &saved["old"];
    assert_eq!(old.config.kind, CustomKind::Standard);
    let names: Vec<&str> = old.config.models.iter().map(|model| model.name.as_str()).collect();
    assert_eq!(names, ["GPT X", "plain"]);
    assert!(old.keys == [StoredKey { id: "a".into(), value: "secret".into() }]);
}

#[test]
fn cleans_addresses_and_reads_list_shapes() {
    assert_eq!(clean_base("https://api.x.ai/v1/chat/completions/").unwrap(), "https://api.x.ai/v1");
    assert_eq!(clean_base(" https://api.anthropic.com/v1/messages ").unwrap(), "https://api.anthropic.com/v1");
    assert!(clean_base("https://user:pass@example.com").is_err());
    assert_eq!(models_url("https://api.anthropic.com", ProviderProtocol::AnthropicMessages), "https://api.anthropic.com/v1/models");
    assert_eq!(models_url("https://example.com/api/v1", ProviderProtocol::OpenAiChat), "https://example.com/api/v1/models");
    assert_eq!(roots("https://example.com/api", ProviderProtocol::Gemini), ["https://example.com/api", "https://example.com/api/v1beta"]);

    let anthropic = json!({"data": [{"type": "model", "id": "claude-x", "display_name": "Claude X", "max_input_tokens": 1000, "max_tokens": 64}]});
    let (protocol, models) = read_models(&anthropic).unwrap();
    assert_eq!(protocol, ProviderProtocol::AnthropicMessages);
    assert_eq!((models[0].model.name.as_str(), models[0].model.context, models[0].model.output), ("Claude X", 1000, 64));

    let gemini = json!({"models": [
        {"name": "models/gemini-x", "displayName": "Gemini X", "inputTokenLimit": 1048576, "supportedGenerationMethods": ["generateContent"]},
        {"name": "models/embedding", "supportedGenerationMethods": ["embedContent"]},
    ]});
    let (protocol, models) = read_models(&gemini).unwrap();
    assert_eq!(protocol, ProviderProtocol::Gemini);
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].model.id, "gemini-x");
    assert!(read_models(&json!({"error": "nope"})).is_none());
}

#[test]
fn merges_fresh_lists_with_user_choices() {
    let model = |id: &str, context| CustomModel {
        id: id.into(),
        name: id.into(),
        context,
        input: 0,
        output: 0,
        images: false,
        efforts: Vec::new(),
        protocol: None,
    };
    let merged = merge(&[model("a", 5), model("gone", 0)], vec![model("a", 0), model("new", 0)]);
    assert_eq!(merged, [model("a", 5), model("new", 0)]);
}

#[test]
fn makes_ids_from_names() {
    let taken = BTreeMap::new();
    assert_eq!(free_id("Польза крут!", &taken), "polza-krut");
    assert_eq!(free_id("Gemini", &taken), "gemini-2");
    assert_eq!(free_id("???", &taken), "custom");
    assert_eq!(hint("sk-polza-0123456789a91f"), "sk-polza…a91f");
}
