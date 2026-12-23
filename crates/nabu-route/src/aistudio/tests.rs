use futures_util::StreamExt;
use ncore::core::ir::{Block, Delta, Message, Request, Role, StreamEvent, plain_text};
use ncore::{CancelToken, Core};
use ncore_tokio::{HyperTransport, Proxy};

use super::*;

#[test]
fn email_is_the_first_address_google_lists() {
    let text = r#"["gaia.l.a.r",[["gaia.l.a",1,"Some Name","someone@gmail.com","https://lh3/photo",1,1,0,null,1,"1234",null,null,null,null,1]]]"#;
    assert_eq!(email_of(text).as_deref(), Some("someone@gmail.com"));
    assert_eq!(email_of("not json"), None);
}

/// Runs on a signed-in profile in place (never a copy); nothing else may use the profile meanwhile.
/// Chrome and requests go through the proxy.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs AISTUDIO_PROFILE, a signed-in profile folder no other Chrome uses"]
async fn live_profile_checks_and_answers() {
    let page = Arc::new(Page::new(PathBuf::from(std::env::var("AISTUDIO_PROFILE").unwrap())));
    // Chrome must close itself: a killed one may lose the rotated sign-in cookie.
    let outcome = tokio::spawn(live_run(page.clone())).await;
    page.close().await;
    outcome.unwrap();
}

/// Idle browser is closed only when quiet long enough and never while a tab of it is held.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs AISTUDIO_PROFILE, a signed-in profile folder no other Chrome uses"]
async fn live_idle_browser_closes_unless_held() {
    use ncore_aistudio::Browser as _;
    use page::Usage;
    let page = Arc::new(Page::new(PathBuf::from(std::env::var("AISTUDIO_PROFILE").unwrap())));
    assert!(matches!(page.usage(), Usage::Closed));
    page.session().await.unwrap();
    assert!(matches!(page.usage(), Usage::Idle(_)));
    page.close_idle(Duration::from_secs(3600)).await;
    assert!(matches!(page.usage(), Usage::Idle(_)));
    let tab = page.new_tab().await.unwrap();
    assert!(matches!(page.usage(), Usage::Busy));
    page.close_idle(Duration::ZERO).await;
    assert!(matches!(page.usage(), Usage::Busy));
    tab.close().await;
    drop(tab);
    assert!(matches!(page.usage(), Usage::Idle(_)));
    page.close_idle(Duration::ZERO).await;
    assert!(matches!(page.usage(), Usage::Closed));
}

/// Prints each request the plugin sends, without cookies and signatures.
struct Shown(HyperTransport);

impl ncore::Transport for Shown {
    fn send(&self, req: ncore::HttpRequest) -> ncore::rt::BoxFuture<'_, Result<ncore::HttpResponse, ncore::TransportError>> {
        if req.url.ends_with("GenerateContent") {
            for (k, v) in &req.headers {
                let hidden = ["cookie", "authorization"].contains(&k.as_str());
                println!("  {k}: {}", if hidden { "…" } else { v });
            }
            let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            let shown: Vec<_> = body.as_array().unwrap().iter().enumerate().map(|(i, v)| if i == 4 { serde_json::json!(format!("<proof {}>", v.as_str().map_or(0, str::len))) } else { v.clone() }).collect();
            println!("  body {}", serde_json::Value::Array(shown));
            if let Ok(path) = std::env::var("AISTUDIO_DUMP") {
                let dump = serde_json::json!({ "url": req.url, "headers": req.headers, "body": String::from_utf8_lossy(&req.body) });
                std::fs::write(path, dump.to_string()).unwrap();
            }
        }
        self.0.send(req)
    }
}

/// Prints the hash each proof is made for.
struct Told(Arc<Page>);

impl ncore_aistudio::Browser for Told {
    fn proof<'a>(&'a self, hash: &'a str) -> ncore::rt::BoxFuture<'a, Result<String, String>> {
        println!("  proof for {hash}");
        self.0.proof(hash)
    }

    fn session(&self) -> ncore::rt::BoxFuture<'_, Result<ncore_aistudio::Session, String>> {
        self.0.session()
    }

    fn reload(&self) -> ncore::rt::BoxFuture<'_, Result<(), String>> {
        println!("  reload");
        self.0.reload()
    }
}

