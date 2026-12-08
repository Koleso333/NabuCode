use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use nabu_protocol::{AccountStatus, Model, Quota};
use ncore::core::ProviderError;
use ncore::{
    CancelToken, Core, Format, HttpRequest, InboundRequest, PassthroughBody, PassthroughOptions,
    Transport,
};
use ncore_antigravity::{Account, Antigravity, consts, oauth, quota};
use ncore_tokio::HyperTransport;
use serde_json::{Value, json};

use super::models;

// Cheapest models first; a check only needs one short answer.
const PROBE_MODELS: [&str; 3] = [
    "gemini-3.5-flash-lite",
    "gemini-3.1-flash-lite",
    "gemini-3-flash",
];

pub struct Report {
    pub tier: Option<String>,
    pub models: Vec<Model>,
    pub levels: HashMap<String, Vec<String>>,
    /// Every upstream model id the account lists, levels included.
    pub served: HashSet<String>,
    pub quota: Vec<Quota>,
    pub status: AccountStatus,
}

/// Token, tier and model list; with `probe` also one real request through the account.
/// Without it the account's state comes from its quota, as in the client.
pub async fn check(net: &Arc<HyperTransport>, account: &Account, probe: bool) -> Report {
    let mut report = Report {
        tier: None,
        models: Vec::new(),
        levels: HashMap::new(),
        served: HashSet::new(),
        quota: Vec::new(),
        status: AccountStatus::Unchecked,
    };
    let token = match oauth::refresh(
        oauth::Sender::Transport(&**net),
        account.oauth_refresh_token(),
    )
    .await
    {
        Ok(t) => t.token,
        Err(e) => {
            report.status = AccountStatus::Error {
                message: format!("Token refresh failed: {e}"),
            };
            return report;
        }
    };
    match quota::load_tier(&**net, &token).await {
        Ok((tier, _)) => report.tier = Some(tier),
        Err(e) => {
            report.status = AccountStatus::Error {
                message: format!("Could not read the plan: {e}"),
            };
            return report;
        }
    }
    match fetch_models(net, &token, account).await {
        Ok(reply) => {
            report.models = models::chat_models(&reply);
            report.levels = models::levels(&reply);
            report.served = reply["models"].as_object().into_iter().flatten().map(|(id, _)| id.clone()).collect();
            report.quota = models::quotas(&reply);
        }
        Err(message) => {
            report.status = AccountStatus::Error { message };
            return report;
        }
    }
    report.status = if probe {
        probe_account(net, account, &report.models, &report.quota).await
    } else {
        quota_status(&report.quota)
    };
    report
}

/// Only the quota: a fresh token and the model list it comes with, without the plan or a probe.
pub async fn quota(net: &HyperTransport, account: &Account) -> Result<Vec<Quota>, String> {
    let token = oauth::refresh(oauth::Sender::Transport(net), account.oauth_refresh_token())
        .await
        .map_err(|e| format!("Token refresh failed: {e}"))?
        .token;
    Ok(models::quotas(&fetch_models(net, &token, account).await?))
}

async fn fetch_models(
    net: &HyperTransport,
    token: &str,
    account: &Account,
) -> Result<Value, String> {
    let mut headers = consts::client_headers();
    headers.push(("authorization".into(), format!("Bearer {token}")));
    let body = json!({ "project": account.project() }).to_string();
    let mut last = String::new();
    for base in [consts::ENDPOINT_DAILY, consts::ENDPOINT_PROD] {
        let req = HttpRequest {
            method: "POST".into(),
            url: format!("{base}/v1internal:fetchAvailableModels"),
            headers: headers.clone(),
            body: body.clone().into(),
        };
        let resp = net
            .send(req)
            .await
            .map_err(|e| format!("Model list request failed: {e}"))?;
        let status = resp.status;
        let raw = oauth::read_body(resp).await.map_err(|e| e.to_string())?;
        if status < 400 {
            return serde_json::from_slice(&raw).map_err(|e| format!("Bad model list: {e}"));
        }
        last = format!(
            "Model list: HTTP {status} {}",
            String::from_utf8_lossy(&raw)
        );
    }
    Err(last)
}

/// A 429 with quota left in the model's family is a temporary rate limit, not an exhausted account.
fn has_quota(models: &[Model], quota: &[Quota], model: &str) -> bool {
    let Some(family) = models.iter().find(|m| m.id == model).map(|m| &m.family) else {
        return false;
    };
    quota
        .iter()
        .find(|q| &q.family == family)
        .is_some_and(|q| q.remaining > 0.0)
}

