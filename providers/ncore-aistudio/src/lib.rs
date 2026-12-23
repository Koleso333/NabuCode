//! Google AI Studio through a signed-in Google session. Requests are Gemini API JSON from NabuCore;
//! the middleware turns them into the site's GenerateContent call. The botguard proof and the cookies
//! come from the host's browser, which keeps an AI Studio page open for the account.

mod auth;
mod models;
mod request;
mod response;
mod values;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use bytes::{Bytes, BytesMut};
use futures_util::{StreamExt, stream};
use ncore::rt::{BoxFuture, BoxStream, boxed};
use ncore::{Endpoint, Error, Format, Hook, HttpRequest, Interests, HttpResponse, Middleware, Next, RequestCtx, Transport, TransportError};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub use models::Model;
use response::{Chunker, Outcome};

const NAME: &str = "aistudio";
const SERVICE: &str = "https://alkalimakersuite-pa.clients6.google.com/$rpc/google.internal.alkali.applications.makersuite.v1.MakerSuiteService";
/// Output room when neither the request nor the model list names one.
const DEFAULT_OUTPUT: u64 = 65_536;
const BODY_LIMIT: usize = 16 * 1024 * 1024;

/// Cookies, user agent and time zone of the account's browser.
#[derive(Debug, Clone, Default)]
pub struct Session {
    pub cookies: Vec<(String, String)>,
    pub user_agent: String,
    /// IANA name the page would send, e.g. `Europe/Moscow`.
    pub timezone: String,
}

impl Session {
    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.cookies.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

/// The host's browser holding an AI Studio page for one account.
pub trait Browser: Send + Sync {
    /// Proof the page makes for the sha256 hex of a request's text.
    fn proof<'a>(&'a self, hash: &'a str) -> BoxFuture<'a, Result<String, String>>;
    /// Current `.google.com` cookies, the browser's user agent and time zone.
    fn session(&self) -> BoxFuture<'_, Result<Session, String>>;
    /// Opens the site page anew: one that sat idle for hours may make proofs the site no longer takes.
    fn reload(&self) -> BoxFuture<'_, Result<(), String>>;
}

/// What an account check found.
#[derive(Debug, Clone)]
pub struct Check {
    pub pro: bool,
    pub verified: bool,
    pub models: Vec<Model>,
}

#[derive(Default)]
struct State {
    pro: bool,
    needs_verification: bool,
    output: HashMap<String, u64>,
    /// Model → unix ms its limit ends; the empty model is the per-minute limit shared by all.
    limits: HashMap<String, u64>,
    /// Model → refusals in a row since its last answer; a 403 now and then passes on the next try.
    refusals: HashMap<String, usize>,
    /// Model → unix ms until which it is off after repeated refusals.
    denied: HashMap<String, u64>,
    /// Model → limits in a row that named no time; each waits longer.
    untimed: HashMap<String, usize>,
}

pub struct AiStudio {
    browser: Arc<dyn Browser>,
    visit_id: String,
    state: Mutex<State>,
}

pub(crate) fn fail(message: impl Into<String>) -> Error {
    Error::Plugin { name: NAME.into(), message: message.into() }
}

fn unix_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// `v1_` + base64 of a random UUID, like the page's visit id.
fn visit_id() -> String {
    let mut b = [0u8; 16];
    let _ = getrandom::fill(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let uuid = format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]);
    format!("v1_{}", base64::engine::general_purpose::STANDARD.encode(uuid))
}

