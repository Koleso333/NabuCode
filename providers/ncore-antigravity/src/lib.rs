pub mod account;
pub mod consts;
pub mod oauth;
pub mod quota;
pub mod request;
pub mod schema;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use ncore::core::SseEvent;
use ncore::core::json::{self, JsonPath};
use ncore::rt::{BoxFuture, boxed};
use ncore::{
    Endpoint, Error, EventAction, Format, Hook, HttpRequest, HttpResponse, Interests, Middleware,
    Next, RequestCtx,
};
use serde_json::Value;

pub use account::Account;
use consts::{ENDPOINT_DAILY, ENDPOINT_PROD, Family, GEMINI_MAX_OUTPUT_TOKENS, client_headers};
use oauth::Sender;

const NAME: &str = "antigravity";
const MAX_STICKY: usize = 1000;

/// Tunables; defaults match ReProxy.
#[derive(Debug, Clone)]
pub struct Config {
    /// Cloud Code hosts tried in order for each account; the CLI generates only on daily.
    pub endpoints: Vec<String>,
    /// Cap on Gemini `maxOutputTokens`; `None` leaves it to the backend.
    pub gemini_max_output_tokens: Option<u64>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            endpoints: vec![ENDPOINT_DAILY.into()],
            gemini_max_output_tokens: Some(GEMINI_MAX_OUTPUT_TOKENS),
        }
    }
}

struct Token {
    value: String,
    expires: Instant,
}

/// An account left alone for a while, on one model or on all (an empty model).
struct Cooldown {
    until: Instant,
    /// The words the account was refused with.
    reason: String,
}

#[derive(Default)]
struct State {
    next_account: usize,
    tokens: HashMap<String, Token>,
    cooldowns: HashMap<(String, String), Cooldown>,
    /// Account each conversation last went through; thinking signatures only verify there.
    sticky: HashMap<String, String>,
}

/// What the caller knows about its accounts from their model lists.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Routes {
    /// Models Cloud Code serves only per thinking level, as `{model}-{level}`: model → its levels.
    pub levels: HashMap<String, Vec<String>>,
    /// Upstream model ids each account serves, by email; an account missing here is tried for any model.
    pub served: HashMap<String, HashSet<String>>,
    /// Accounts tried before the rest.
    pub preferred: HashSet<String>,
}

/// Hears about a 403 an account got: its email and the error body.
pub type Reporter = Arc<dyn Fn(&str, &[u8]) + Send + Sync>;

pub type AccountTransport = Arc<dyn Fn(&str) -> Arc<dyn ncore::Transport> + Send + Sync>;

/// Serves Gemini-format requests through Google Cloud Code with OAuth accounts and failover.
pub struct Antigravity {
    transport: Mutex<Option<AccountTransport>>,
    accounts: Vec<Account>,
    config: Config,
    routes: Mutex<Routes>,
    reporter: Mutex<Option<Reporter>>,
    state: Mutex<State>,
}

/// Statuses after which the next endpoint or account is tried.
pub fn is_failover(status: u16) -> bool {
    matches!(status, 401 | 402 | 403 | 408 | 429) || status >= 500
}

pub(crate) fn fail(message: impl Into<String>) -> Error {
    Error::Plugin {
        name: NAME.into(),
        message: message.into(),
    }
}

impl Antigravity {
    pub fn new(accounts: Vec<Account>) -> Self {
        Self::with_config(accounts, Config::default())
    }

    pub fn with_config(accounts: Vec<Account>, config: Config) -> Self {
        Self {
            accounts: accounts.into_iter().filter(|a| a.enabled).collect(),
            config,
            routes: Mutex::default(),
            reporter: Mutex::default(),
            transport: Mutex::default(),
            state: Mutex::default(),
        }
    }

    pub fn set_routes(&self, routes: Routes) {
        *self.routes.lock().unwrap() = routes;
    }

    /// Bans and verification requests come only as a 403 on a real request, so the caller learns of them here.
    pub fn set_transport(&self, resolve: AccountTransport) {
        *self.transport.lock().unwrap() = Some(resolve);
    }

