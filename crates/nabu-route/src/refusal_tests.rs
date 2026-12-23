//! Every provider: a refusal reaches the person in the provider's own words.

use std::sync::Arc;

use ncore::rt::{BoxFuture, boxed};
use ncore::{CancelToken, Core, Error, GenerateOptions, HttpRequest, HttpResponse, RunStop, Transport, TransportError};
use ncore::core::{Format, ProviderError, ir};
use ncore_tokio::HyperTransport;
use serde_json::json;

use crate::events::Events;
use crate::types::{Model, ModelRef, Refusal};
use crate::{Route, Router};

const WORDS: &str = "Come back after 18:40, says the provider";

/// Every request but the sign-in one is refused.
struct Refusing;

impl Transport for Refusing {
    fn send(&self, req: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, TransportError>> {
        boxed(async move {
            let (status, body) = if req.url.ends_with("/token") {
                (200, json!({"access_token":"t","expires_in":3599}))
            } else {
                (429, json!({"error":{"code":429,"status":"RESOURCE_EXHAUSTED","message":WORDS}}))
            };
            Ok(HttpResponse { status, headers: Vec::new(), body: Box::pin(futures_util::stream::once(async move { Ok(body.to_string().into()) })) })
        })
    }
}

fn router() -> (Router, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!("nabu-refusals-{}", crate::accounts_file::new_key()));
    std::fs::create_dir_all(&root).unwrap();
    (Router::load(&root, Arc::new(HyperTransport::new()), Arc::new(Refusing), None, Events::new(|_| {})), root)
}

fn model(id: &str) -> Model {
    Model { id: id.into(), name: id.into(), family: String::new(), efforts: Vec::new(), context: 0, output: 0, images: false, fast: false, older: false }
}

fn reference(provider: &str, model: &str) -> ModelRef {
    ModelRef { provider_id: provider.into(), model_id: model.into(), variant: None, fast: false }
}

#[tokio::test]
async fn a_refused_account_keeps_the_words_of_its_provider() {
    let (router, root) = router();
    let models = &router.models;
    let seeded = [
        ("claude-account", "m", models.claude.seed(model("m"))),
        ("chatgpt-account", "m", models.chatgpt.seed(model("m"))),
        ("claudeaccchat", "fixture", crate::claudeaccchat::add_fixture(&models.claudeaccchat, "chat", None)),
        ("zcode-account", "m", models.zcode.seed(model("m"))),
        ("grok-account", "m", models.grok.seed(model("m"))),
        ("workbuddy-account", "m", models.workbuddy.seed(model("m"))),
        ("deepai-account", "glm-5.3-flash", crate::deepai::tests::add(&models.deepai, "deepai", "0", "0")),
        ("agentrouter", "m", models.agentrouter.seed(model("m"))),
        ("coarena", "m", models.coarena.seed(model("m"))),
        ("clauden", "m", models.clauden.seed(model("m"))),
        ("gemini", "m", models.gemini.seed(model("m"))),
        ("nvidiabuild", "m", models.nvidia_build.seed(model("m"))),
    ];
    for (provider, id, key) in seeded {
        let picked = reference(provider, id);
        let route = Route { core: None, endpoint: ncore::Endpoint::new(Format::OpenAiChat, ""), options: GenerateOptions::default(), account: Some(key) };
        let code = if provider == "agentrouter" { "insufficient_quota" } else { "rate_limit_exceeded" };
        let body = json!({"error":{"code":code,"type":"rate_limit_error","message":WORDS}}).to_string();
        let error = ProviderError::parse(Format::OpenAiChat, Some(429), body.into());
        assert!(models.failover(&picked, &route, &mut RunStop::Failed(Error::Provider(error)), false).is_some(), "{provider}");

        let refused = models.refusals(&picked);
        let [account] = refused.as_slice() else { panic!("{provider}: {} accounts", refused.len()) };
        assert!(!account.name.is_empty(), "{provider}");
        assert!(matches!(&account.why, Refusal::Limit { message } if message.contains(WORDS)), "{provider}: {:?}", account.why);
        let other = models.refusals(&reference(provider, "another"));
        assert_eq!(other.len(), 1, "{provider}");
    }
    std::fs::remove_dir_all(root).ok();
}

#[tokio::test]
async fn codex_keeps_the_words_and_passes_the_answer_on() {
    let request = HttpRequest { method: "POST".into(), url: String::new(), headers: Vec::new(), body: Default::default() };
    let response = Refusing.send(request).await.unwrap();
    let (response, words) = crate::chatgpt::codex::refusal_words(response).await;
    assert_eq!((response.status, words.as_str()), (429, WORDS));
    let (_, again) = crate::chatgpt::codex::refusal_words(response).await;
    assert_eq!(again, WORDS);
}

#[tokio::test]
async fn waiting_antigravity_accounts_repeat_what_google_said() {
    let (router, root) = router();
    let picked = reference("antigravity", "gemini-3.8-pro");
    router.models.antigravity.seed(model("gemini-3.8-pro"));
    assert!(router.models.refusals(&picked).is_empty());
    let endpoint = router.models.antigravity.endpoint().unwrap();
    let core = Core::builder(Arc::new(Refusing)).build();
    let request = ir::Request {
        model: picked.model_id.clone(),
        messages: vec![ir::Message::new(ir::Role::User, vec![ir::Block::text("Hi")])],
        ..ir::Request::default()
    };
    // The second request finds every account waiting and is answered without Google
    for _ in 0..2 {
        let error = core.generate(&endpoint, &request, &GenerateOptions::default(), &CancelToken::new()).await.err().unwrap();
        assert!(error.to_string().contains(WORDS), "{error}");
    }
    let refused = router.models.refusals(&picked);
    assert!(matches!(refused.as_slice(), [account] if account.why == Refusal::Limit { message: WORDS.into() }));
    std::fs::remove_dir_all(root).ok();
}