async fn live_run(page: Arc<Page>) {
    let net = Arc::new(Shown(HyperTransport::with_proxy(Some(Proxy::parse(nabu_network::proxy_url()).unwrap()))));
    let plugin = Arc::new(ncore_aistudio::AiStudio::new(Arc::new(Told(page))));
    let check = plugin.check(&*net).await.unwrap();
    println!("pro {}, verified {}, models {}", check.pro, check.verified, check.models.len());
    let model = std::env::var("AISTUDIO_MODEL").unwrap_or("gemini-3.8-flash".into());
    let core = Core::builder(net).build();
    let endpoint = ncore_aistudio::AiStudio::endpoint().with_plugin(plugin.clone());
    for stream in [false, true] {
        let request = Request {
            model: model.clone(),
            messages: vec![Message::new(Role::User, vec![Block::text("Reply with the single word OK.")])],
            stream,
            ..Default::default()
        };
        let mut generation = match core.generate(&endpoint, &request, &Default::default(), &CancelToken::new()).await {
            Ok(generation) => generation,
            Err(error) => panic!("stream {stream}: {error:?}"),
        };
        let mut text = String::new();
        if stream {
            while let Some(event) = generation.next().await {
                if let StreamEvent::Delta { delta: Delta::Text(t), .. } = event.unwrap() {
                    text.push_str(&t);
                }
            }
        } else {
            text = plain_text(&generation.take_response().unwrap().content);
        }
        println!("stream {stream}: {text:?}");
        assert!(text.contains("OK"));
    }
}

#[test]
fn working_account_serves_its_models() {
    let dir = std::env::temp_dir().join(format!("aistudio-route-{}", random_folder()));
    let net = Arc::new(HyperTransport::with_proxy(None));
    let accounts = Accounts::load(&dir, net, broadcast::channel(4).0);
    accounts.add("p".into(), "a@b.c".into());
    {
        let mut state = accounts.state.lock().unwrap();
        let entry = &mut state.entries[0];
        entry.status = AccountStatus::Work;
        entry.models = vec![model_row(ncore_aistudio::Model {
            id: "gemini-3.8-flash".into(),
            name: "Gemini 3.8 Flash".into(),
            efforts: vec!["low".into(), "medium".into()],
            default_effort: None,
            context: 1,
            output: 1,
        })];
    }
    let model = ModelRef { provider_id: ID.into(), model_id: "gemini-3.8-flash".into(), variant: Some("medium".into()), fast: false };
    let routed = accounts.route(&model);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(routed.is_ok(), "{:?}", routed.err());
}

#[test]
fn free_priority_routes_to_a_free_account_first() {
    let dir = std::env::temp_dir().join(format!("aistudio-free-{}", random_folder()));
    let net = Arc::new(HyperTransport::with_proxy(None));
    let accounts = Accounts::load(&dir, net, broadcast::channel(4).0);
    let pro = accounts.add("pro".into(), "pro@b.c".into());
    let free = accounts.add("free".into(), "free@b.c".into());
    {
        let mut state = accounts.state.lock().unwrap();
        for (entry, pro) in state.entries.iter_mut().zip([true, false]) {
            entry.status = AccountStatus::Work;
            entry.pro = Some(pro);
            entry.models = vec![model_row(ncore_aistudio::Model {
                id: "gemini-3.8-flash".into(),
                name: "Gemini 3.8 Flash".into(),
                efforts: vec![],
                default_effort: None,
                context: 1,
                output: 1,
            })];
        }
    }
    let model = ModelRef { provider_id: ID.into(), model_id: "gemini-3.8-flash".into(), variant: None, fast: false };
    let first = accounts.route(&model).unwrap().account;
    accounts.set_prefer_free(true).unwrap();
    let preferred = accounts.route(&model).unwrap().account;
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(first, Some(pro));
    assert_eq!(preferred, Some(free));
}

#[test]
fn a_waiting_account_repeats_what_the_site_said() {
    let mut entry = entry(&Default::default(), Path::new(""), "key".into(), None, &SavedAccount { profile: "p".into() });
    let model = ModelRef { provider_id: ID.into(), model_id: "gemini-3.8-pro".into(), variant: None, fast: false };
    let words = |entry: &Entry| match entry.waiting(&model, "The request limit is reached", 0) {
        Refusal::Limit { message } => message,
        other => panic!("{other:?}"),
    };
    assert!(words(&entry).starts_with("The request limit is reached (next try after 1970"));
    entry.refused.insert(model.model_id.clone(), "You've reached your usage limit".into());
    assert!(words(&entry).starts_with("You've reached your usage limit (next try after 1970"));
}