    pub fn set_reporter(&self, reporter: Reporter) {
        *self.reporter.lock().unwrap() = Some(reporter);
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Gemini endpoint; the base URL is a placeholder, the middleware picks the real host.
    pub fn endpoint() -> Endpoint {
        Endpoint::new(Format::Gemini, ENDPOINT_PROD).with_signature_namespace(NAME)
    }

    /// Accounts serving `model`: the conversation's own first, then preferred ones, each group round-robin.
    fn ordered(&self, model: &str, conversation: &str) -> Vec<&Account> {
        let routes = self.routes.lock().unwrap().clone();
        let n = self.accounts.len();
        let start = {
            let mut s = self.state.lock().unwrap();
            let start = s.next_account % n.max(1);
            s.next_account = (start + 1) % n.max(1);
            start
        };
        let now = Instant::now();
        let mut state = self.state.lock().unwrap();
        state.cooldowns.retain(|_, cooldown| cooldown.until > now);
        let sticky = state.sticky.get(conversation).cloned();
        let mut ordered: Vec<&Account> = (0..n)
            .map(|i| &self.accounts[(start + i) % n])
            .filter(|a| routes.served.get(&a.email).is_none_or(|models| models.contains(model)))
            .filter(|a| {
                !state
                    .cooldowns
                    .contains_key(&(a.email.clone(), String::new()))
                    && !state
                        .cooldowns
                        .contains_key(&(a.email.clone(), model.to_owned()))
            })
            .collect();
        ordered.sort_by_key(|a| !routes.preferred.contains(&a.email));
        if let Some(i) = ordered.iter().position(|a| Some(&a.email) == sticky.as_ref()) {
            let own = ordered.remove(i);
            ordered.insert(0, own);
        }
        ordered
    }

    fn remember(&self, conversation: &str, email: &str) {
        let mut state = self.state.lock().unwrap();
        if state.sticky.len() >= MAX_STICKY && !state.sticky.contains_key(conversation) {
            state.sticky.clear();
        }
        state.sticky.insert(conversation.to_owned(), email.to_owned());
    }

    /// The refusal `email` waits out on `model`, a model of the list the person picks from.
    pub fn refusal(&self, email: &str, model: &str) -> Option<String> {
        let mut ids = vec![String::new(), model.to_owned()];
        let levels = self.routes.lock().unwrap().levels.get(model).cloned().unwrap_or_default();
        ids.extend(levels.into_iter().map(|level| format!("{model}-{level}")));
        let state = self.state.lock().unwrap();
        ids.into_iter()
            .filter_map(|id| state.cooldowns.get(&(email.to_owned(), id)))
            .find(|cooldown| cooldown.until > Instant::now())
            .map(|cooldown| cooldown.reason.clone())
    }

    fn cool_down(&self, email: &str, model: &str, duration: Duration, reason: &str) {
        let key = (email.to_owned(), model.to_owned());
        let until = Instant::now() + duration;
        let mut state = self.state.lock().unwrap();
        let slot = state.cooldowns.entry(key).or_insert(Cooldown { until, reason: String::new() });
        slot.until = slot.until.max(until);
        if !reason.is_empty() {
            slot.reason = reason.to_owned();
        }
    }

    fn retry_delay(response: &HttpResponse) -> Duration {
        response
            .header("retry-after")
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| Duration::from_secs_f64(v.clamp(1.0, 300.0)))
            .unwrap_or(Duration::from_secs(30))
    }

    async fn token(&self, next: Next<'_>, account: &Account) -> Result<String, Error> {
        if let Some(t) = self.state.lock().unwrap().tokens.get(&account.email)
            && t.expires > Instant::now()
        {
            return Ok(t.value.clone());
        }
        let net = self.transport.lock().unwrap().as_ref().map(|resolve| resolve(&account.email));
        let sender = net.as_deref().map(Sender::Transport).unwrap_or(Sender::Next(next));
        let fresh = oauth::refresh(sender, account.oauth_refresh_token()).await?;
        let margin = Duration::from_secs(60);
        let ttl = fresh
            .expires_in
            .saturating_sub(margin)
            .max(Duration::from_secs(30));
        self.state.lock().unwrap().tokens.insert(
            account.email.clone(),
            Token {
                value: fresh.token.clone(),
                expires: Instant::now() + ttl,
            },
        );
        Ok(fresh.token)
    }

