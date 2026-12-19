use super::add_fixture;
use super::*;
use futures_util::stream;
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
    quota.push(crate::types::Quota { family: "7d_oi".into(), remaining: 0.5, reset: None });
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
fn batch_cookie_lines_are_imported() {
    let raw = "# extracted\r\n\
        \n\
        sessionKey=sk-ant-one\r\n\
        sk-ant-two\n\
        Cookie: sessionKey=sk-ant-three; lastActiveOrg=org-3;\n";
    let batch = cookies::import_many(raw).unwrap();
    assert_eq!(batch.len(), 3);
    assert_eq!(cookies::header(&batch[0], "/"), "sessionKey=sk-ant-one");
    assert_eq!(cookies::header(&batch[1], "/"), "sessionKey=sk-ant-two");
    assert_eq!(
        cookies::header(&batch[2], "/"),
        "sessionKey=sk-ant-three; lastActiveOrg=org-3"
    );
    assert!(cookies::import_many("sessionKey=x\r\nInjected: x").is_err());
    assert!(cookies::import_many("# only comments\n\n").is_err());
    let netscape = "# Netscape HTTP Cookie File\n.claude.ai\tTRUE\t/\tTRUE\t9999999999\tsessionKey\tk\n";
    assert_eq!(cookies::import_many(netscape).unwrap().len(), 1);
}

#[tokio::test]
async fn batch_import_keeps_valid_accounts_when_one_fails() {
    struct MultiMock;
    impl Transport for MultiMock {
        fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, TransportError>> {
            boxed(async move {
                let cookie = request
                    .headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("cookie"))
                    .map(|(_, v)| v.as_str())
                    .unwrap_or_default();
                let (status, body) = if cookie.contains("bad") {
                    (403, json!({"error":"unauthorized"}).to_string())
                } else {
                    let email = if cookie.contains("first") { "one@example.com" } else { "two@example.com" };
                    let account = json!({"email_address":email,"memberships":[{"organization":{"uuid":"11111111-1111-4111-8111-111111111111","claude_ai_bootstrap_models_config":[{"model":"claude-test","name":"Test","hard_limit":200000}]}}]});
                    (
                        200,
                        json!({"account":account,"model_selector_config":[{"id":"chat","models":[{"id":"claude-test","capabilities":{"mm_images":true},"thinking":{"effort_options":[{"id":"low"},{"id":"high"}]}}]}]}).to_string(),
                    )
                };
                Ok(HttpResponse {
                    status,
                    headers: vec![("content-type".into(), "application/json".into())],
                    body: Box::pin(stream::once(async move { Ok(body.into()) })),
                })
            })
        }
    }
    let root = std::env::temp_dir().join(format!("nabu-chat-batch-{}", crate::accounts_file::new_key()));
    let (events, _) = broadcast::channel(16);
    let accounts = Accounts::load(&root, Arc::new(MultiMock), events);
    accounts.import("sessionKey=bad\nsessionKey=first\nsessionKey=second\n").await.unwrap();
    let mut emails: Vec<_> = accounts.list().into_iter().map(|a| a.email).collect();
    emails.sort();
    assert_eq!(emails, ["one@example.com", "two@example.com"]);
    assert!(accounts.import("sessionKey=bad\nsessionKey=bad2").await.is_err());
    let _ = std::fs::remove_dir_all(&root);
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
