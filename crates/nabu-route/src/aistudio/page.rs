//! The account's own Chrome (always through the proxy) holding an AI Studio page: botguard proofs,
//! cookies, sign-in and the verification QR.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use base64::Engine;
use ncore::rt::{BoxFuture, boxed};
use ncore_aistudio::{Browser, Session};
use serde_json::{Value, json};
use tokio::sync::{Mutex, mpsc};
use tokio::time::sleep;

use crate::cdp::Chrome;

const SITE: &str = "https://aistudio.google.com";
const LANGUAGE: &str = "en-US,en;q=0.9";

/// Finds the proof service by its method names and its argument key by probing; leaves them on `window`.
const FIND_SERVICE: &str = r#"(async () => {
  const found = window.__cands;
  for (let i = found.length - 1; i >= 0; i--) {
    const svc = found[i];
    let key = null;
    const probe = new Proxy({}, { get(t, k) { if (key === null) key = String(k); return undefined; } });
    try { await svc.snapshot(probe); } catch {}
    let proof;
    try { proof = await svc.snapshot({ [key]: { content: "0".repeat(64) } }); } catch {}
    if (typeof proof === "string" && proof.length > 100) { window.__svc = svc; window.__key = key; return true; }
  }
  return false;
})()"#;
const COLLECT_CANDIDATES: &str = r#"function () {
  window.__cands = this.filter(o => { try { return typeof o.snapshot === "function" && typeof o.pause === "function" && typeof o.resume === "function"; } catch { return false; } });
  return window.__cands.length;
}"#;
const VERIFY_BUTTON: &str = r#"(() => { const b = [...document.querySelectorAll("button")].find(b => /verify device/i.test(b.innerText)); const r = b?.getBoundingClientRect(); return r && { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()"#;
/// The required boxes of the terms page a Google account new to AI Studio lands on; the emails box is left alone.
const TICK_TERMS: &str = r#"(() => { const boxes = [...document.querySelectorAll("mat-checkbox.tos-option.ng-invalid input")]; boxes.forEach(b => b.click()); return boxes.length; })()"#;
/// The QR is the smallest square element wider than 120 px inside the reCAPTCHA frame.
const FIND_QR: &str = r#"(() => {
  const el = [...document.querySelectorAll("img, canvas, svg, div")].filter(e => { const r = e.getBoundingClientRect(); return r.width > 120 && Math.abs(r.width - r.height) < 4; })
    .sort((a, b) => a.getBoundingClientRect().width - b.getBoundingClientRect().width)[0];
  const r = el?.getBoundingClientRect();
  return r && { x: r.x, y: r.y, w: r.width };
})()"#;
const FRAME_OFFSET: &str = r#"(() => { const f = [...document.querySelectorAll("iframe")].find(f => f.src.includes("bframe")); const r = f?.getBoundingClientRect(); return r && { x: r.x, y: r.y }; })()"#;

/// Starts Chrome on `profile`; `visible` only for the user's own sign-in. The profile's cookies are
/// readable only by the browser that signed in, so it is always the user's own Chrome-based browser.
pub(super) async fn launch(profile: &Path, visible: bool, args: Vec<String>) -> Result<Arc<Chrome>, String> {
    let binary = prepare(profile)?;
    let (events, _) = mpsc::unbounded_channel();
    Chrome::start_with_args(&binary, profile, events, visible, args).await
}

/// A plain Chrome window at `url` without a debugging port, since Google refuses sign-in in a browser
/// driven over CDP; returns when the person closes it.
pub(super) async fn sign_in_window(profile: &Path, url: &str, limit: Duration, args: Vec<String>) -> Result<(), String> {
    let binary = prepare(profile)?;
    let mut window = tokio::process::Command::new(&binary)
        .args(args)
        .args(["--no-first-run", "--no-default-browser-check"])
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("starting {} failed: {e}", binary.display()))?;
    if tokio::time::timeout(limit, window.wait()).await.is_err() {
        let _ = window.kill().await;
        return Err("Sign-in took too long".into());
    }
    Ok(())
}

/// The system browser for the profile, with the profile folder made.
fn prepare(profile: &Path) -> Result<PathBuf, String> {
    let binary = crate::cdp::system().ok_or("AI Studio needs Chrome, Edge or Brave installed")?;
    std::fs::create_dir_all(profile).map_err(|e| format!("creating {} failed: {e}", profile.display()))?;
    Ok(binary)
}