    fn invalidate(&self, email: &str) {
        self.state.lock().unwrap().tokens.remove(email);
    }

    // The CLI asks for SSE only through `?alt=sse`, without an `accept` header.
    fn headers(token: &str, model: &str) -> Vec<(String, String)> {
        let mut h = client_headers();
        h.push(("authorization".into(), format!("Bearer {token}")));
        if consts::family(model) == Family::Claude && consts::is_thinking(model) {
            h.push((
                "anthropic-beta".into(),
                "interleaved-thinking-2025-05-14".into(),
            ));
        }
        h
    }

    /// The CLI always streams; a plain `generateContent` caller gets the stream joined into one reply.
    async fn joined(resp: HttpResponse) -> Result<HttpResponse, Error> {
        let raw = oauth::read_body(resp).await?;
        let body = Bytes::from(request::join_stream(&raw).to_string());
        Ok(HttpResponse {
            status: 200,
            headers: vec![("content-type".into(), "application/json".into())],
            body: Box::pin(futures_util::stream::once(async move { Ok(body) })),
        })
    }

    /// The words of a refusal; the response stays whole.
    async fn words(resp: HttpResponse) -> Result<(HttpResponse, String), Error> {
        let (status, headers) = (resp.status, resp.headers.clone());
        let raw = oauth::read_body(resp).await?;
        let answer: Value = serde_json::from_slice(&raw).unwrap_or_default();
        let message = ["/error/message", "/0/error/message"].into_iter().find_map(|path| answer.pointer(path)?.as_str());
        let words = match message {
            Some(message) => message.to_owned(),
            None => format!("HTTP {status} {}", String::from_utf8_lossy(&raw).chars().take(500).collect::<String>()),
        };
        let body = Box::pin(futures_util::stream::once(async move { Ok(raw) }));
        Ok((HttpResponse { status, headers, body }, words))
    }

    async fn report(&self, email: &str, resp: HttpResponse) -> Result<HttpResponse, Error> {
        let Some(reporter) = self.reporter.lock().unwrap().clone() else {
            return Ok(resp);
        };
        let headers = resp.headers.clone();
        let raw = oauth::read_body(resp).await?;
        reporter(email, &raw);
        Ok(HttpResponse {
            status: 403,
            headers,
            body: Box::pin(futures_util::stream::once(async move { Ok(raw) })),
        })
    }