/// Google sends verification and ban appeal links somewhere in a 403's `details`.
fn account_link(raw: &[u8]) -> Option<String> {
    fn find(value: &Value) -> Option<String> {
        match value {
            Value::Object(map) => ["validation_url", "appeal_url"]
                .iter()
                .find_map(|key| map.get(*key).and_then(Value::as_str))
                .map(str::to_owned)
                .or_else(|| map.values().find_map(find)),
            Value::Array(items) => items.iter().find_map(find),
            _ => None,
        }
    }
    find(&serde_json::from_slice(raw).ok()?).filter(|url| url.starts_with("https://"))
}

fn error_message(status: u16, error: &ProviderError) -> String {
    let mut message = format!("HTTP {status}: {}", error.message.trim());
    if let Some(url) = account_link(&error.raw) {
        message.push('\n');
        message.push_str(&url);
    }
    message
}

/// A 403 from a chat that is about the whole account (ban or verification), as the account's error.
pub fn account_error(raw: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(raw);
    if !text.contains("TOS_VIOLATION") && account_link(raw).is_none() {
        return None;
    }
    let error = ProviderError::parse(Format::Gemini, Some(403), raw.to_vec().into());
    Some(error_message(403, &error))
}

/// Like the client, the account is at its limit only when every quota it shows is used up.
fn quota_status(quota: &[Quota]) -> AccountStatus {
    if quota.is_empty() || quota.iter().any(|q| q.remaining > 0.0) {
        return AccountStatus::Work;
    }
    let reset = quota.iter().filter_map(|q| q.reset.as_deref()).min();
    AccountStatus::Limit {
        message: format!("Every quota is used up until {}", reset.unwrap_or("its reset")),
    }
}

async fn probe_account(
    net: &Arc<HyperTransport>,
    account: &Account,
    models: &[Model],
    quota: &[Quota],
) -> AccountStatus {
    let Some(model) = PROBE_MODELS
        .iter()
        .find(|p| models.iter().any(|m| m.id == **p))
        .map(|p| p.to_string())
        .or_else(|| {
            models
                .iter()
                .find(|m| m.family == "gemini")
                .map(|m| m.id.clone())
        })
    else {
        return AccountStatus::Error {
            message: "The account lists no Gemini model to test with".into(),
        };
    };

    let core = Core::builder(net.clone()).build();
    let endpoint =
        Antigravity::endpoint().with_plugin(Arc::new(Antigravity::new(vec![account.clone()])));
    let body = json!({
        "contents": [{"role": "user", "parts": [{"text": "hi"}]}],
        "generationConfig": {"maxOutputTokens": 64},
    });
    let req = InboundRequest {
        method: "POST".into(),
        path_and_query: format!("/v1beta/models/{model}:generateContent"),
        headers: vec![("content-type".into(), "application/json".into())],
        body: body.to_string().into(),
    };
    let resp = match core
        .passthrough(
            &endpoint,
            req,
            PassthroughOptions::default(),
            &CancelToken::new(),
        )
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return AccountStatus::Error {
                message: e.to_string(),
            };
        }
    };
    if resp.status < 400 {
        return AccountStatus::Work;
    }
    let bytes = match resp.body {
        PassthroughBody::Full { bytes, .. } => bytes,
        PassthroughBody::Stream(_) => Default::default(),
    };
    let error = ProviderError::parse(Format::Gemini, Some(resp.status), bytes);
    let message = error_message(resp.status, &error);
    if resp.status == 429 {
        if has_quota(models, quota, &model) {
            return AccountStatus::Work;
        }
        AccountStatus::Limit { message }
    } else {
        AccountStatus::Error { message }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_links_are_found_in_error_details() {
        let body = br#"{"error":{"code":403,"message":"Verify your account to continue.","status":"PERMISSION_DENIED","details":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"VALIDATION_REQUIRED","metadata":{"validation_url":"https://accounts.google.com/signin/continue?x=1"}}]}}"#;
        assert_eq!(account_link(body).as_deref(), Some("https://accounts.google.com/signin/continue?x=1"));
        assert_eq!(account_link(br#"{"error":{"code":403}}"#), None);
        let ban = br#"{"error":{"code":403,"message":"Banned.","details":[{"reason":"TOS_VIOLATION","metadata":{"appeal_url":"https://support.google.com/x"}}]}}"#;
        assert_eq!(account_error(ban).as_deref(), Some("HTTP 403: Banned.\nhttps://support.google.com/x"));
        assert_eq!(account_error(br#"{"error":{"code":403,"message":"Model denied"}}"#), None);
    }

    #[test]
    fn limit_only_when_every_quota_is_used_up() {
        let quota = |family: &str, remaining: f64| Quota { family: family.into(), remaining, reset: Some("2026-12-07T00:00:00Z".into()) };
        assert_eq!(quota_status(&[quota("gemini", 0.0), quota("claude", 0.4)]), AccountStatus::Work);
        assert!(matches!(quota_status(&[quota("gemini", 0.0), quota("claude", 0.0)]), AccountStatus::Limit { .. }));
        assert_eq!(quota_status(&[]), AccountStatus::Work);
    }
}