pub(super) async fn shut(chrome: &Chrome) {
    let _ = chrome.call(None, "Browser.close", json!({})).await;
}

/// `.google.com` cookies of the whole browser.
pub(super) async fn cookies(chrome: &Chrome) -> Result<Vec<(String, String)>, String> {
    let all = chrome.call(None, "Storage.getCookies", json!({})).await?;
    Ok(all["cookies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["domain"] == ".google.com")
        .filter_map(|c| Some((c["name"].as_str()?.to_owned(), c["value"].as_str()?.to_owned())))
        .collect())
}

/// One attached page of the browser.
pub(super) struct Tab {
    pub chrome: Arc<Chrome>,
    session: String,
    lease: Option<Lease>,
}

impl Tab {
    /// The browser's first page, or a new one.
    pub async fn first(chrome: Arc<Chrome>) -> Result<Self, String> {
        let targets = chrome.call(None, "Target.getTargets", json!({})).await?;
        let page = targets["targetInfos"].as_array().into_iter().flatten().find(|t| t["type"] == "page").map(|t| t["targetId"].clone());
        let target = match page {
            Some(id) => id,
            None => chrome.call(None, "Target.createTarget", json!({ "url": "about:blank" })).await?["targetId"].clone(),
        };
        Self::attach(chrome, target).await
    }

    pub async fn new(chrome: Arc<Chrome>) -> Result<Self, String> {
        let target = chrome.call(None, "Target.createTarget", json!({ "url": "about:blank", "background": true })).await?["targetId"].clone();
        Self::attach(chrome, target).await
    }

    async fn attach(chrome: Arc<Chrome>, target: Value) -> Result<Self, String> {
        let attached = chrome.call(None, "Target.attachToTarget", json!({ "targetId": target, "flatten": true })).await?;
        let session = attached["sessionId"].as_str().ok_or("the browser gave no page session")?.to_owned();
        let tab = Self { chrome, session, lease: None };
        tab.call("Page.enable", json!({})).await?;
        // Headless Chrome names itself in the user agent; the site sees a plain Chrome.
        let version = tab.chrome.call(None, "Browser.getVersion", json!({})).await?;
        let agent = plain_agent(version["userAgent"].as_str().unwrap_or_default());
        tab.call("Network.setUserAgentOverride", json!({ "userAgent": agent, "acceptLanguage": LANGUAGE })).await?;
        tab.call("Emulation.setFocusEmulationEnabled", json!({ "enabled": true })).await?;
        Ok(tab)
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        self.chrome.call(Some(&self.session), method, params).await
    }

    pub async fn eval(&self, expression: &str) -> Result<Value, String> {
        let result = self.call("Runtime.evaluate", json!({ "expression": expression, "returnByValue": true, "awaitPromise": true })).await?;
        if let Some(error) = result.get("exceptionDetails") {
            return Err(error["exception"]["description"].as_str().unwrap_or("script error").to_owned());
        }
        Ok(result["result"]["value"].clone())
    }

    pub async fn go(&self, url: &str) -> Result<(), String> {
        self.call("Page.navigate", json!({ "url": url })).await.map(drop)
    }

    /// Waits until `expression` is true, checking every half second.
    pub async fn wait_for(&self, expression: &str, tries: u32) -> bool {
        for _ in 0..tries {
            if self.eval(expression).await.is_ok_and(|v| v == true) {
                return true;
            }
            sleep(Duration::from_millis(500)).await;
        }
        false
    }

    pub async fn close(&self) {
        let target = self.call("Target.getTargetInfo", json!({})).await.map(|t| t["targetInfo"]["targetId"].clone());
        if let Ok(target) = target {
            let _ = self.chrome.call(None, "Target.closeTarget", json!({ "targetId": target })).await;
        }
    }

    async fn user_agent(&self) -> Result<String, String> {
        self.eval("navigator.userAgent").await.map(|v| v.as_str().unwrap_or_default().to_owned())
    }

    /// Saves the page as `<base>.png` and `<base>.html` (its address on the first line) to see why it failed.
    async fn dump(&self, base: &Path) {
        let address = self.eval("location.href").await.unwrap_or_default();
        let html = self.eval("document.documentElement.outerHTML").await.unwrap_or_default();
        let text = format!("<!-- {} -->\n{}", address.as_str().unwrap_or_default(), html.as_str().unwrap_or_default());
        let _ = std::fs::write(base.with_extension("html"), text);
        if let Ok(png) = self.screenshot(json!({ "format": "png" })).await {
            let _ = std::fs::write(base.with_extension("png"), png);
        }
    }

    /// Opens a new chat and finds the page's proof service.
    async fn open_chat(&self) -> Result<(), String> {
        let chat = format!("{SITE}/prompts/new_chat?model=gemini-3.8-flash");
        self.go(&chat).await?;
        if self.on_terms().await? {
            self.accept_terms().await?;
            self.go(&chat).await?;
            if self.on_terms().await? {
                return Err("AI Studio showed its terms page again after Continue".into());
            }
        }
        if !self.wait_for("!!document.querySelector('textarea')", 60).await {
            let at = self.eval("location.href").await.unwrap_or_default();
            return Err(format!("AI Studio page did not open (at {at})"));
        }
        // The page loads botguard after it settles and after the first typing.
        sleep(Duration::from_secs(6)).await;
        self.eval("document.querySelector('textarea')?.focus()").await?;
        self.call("Input.insertText", json!({ "text": "warm up" })).await?;
        self.wait_for("performance.getEntriesByType('resource').some(e => e.name.includes('generate_204'))", 20).await;
        sleep(Duration::from_secs(3)).await;
        let prototype = self.call("Runtime.evaluate", json!({ "expression": "Object.prototype" })).await?;
        let objects = self.call("Runtime.queryObjects", json!({ "prototypeObjectId": prototype["result"]["objectId"] })).await?;
        let found = self
            .call("Runtime.callFunctionOn", json!({ "objectId": objects["objects"]["objectId"], "functionDeclaration": COLLECT_CANDIDATES, "returnByValue": true }))
            .await?;
        if found["result"]["value"].as_u64().unwrap_or(0) == 0 || self.eval(FIND_SERVICE).await? != true {
            return Err("AI Studio page has no proof service".into());
        }
        Ok(())
    }

    /// Whether the site opened its terms page in place of the chat.
    async fn on_terms(&self) -> Result<bool, String> {
        self.wait_for("!!document.querySelector('textarea') || !!document.querySelector('.continue-button') || !!document.querySelector('.get-started-button')", 60).await;
        Ok(self.eval("location.pathname").await? == "/onboarding")
    }

    /// Clicks the first element matching `selector`; whether there was one.
    async fn press(&self, selector: &str) -> Result<bool, String> {
        let script = format!("(() => {{ const el = document.querySelector('{selector}'); el?.click(); return !!el; }})()");
        Ok(self.eval(&script).await? == true)
    }

    /// Walks the onboarding to its terms page, ticks the required box and continues; the page may stay on its address after it.
    async fn accept_terms(&self) -> Result<(), String> {
        // A new account first meets a welcome screen and a question; Skip leads on to the terms.
        if self.press(".get-started-button").await? {
            self.wait_for("!!document.querySelector('.skip-button') || !!document.querySelector('mat-checkbox.tos-option')", 20).await;
        }
        if self.press(".skip-button").await? {
            self.wait_for("!!document.querySelector('mat-checkbox.tos-option.ng-invalid')", 20).await;
        }
        if self.eval(TICK_TERMS).await? == 0 {
            return Err("AI Studio shows its terms page without the required box".into());
        }
        sleep(Duration::from_secs(1)).await;
        self.press(".continue-button").await?;
        self.wait_for("!document.querySelector('mat-checkbox.tos-option')", 15).await;
        Ok(())
    }

    /// Opens the verification page and presses "Verify device" with a real click; a script click does nothing.
    pub async fn start_verification(&self) -> Result<(), String> {
        self.go(&format!("{SITE}/verify-account")).await?;
        let mut button = Value::Null;
        for _ in 0..40 {
            sleep(Duration::from_millis(500)).await;
            button = self.eval(VERIFY_BUTTON).await.unwrap_or_default();
            if button.is_object() {
                break;
            }
        }
        if !button.is_object() {
            return Err("the verification page has no Verify device button".into());
        }
        sleep(Duration::from_secs(2)).await;
        for kind in ["mousePressed", "mouseReleased"] {
            self.call("Input.dispatchMouseEvent", json!({ "type": kind, "x": button["x"], "y": button["y"], "button": "left", "clickCount": 1 }))
                .await?;
        }
        Ok(())
    }

    /// PNG of the QR alone, cut from the reCAPTCHA frame.
    pub async fn qr(&self) -> Result<Vec<u8>, String> {
        let qr = self.eval_in_recaptcha(FIND_QR).await?;
        let offset = self.eval(FRAME_OFFSET).await?;
        let (Some(x), Some(y), Some(width), Some(left), Some(top)) =
            (qr["x"].as_f64(), qr["y"].as_f64(), qr["w"].as_f64(), offset["x"].as_f64(), offset["y"].as_f64())
        else {
            return Err("the verification QR is not shown yet".into());
        };
        let pad = 12.0;
        let clip = json!({ "x": left + x - pad, "y": top + y - pad, "width": width + pad * 2.0, "height": width + pad * 2.0, "scale": 2 });
        self.screenshot(json!({ "format": "png", "clip": clip })).await
    }

    /// PNG of the page; `params` of Page.captureScreenshot.
    pub async fn screenshot(&self, params: Value) -> Result<Vec<u8>, String> {
        let shot = self.call("Page.captureScreenshot", params).await?;
        base64::engine::general_purpose::STANDARD.decode(shot["data"].as_str().unwrap_or_default()).map_err(|e| e.to_string())
    }

    /// The reCAPTCHA challenge frame runs in the page's process here; it is reached through an isolated world.
    async fn eval_in_recaptcha(&self, expression: &str) -> Result<Value, String> {
        let tree = self.call("Page.getFrameTree", json!({})).await?;
        let frame = find_frame(&tree["frameTree"]).ok_or("the verification window is not open")?;
        let world = self.call("Page.createIsolatedWorld", json!({ "frameId": frame })).await?;
        let result = self
            .call("Runtime.evaluate", json!({ "expression": expression, "contextId": world["executionContextId"], "returnByValue": true }))
            .await?;
        Ok(result["result"]["value"].clone())
    }
}

/// The user agent a desktop Chrome sends: no "Headless", and the version cut to its major number.
fn plain_agent(headless: &str) -> String {
    let agent = headless.replace("HeadlessChrome", "Chrome");
    let Some((head, rest)) = agent.split_once("Chrome/") else { return agent };
    let (version, tail) = rest.split_once(' ').unwrap_or((rest, ""));
    let major = version.split('.').next().unwrap_or(version);
    format!("{head}Chrome/{major}.0.0.0 {tail}").trim_end().to_owned()
}

fn find_frame(node: &Value) -> Option<Value> {
    let url = node["frame"]["url"].as_str().unwrap_or_default();
    if url.contains("/recaptcha/") && url.contains("bframe") {
        return Some(node["frame"]["id"].clone());
    }
    node["childFrames"].as_array().into_iter().flatten().find_map(find_frame)
}

/// Headless Chrome of one account; started on first use and reopened when it dies.
pub struct Page {
    pub(super) network: crate::network::Network,
    pub(super) key: String,
    profile: PathBuf,
    open: Mutex<Option<Arc<Opened>>>,
}

struct Opened {
    args: Vec<String>,
    tab: Tab,
    user_agent: String,
    timezone: String,
    users: AtomicUsize,
    last_use: std::sync::Mutex<Instant>,
}

impl Opened {
    fn new(tab: Tab, user_agent: String, timezone: String, args: Vec<String>) -> Self {
        Self { tab, user_agent, timezone, args, users: AtomicUsize::new(0), last_use: std::sync::Mutex::new(Instant::now()) }
    }
}

/// The browser stays open while a lease of it lives.
struct Lease(Arc<Opened>);

impl Lease {
    fn take(open: Arc<Opened>) -> Self {
        open.users.fetch_add(1, Ordering::SeqCst);
        Self(open)
    }
}

impl Deref for Lease {
    type Target = Opened;

    fn deref(&self) -> &Opened {
        &self.0
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        *self.0.last_use.lock().unwrap() = Instant::now();
        self.0.users.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(super) enum Usage {
    Closed,
    Busy,
    Idle(Duration),
}

impl Page {
    pub fn new(profile: PathBuf) -> Self {
        Self { profile, network: Default::default(), key: String::new(), open: Mutex::new(None) }
    }

    pub fn profile(&self) -> &Path {
        &self.profile
    }

    async fn opened(&self) -> Result<Lease, String> {
        let mut slot = self.open.lock().await;
        let args = self.network.chromium(&self.key);
        if let Some(open) = slot.as_ref().filter(|o| o.args == args && !o.tab.chrome.is_closed()) {
            return Ok(Lease::take(open.clone()));
        }
        if let Some(old) = slot.take() {
            shut(&old.tab.chrome).await;
        }
        let chrome = launch(&self.profile, false, args.clone()).await?;
        let started = async {
            let tab = Tab::first(chrome.clone()).await?;
            if let Err(error) = tab.open_chat().await {
                tab.dump(&self.profile.join("failed-page")).await;
                return Err(error);
            }
            let user_agent = tab.user_agent().await?;
            let timezone = tab.eval("Intl.DateTimeFormat().resolvedOptions().timeZone").await?.as_str().unwrap_or("UTC").to_owned();
            Ok::<_, String>(Opened::new(tab, user_agent, timezone, args))
        }
        .await;
        match started {
            Ok(open) => Ok(Lease::take(slot.insert(Arc::new(open)).clone())),
            Err(error) => {
                shut(&chrome).await;
                Err(error)
            }
        }
    }

    /// Closes the browser, e.g. before the profile is used elsewhere or removed.
    pub async fn close(&self) {
        if let Some(open) = self.open.lock().await.take() {
            shut(&open.tab.chrome).await;
        }
    }

    /// Whether the browser is open and whether anyone uses it; one that is just being opened counts as busy.
    pub(super) fn usage(&self) -> Usage {
        let Ok(slot) = self.open.try_lock() else { return Usage::Busy };
        match slot.as_ref().filter(|o| !o.tab.chrome.is_closed()) {
            None => Usage::Closed,
            Some(open) if open.users.load(Ordering::SeqCst) > 0 => Usage::Busy,
            Some(open) => Usage::Idle(open.last_use.lock().unwrap().elapsed()),
        }
    }

    /// Closes the browser unless it is in use or was used within `quiet`.
    pub(super) async fn close_idle(&self, quiet: Duration) {
        let Ok(mut slot) = self.open.try_lock() else { return };
        let unused = slot.as_ref().is_some_and(|o| o.users.load(Ordering::SeqCst) == 0 && o.last_use.lock().unwrap().elapsed() >= quiet);
        if !unused {
            return;
        }
        if let Some(open) = slot.take() {
            shut(&open.tab.chrome).await;
        }
    }

    /// Drops the page when it failed, so the next call opens a fresh one.
    async fn forget(&self, failed: &Arc<Opened>) {
        let mut slot = self.open.lock().await;
        if slot.as_ref().is_some_and(|o| Arc::ptr_eq(o, failed)) {
            slot.take();
            shut(&failed.tab.chrome).await;
        }
    }

    /// A second tab of the same browser for the verification page.
    pub async fn new_tab(&self) -> Result<Tab, String> {
        let lease = self.opened().await?;
        let mut tab = Tab::new(lease.tab.chrome.clone()).await?;
        tab.lease = Some(lease);
        Ok(tab)
    }

    async fn proof_once(&self, open: &Opened, hash: &str) -> Result<String, String> {
        let expression = format!("window.__svc.snapshot({{ [window.__key]: {{ content: {} }} }})", json!(hash));
        match open.tab.eval(&expression).await? {
            Value::String(proof) if proof.len() > 100 => Ok(proof),
            other => Err(format!("AI Studio page gave no proof: {}", other.to_string().chars().take(200).collect::<String>())),
        }
    }
}

impl Browser for Page {
    fn proof<'a>(&'a self, hash: &'a str) -> BoxFuture<'a, Result<String, String>> {
        boxed(async move {
            let open = self.opened().await?;
            match self.proof_once(&open, hash).await {
                Ok(proof) => Ok(proof),
                Err(_) => {
                    self.forget(&open.0).await;
                    let open = self.opened().await?;
                    self.proof_once(&open, hash).await
                }
            }
        })
    }

    fn session(&self) -> BoxFuture<'_, Result<Session, String>> {
        boxed(async move {
            let open = self.opened().await?;
            Ok(Session { cookies: cookies(&open.tab.chrome).await?, user_agent: open.user_agent.clone(), timezone: open.timezone.clone() })
        })
    }

    fn reload(&self) -> BoxFuture<'_, Result<(), String>> {
        boxed(async move {
            self.close().await;
            self.opened().await.map(drop)
        })
    }
}