    async fn send(&self, req: HttpRequest, next: Next<'_>) -> Result<HttpResponse, Error> {
        let (model, method) = request::parse_gemini_url(&req.url)
            .ok_or_else(|| fail(format!("not a Gemini model URL: {}", req.url)))?;
        let streaming = match method.as_str() {
            "streamGenerateContent" => true,
            "generateContent" => false,
            other => return Err(fail(format!("unsupported method {other}"))),
        };
        let google: Value =
            serde_json::from_slice(&req.body).map_err(|e| fail(format!("request body: {e}")))?;
        let levels = self.routes.lock().unwrap().levels.clone();
        let model = request::leveled_model(&model, &google, &levels);
        if self.accounts.is_empty() {
            return Err(fail("no accounts configured"));
        }
        if self.config.endpoints.is_empty() {
            return Err(fail("no endpoints configured"));
        }
        let mut last: Option<HttpResponse> = None;
        let mut last_err = None;
        let conversation = request::conversation(&google);
        for account in self.ordered(&model, &conversation) {
            let token = match self.token(next, account).await {
                Ok(t) => t,
                Err(e) => {
                    self.cool_down(&account.email, "", Duration::from_secs(30), &e.to_string());
                    last_err = Some(e);
                    continue;
                }
            };
            let project = account
                .project()
                .unwrap_or_else(|| consts::DEFAULT_PROJECT_ID.into());
            let session = request::session_id(&account.email, &conversation);
            let body = request::envelope(google.clone(), &model, &project, &session, &conversation);
            let body = Bytes::from(body.to_string());
            let mut reason = String::new();
            for base in &self.config.endpoints {
                let attempt = HttpRequest {
                    method: "POST".into(),
                    url: format!("{}/v1internal:streamGenerateContent?alt=sse", base.trim_end_matches('/')),
                    headers: Self::headers(&token, &model),
                    body: body.clone(),
                };
                let net = self.transport.lock().unwrap().as_ref().map(|resolve| resolve(&account.email));
                let result = match net {
                    Some(net) => net.send(attempt).await.map_err(Error::from),
                    None => next.run(attempt).await,
                };
                let resp = match result {
                    Ok(r) => r,
                    Err(e) => {
                        reason = e.to_string();
                        last_err = Some(e);
                        continue;
                    }
                };
                if resp.status < 400 {
                    self.remember(&conversation, &account.email);
                    return if streaming { Ok(resp) } else { Self::joined(resp).await };
                }
                let status = resp.status;
                if !is_failover(status) {
                    return Ok(resp);
                }
                let delay = Self::retry_delay(&resp);
                let resp = match Self::words(resp).await {
                    Ok((resp, words)) => {
                        reason = words;
                        resp
                    }
                    Err(e) => {
                        reason = e.to_string();
                        last_err = Some(e);
                        continue;
                    }
                };
                let resp = if status == 403 { self.report(&account.email, resp).await? } else { resp };
                last = Some(resp);
                if matches!(status, 401 | 402 | 403 | 429) {
                    if status == 401 {
                        self.invalidate(&account.email);
                    }
                    self.cool_down(
                        &account.email,
                        if matches!(status, 401 | 402) {
                            ""
                        } else {
                            &model
                        },
                        delay,
                        &reason,
                    );
                    break;
                }
            }
            self.cool_down(&account.email, &model, Duration::from_secs(5), &reason);
        }
        match (last, last_err) {
            (Some(r), _) => Ok(r),
            (None, Some(e)) => Err(e),
            (None, None) => {
                let state = self.state.lock().unwrap();
                let soonest = state
                    .cooldowns
                    .iter()
                    .filter(|((_, m), _)| m.is_empty() || m == &model)
                    .map(|(_, cooldown)| cooldown)
                    .min_by_key(|cooldown| cooldown.until);
                let retry = soonest.map_or(1, |cooldown| {
                    cooldown.until.saturating_duration_since(Instant::now()).as_secs().saturating_add(1)
                });
                let message = match soonest.map(|cooldown| cooldown.reason.as_str()) {
                    None | Some("") => "All accounts are temporarily unavailable".to_owned(),
                    Some(reason) => format!("All accounts are temporarily unavailable. The last answer: {reason}"),
                };
                let body = Bytes::from(serde_json::json!({"error":{"code":429,"status":"RESOURCE_EXHAUSTED","message":message}}).to_string());
                Ok(HttpResponse {
                    status: 429,
                    headers: vec![
                        ("retry-after".into(), retry.to_string()),
                        ("content-type".into(), "application/json".into()),
                    ],
                    body: Box::pin(futures_util::stream::once(async move { Ok(body) })),
                })
            }
        }
    }
}

// Cloud Code wraps every payload as `{"response": {...}}`; this returns the inner span.
fn unwrap_response(b: &[u8]) -> Option<std::ops::Range<usize>> {
    let path = JsonPath::parse("/response").ok()?;
    let span = json::find(b, &path).ok()??;
    (b.get(span.start) == Some(&b'{')).then_some(span.start..span.end)
}

impl Hook for Antigravity {
    fn name(&self) -> &str {
        NAME
    }

    fn interests(&self) -> Interests {
        Interests {
            request: true,
            body: true,
            stream: true,
            ..Interests::NONE
        }
    }