async fn read(mut response: HttpResponse) -> Result<Bytes, Error> {
    let mut body = BytesMut::new();
    while let Some(chunk) = response.body.next().await {
        let chunk = chunk?;
        if body.len() + chunk.len() > BODY_LIMIT {
            return Err(fail("AI Studio answer exceeds size limit"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body.freeze())
}

fn json_response(status: u16, body: Value, extra: Vec<(String, String)>) -> HttpResponse {
    let bytes = Bytes::from(body.to_string());
    let mut headers = vec![("content-type".to_owned(), "application/json".to_owned())];
    headers.extend(extra);
    HttpResponse { status, headers, body: Box::pin(stream::once(async move { Ok(bytes) })) }
}

impl AiStudio {
    pub fn new(browser: Arc<dyn Browser>) -> Self {
        Self { browser, visit_id: visit_id(), state: Mutex::default() }
    }

    /// Gemini endpoint; the host is a placeholder, the middleware sends to the site.
    pub fn endpoint() -> Endpoint {
        Endpoint::new(Format::Gemini, "https://generativelanguage.googleapis.com").with_signature_namespace(NAME)
    }

    /// Tier, verification and models in one go; remembers them for requests.
    pub async fn check(&self, net: &dyn Transport) -> Result<Check, Error> {
        let tier = self.rpc(net, "GetAiStudioBenefitTier", json!([])).await?;
        let verified = verification_done(&self.rpc(net, "GetUserVerificationStatus", json!([])).await?);
        let list = self.rpc(net, "ListModels", json!([])).await?;
        let models = models::parse(&list);
        let pro = tier == json!([1]);
        let mut state = self.state.lock().unwrap();
        state.pro = pro;
        state.needs_verification = !verified;
        state.output = models.iter().map(|m| (m.id.clone(), m.output)).collect();
        state.denied.clear();
        state.refusals.clear();
        Ok(Check { pro, verified, models })
    }

    /// Asks only the verification status; used while the user scans the QR.
    pub async fn verified(&self, net: &dyn Transport) -> Result<bool, Error> {
        let verified = verification_done(&self.rpc(net, "GetUserVerificationStatus", json!([])).await?);
        self.state.lock().unwrap().needs_verification = !verified;
        Ok(verified)
    }

    pub fn needs_verification(&self) -> bool {
        self.state.lock().unwrap().needs_verification
    }

    /// Unix ms until which `model` is limited on this account, if it is.
    pub fn limited_until(&self, model: &str) -> Option<u64> {
        let now = unix_ms();
        let mut state = self.state.lock().unwrap();
        state.limits.retain(|_, until| *until > now);
        [model, ""].iter().filter_map(|m| state.limits.get(*m).copied()).max()
    }

    /// Unix ms until which `model` is off on this account after the site refused it twice in a row.
    pub fn denied_until(&self, model: &str) -> Option<u64> {
        let now = unix_ms();
        let mut state = self.state.lock().unwrap();
        state.denied.retain(|_, until| *until > now);
        state.denied.get(model).copied()
    }

    async fn rpc(&self, net: &dyn Transport, method: &str, body: Value) -> Result<Value, Error> {
        let session = self.browser.session().await.map_err(fail)?;
        let request = self.site_request(&session, method, body.to_string())?;
        let response = net.send(request).await?;
        let status = response.status;
        let bytes = read(response).await?;
        if status != 200 {
            let message = response::site_error(&bytes).map_or_else(|| format!("HTTP {status}"), |e| e.message);
            return Err(fail(format!("AI Studio {method}: {message}")));
        }
        serde_json::from_slice(&bytes).map_err(|_| fail(format!("AI Studio {method}: invalid answer")))
    }

    fn site_request(&self, session: &Session, method: &str, body: String) -> Result<HttpRequest, Error> {
        let pro = self.state.lock().unwrap().pro;
        let headers = auth::headers(session, &self.visit_id, pro, unix_ms() / 1000).map_err(fail)?;
        Ok(HttpRequest { method: "POST".into(), url: format!("{SERVICE}/{method}"), headers, body: Bytes::from(body) })
    }

    async fn generate(&self, ctx: &RequestCtx, request: HttpRequest, next: Next<'_>) -> Result<HttpResponse, Error> {
        let (model, streaming) = gemini_route(&request.url).ok_or_else(|| fail(format!("not a Gemini model URL: {}", request.url)))?;
        let gemini: Value = serde_json::from_slice(&request.body).map_err(|e| fail(format!("request body: {e}")))?;
        let mut reloaded = false;
        let response = loop {
            let response = self.send(&model, &gemini, next).await?;
            if response.status == 200 {
                break response;
            }
            let (reply, permission) = self.refused(&model, response).await?;
            if reloaded || !permission || self.browser.reload().await.is_err() {
                return Ok(reply);
            }
            reloaded = true;
        };
        {
            let mut state = self.state.lock().unwrap();
            state.refusals.remove(&model);
            state.untimed.remove(&model);
        }
        let streaming = streaming && ctx.streaming;
        if streaming {
            return Ok(sse(response, model));
        }
        let body = read(response).await?;
        let mut chunker = Chunker::default();
        let chunks: Vec<Value> = chunker.feed(&body).map_err(fail)?.iter().filter_map(|c| response::chunk(c, &model)).collect();
        if chunks.is_empty() {
            return Err(fail("AI Studio answered without a reply"));
        }
        let mut outcome = Outcome::default();
        chunks.iter().for_each(|c| outcome.see(c));
        if outcome.cut_off() {
            return Err(fail(response::CUT_OFF));
        }
        Ok(json_response(200, response::joined(&chunks), Vec::new()))
    }

    /// Signs `gemini` as a site request with a fresh proof and sends it.
    async fn send(&self, model: &str, gemini: &Value, next: Next<'_>) -> Result<HttpResponse, Error> {
        let output = self.state.lock().unwrap().output.get(model).copied().filter(|o| *o > 0).unwrap_or(DEFAULT_OUTPUT);
        let session = self.browser.session().await.map_err(fail)?;
        let prepared = request::translate(model, gemini, output, &session.timezone).map_err(fail)?;
        let hash: String = Sha256::digest(prepared.hash_text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        let proof = self.browser.proof(&hash).await.map_err(fail)?;
        let site = self.site_request(&session, "GenerateContent", prepared.with_proof(proof).to_string())?;
        next.run(site).await
    }

    /// When a model's own limit ends: the time the site names, the next quota day, or a growing wait.
    fn limit_end(&self, state: &mut State, model: &str, error: &response::SiteError, now: u64) -> u64 {
        if let Some(wait) = error.retry_after_ms() {
            return now + wait;
        }
        if error.daily() || error.no_quota() {
            return response::next_quota_day(now);
        }
        let untimed = state.untimed.entry(model.to_owned()).or_default();
        *untimed += 1;
        now + backoff(*untimed - 1)
    }

    /// Turns the site's error into a Gemini one and remembers limits and verification for routing;
    /// true when the site said "no permission", which a bad proof also gets.
    async fn refused(&self, model: &str, response: HttpResponse) -> Result<(HttpResponse, bool), Error> {
        let status = response.status;
        let body = read(response).await?;
        let Some(error) = response::site_error(&body) else {
            let text = String::from_utf8_lossy(&body[..body.len().min(500)]).into_owned();
            return Ok((json_response(status, json!({"error": {"code": status, "message": text, "status": "UNKNOWN"}}), Vec::new()), false));
        };
        let mut permission = false;
        let mut extra = Vec::new();
        let mut state = self.state.lock().unwrap();
        let now = unix_ms();
        if error.needs_verification() {
            state.needs_verification = true;
        } else if error.code == 7 {
            permission = true;
            let refusals = state.refusals.entry(model.to_owned()).or_default();
            *refusals += 1;
            if let Some(wait) = refusals.checked_sub(2).map(backoff) {
                state.denied.insert(model.to_owned(), now + wait);
            }
        }
        if status == 429 {
            let (scope, until) = match error.minute_window_end() {
                Some(end) => ("", end.max(now + 1000)),
                None => (model, self.limit_end(&mut state, model, &error, now)),
            };
            state.limits.insert(scope.to_owned(), until);
            extra.push(("retry-after".to_owned(), until.saturating_sub(now).div_ceil(1000).to_string()));
        }
        Ok((json_response(status, error.gemini_body(status), extra), permission))
    }
}

/// `GetUserVerificationStatus`: [1] asks for the QR scan, [2] is verified, [3] needs no verification.
fn verification_done(status: &Value) -> bool {
    status != &json!([1])
}

/// Wait after the `n`-th repeated refusal or untimed limit, counting from 0.
fn backoff(n: usize) -> u64 {
    const MINUTES: [u64; 5] = [1, 5, 15, 30, 60];
    MINUTES[n.min(MINUTES.len() - 1)] * 60_000
}

/// Model and whether the call streams, from `.../models/{model}:{method}`.
fn gemini_route(url: &str) -> Option<(String, bool)> {
    let path = url.split('?').next()?;
    let (model, method) = path.rsplit_once("/models/")?.1.split_once(':')?;
    let streaming = match method {
        "streamGenerateContent" => true,
        "generateContent" => false,
        _ => return None,
    };
    Some((model.to_owned(), streaming))
}

struct SseState {
    body: BoxStream<'static, Result<Bytes, TransportError>>,
    chunker: Chunker,
    model: String,
    ready: VecDeque<Result<Bytes, TransportError>>,
    sent: usize,
    outcome: Outcome,
    done: bool,
}

/// The site closed the stream early; keeps what it sent last.
fn ended(message: &str, chunker: &Chunker) -> TransportError {
    let mut error = TransportError::cut(message);
    error.last = Some(chunker.last().into()).filter(|last: &Bytes| !last.is_empty());
    error
}

/// Site stream → Gemini SSE events, one per chunk as soon as it closes.
fn sse(response: HttpResponse, model: String) -> HttpResponse {
    let state = SseState {
        body: response.body,
        chunker: Chunker::default(),
        model,
        ready: VecDeque::new(),
        sent: 0,
        outcome: Outcome::default(),
        done: false,
    };
    let body = stream::unfold(state, |mut s| async move {
        while s.ready.is_empty() && !s.done {
            match s.body.next().await {
                Some(Ok(bytes)) => match s.chunker.feed(&bytes) {
                    Ok(chunks) => {
                        for chunk in chunks.iter().filter_map(|c| response::chunk(c, &s.model)) {
                            s.sent += 1;
                            s.outcome.see(&chunk);
                            s.ready.push_back(Ok(Bytes::from(format!("data: {chunk}\r\n\r\n"))));
                        }
                    }
                    Err(error) => {
                        s.ready.push_back(Err(TransportError::new(error)));
                        s.done = true;
                    }
                },
                Some(Err(error)) => {
                    s.ready.push_back(Err(error));
                    s.done = true;
                }
                None => {
                    if s.sent == 0 {
                        s.ready.push_back(Err(ended("AI Studio stream ended without a reply", &s.chunker)));
                    } else if !s.outcome.finished() {
                        s.ready.push_back(Err(ended("stream ended before the response was complete", &s.chunker)));
                    } else if s.outcome.cut_off() {
                        s.ready.push_back(Err(TransportError::new(response::CUT_OFF)));
                    }
                    s.done = true;
                }
            }
        }
        s.ready.pop_front().map(|item| (item, s))
    });
    HttpResponse {
        status: 200,
        headers: vec![("content-type".into(), "text/event-stream".into())],
        body: Box::pin(body),
    }
}

impl Hook for AiStudio {
    fn name(&self) -> &str {
        NAME
    }

    fn interests(&self) -> Interests {
        Interests::NONE
    }
}

impl Middleware for AiStudio {
    fn name(&self) -> &str {
        NAME
    }

    fn handle<'a>(&'a self, ctx: &'a RequestCtx, request: HttpRequest, next: Next<'a>) -> BoxFuture<'a, Result<HttpResponse, Error>> {
        boxed(self.generate(ctx, request, next))
    }
}