    fn on_request<'a>(
        &'a self,
        _ctx: &'a RequestCtx,
        req: &'a mut HttpRequest,
    ) -> BoxFuture<'a, Result<(), String>> {
        boxed(async move {
            let (model, _) = request::parse_gemini_url(&req.url)
                .ok_or_else(|| format!("not a Gemini model URL: {}", req.url))?;
            let mut body: Value =
                serde_json::from_slice(&req.body).map_err(|e| format!("request body: {e}"))?;
            request::prepare(&mut body, &model, self.config.gemini_max_output_tokens);
            req.body = Bytes::from(body.to_string());
            Ok(())
        })
    }

    fn on_body(&self, _ctx: &RequestCtx, status: u16, body: &mut Bytes) -> Result<(), String> {
        if status < 400
            && let Some(r) = unwrap_response(body)
        {
            *body = body.slice(r);
        }
        Ok(())
    }

    fn on_stream_event(&self, _ctx: &RequestCtx, ev: &mut SseEvent) -> Result<EventAction, String> {
        if ev.has_data()
            && let Some(r) = unwrap_response(ev.data.as_bytes())
        {
            let inner = ev.data[r].to_owned();
            ev.set_data(&inner);
        }
        Ok(EventAction::Keep)
    }
}

impl Middleware for Antigravity {
    fn name(&self) -> &str {
        NAME
    }

    fn handle<'a>(
        &'a self,
        _ctx: &'a RequestCtx,
        req: HttpRequest,
        next: Next<'a>,
    ) -> BoxFuture<'a, Result<HttpResponse, Error>> {
        boxed(self.send(req, next))
    }
}

#[cfg(test)]
mod cooldown_tests {
    use super::*;

    fn plugin() -> Antigravity {
        Antigravity::new(vec![Account {
            email: "a".into(),
            refresh_token: "r".into(),
            project_id: None,
            enabled: true,
        }])
    }

    #[test]
    fn model_cooldowns_expire_and_do_not_block_other_models() {
        let plugin = plugin();
        plugin.cool_down("a", "opus", Duration::from_secs(30), "busy");
        assert_eq!(plugin.refusal("a", "opus").as_deref(), Some("busy"));
        assert_eq!(plugin.refusal("a", "flash"), None);
        assert!(plugin.ordered("opus", "").is_empty());
        assert_eq!(plugin.ordered("flash", "").len(), 1);
        plugin
            .state
            .lock()
            .unwrap()
            .cooldowns
            .insert(("a".into(), "opus".into()), Cooldown { until: Instant::now(), reason: String::new() });
        assert_eq!(plugin.ordered("opus", "").len(), 1);
        plugin.cool_down("a", "", Duration::from_secs(30), "");
        assert!(plugin.ordered("flash", "").is_empty());
    }

    #[test]
    fn conversation_keeps_its_account_while_it_is_available() {
        let account = |email: &str| Account {
            email: email.into(),
            refresh_token: "r".into(),
            project_id: None,
            enabled: true,
        };
        let plugin = Antigravity::new(vec![account("a"), account("b"), account("c")]);
        plugin.remember("chat", "b");
        for _ in 0..3 {
            assert_eq!(plugin.ordered("opus", "chat")[0].email, "b");
        }
        plugin.cool_down("b", "opus", Duration::from_secs(30), "");
        let ordered = plugin.ordered("opus", "chat");
        assert_eq!(ordered.len(), 2);
        assert!(ordered.iter().all(|a| a.email != "b"));
    }

    #[test]
    fn retry_after_is_bounded_and_nonfinite_values_are_ignored() {
        for (value, seconds) in [("2.5", 2.5), ("0", 1.0), ("999999", 300.0), ("NaN", 30.0)] {
            let response = HttpResponse {
                status: 429,
                headers: vec![("retry-after".into(), value.into())],
                body: Box::pin(futures_util::stream::empty()),
            };
            assert_eq!(
                Antigravity::retry_delay(&response),
                Duration::from_secs_f64(seconds)
            );
        }
    }
}
