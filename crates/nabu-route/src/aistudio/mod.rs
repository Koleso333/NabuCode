//! Google AI Studio accounts: each one is its own Chrome profile; the browser keeps an AI Studio page
//! for proofs and cookies, the site's RPC goes through the server's transport. Both use the proxy.

mod page;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use futures_util::future::join_all;
use crate::types::{Account, AccountStatus, Event, Model, ModelRef, Provider, Refusal};
use ncore::core::ProviderError;
use ncore::{GenerateOptions, Transport};
use ncore_aistudio::AiStudio;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[cfg(test)]
use tokio::sync::broadcast;
use tokio::time::sleep;

use crate::accounts_file::AccountsFile;
use crate::api_keys::{read_switch, write_switch};
use crate::models::Route;
use page::{Page, Tab, Usage};

pub(crate) const ID: &str = "aistudio";
const NAME: &str = "AI Studio";
const SIGN_IN: &str = "https://accounts.google.com/ServiceLogin?continue=https%3A%2F%2Faistudio.google.com%2F";
// Any page of accounts.google.com: the account list answers only POST from that origin.
const ACCOUNTS_PAGE: &str = "https://accounts.google.com/robots.txt";
const LIST_ACCOUNTS: &str = "fetch('/ListAccounts?json=standard&source=ogb', { method: 'POST', credentials: 'include',     headers: { 'content-type': 'application/x-www-form-urlencoded' }, body: '' }).then(r => r.text())";
const SIGN_IN_TIME: Duration = Duration::from_secs(15 * 60);
const VERIFY_TIME: Duration = Duration::from_secs(15 * 60);
/// The page renews its QR; it is taken again this often.
const QR_EVERY: Duration = Duration::from_secs(30);
/// The QR shows within seconds of the click; past this the page shows something else.
const QR_WAIT: Duration = Duration::from_secs(60);
/// A browser nobody used for this long is closed; the next request opens it again.
const IDLE_CLOSE: Duration = Duration::from_secs(5 * 60);
/// More open browsers than this lose the longest idle ones.
const MAX_OPEN: usize = 3;
const UNLOAD_EVERY: Duration = Duration::from_secs(15);

#[derive(Clone, Serialize, Deserialize)]
struct SavedAccount {
    /// Folder of the account's Chrome profile under `aistudio/`.
    profile: String,
}

struct Entry {
    key: String,
    label: String,
    page: Arc<Page>,
    plugin: Arc<AiStudio>,
    pro: Option<bool>,
    models: Vec<Model>,
    status: AccountStatus,
    /// The site's last refusal of each model, in its words.
    refused: HashMap<String, String>,
    checking: bool,
}

impl Entry {
    fn status(&self) -> AccountStatus {
        if self.checking {
            return AccountStatus::Checking;
        }
        if self.status == AccountStatus::Work {
            if self.plugin.needs_verification() {
                return AccountStatus::Verification;
            }
            if self.plugin.limited_until("").is_some() {
                return AccountStatus::Limit { message: "Per-minute request limit".into() };
            }
        }
        self.status.clone()
    }

    /// Whether the account offers `model`; it may still wait out a request limit.
    fn serves(&self, model: &ModelRef) -> bool {
        self.status() == AccountStatus::Work && self.denied(model).is_none() && Refusal::of_effort(&self.models, model).is_none()
    }

    fn waiting(&self, model: &ModelRef, why: &str, until: u64) -> Refusal {
        let words = self.refused.get(&model.model_id).map_or(why, String::as_str);
        Refusal::Limit { message: format!("{words} (next try after {})", time_of(until)) }
    }

    fn denied(&self, model: &ModelRef) -> Option<Refusal> {
        let until = self.plugin.denied_until(&model.model_id)?;
        Some(self.waiting(model, "The site refused this model twice in a row", until))
    }

    /// Why a working account cannot take `model`, if it can't.
    fn refusal(&self, model: &ModelRef) -> Option<Refusal> {
        let limited = || {
            let until = self.plugin.limited_until(&model.model_id)?;
            Some(self.waiting(model, "The request limit is reached", until))
        };
        self.denied(model).or_else(|| Refusal::of_effort(&self.models, model)).or_else(limited)
    }
}

struct Verifying {
    task: tokio::task::JoinHandle<()>,
    qr: String,
}

#[derive(Default)]
struct State {
    entries: Vec<Entry>,
    login: Option<tokio::task::JoinHandle<()>>,
    verifying: HashMap<String, Verifying>,
    prefer_free: bool,
}

pub struct Accounts {
    dir: PathBuf,
    file: Arc<AccountsFile<SavedAccount>>,
    net: Arc<dyn Transport>,
    events: crate::events::Events,
    state: Mutex<State>,
    checking: tokio::sync::Mutex<()>,
    prefer_free_path: PathBuf,
}

impl Accounts {
    pub fn load(data_dir: &Path, net: Arc<dyn Transport>, events: impl Into<crate::events::Events>) -> Arc<Self> {
        let events = events.into();
        let dir = data_dir.join("aistudio");
        let file = AccountsFile::load(data_dir.join("aistudio-accounts.json"), None);
        let entries = file.list().into_iter().map(|saved| entry(&events.network, &dir, saved.key, saved.email, &saved.credentials)).collect();
        let prefer_free_path = data_dir.join("aistudio-prefer-free.json");
        let state = State { entries, prefer_free: read_switch(&prefer_free_path), ..Default::default() };
        Arc::new(Self { dir, file, net, events, state: Mutex::new(state), checking: Default::default(), prefer_free_path })
    }

    pub fn prefer_free(&self) -> bool {
        self.state.lock().unwrap().prefer_free
    }

    pub fn set_prefer_free(&self, enabled: bool) -> std::io::Result<()> {
        let mut state = self.state.lock().unwrap();
        if state.prefer_free != enabled {
            write_switch(&self.prefer_free_path, enabled)?;
            state.prefer_free = enabled;
        }
        Ok(())
    }

    fn row(&self, entry: &Entry) -> Account {
        Account {
            id: None,
            max_credits: None,
            email: entry.label.clone(),
            tier: entry.pro.map(|pro| if pro { "pro" } else { "free" }.into()),
            status: entry.status(),
            enabled: self.file.enabled(&entry.key),
        }
    }

    pub fn list(&self) -> Vec<Account> {
        self.state
            .lock()
            .unwrap()
            .entries
            .iter()
            .map(|entry| self.row(entry))
            .collect()
    }

    /// Why the account behind `key` cannot take `model` though it works.
    pub(crate) fn refusal(&self, key: &str, model: &crate::types::ModelRef) -> Option<crate::types::Refusal> {
        self.state.lock().unwrap().entries.iter().find(|entry| entry.key == key).and_then(|entry| entry.refusal(model))
    }

    pub(crate) fn details(&self) -> Vec<crate::types::AccountDetails> {
        self.state
            .lock()
            .unwrap()
            .entries
            .iter()
            .map(|entry| crate::types::AccountDetails {
                key: entry.key.clone(),
                account: self.row(entry),
                usage: Vec::new(),
            })
            .collect()
    }

    /// Every model any working account offers, with the efforts of all of them.
    pub fn provider(&self) -> Option<Provider> {
        let state = self.state.lock().unwrap();
        let mut models: Vec<Model> = Vec::new();
        let working = state.entries.iter().filter(|e| !matches!(e.status, AccountStatus::Error { .. }) && self.file.enabled(&e.key));
        for model in working.flat_map(|e| &e.models) {
            match models.iter_mut().find(|known| known.id == model.id) {
                Some(known) => {
                    for effort in model.efforts.iter().filter(|e| !known.efforts.contains(e)).collect::<Vec<_>>() {
                        known.efforts.push(effort.clone());
                    }
                }
                None => models.push(model.clone()),
            }
        }
        (!models.is_empty()).then(|| Provider { id: ID.into(), name: NAME.into(), models, custom: false })
    }

    /// Opens a Chrome window with a fresh profile for the person to sign in to Google.
    pub async fn login(self: &Arc<Self>) -> Result<String, String> {
        let this = self.clone();
        let mut state = self.state.lock().unwrap();
        if let Some(previous) = state.login.take() {
            previous.abort();
        }
        state.login = Some(tokio::spawn(async move {
            let folder = random_folder();
            match this.sign_in(&folder).await {
                Ok(email) => {
                    let key = this.add(folder, email);
                    this.check(Some(&[key])).await;
                }
                Err(message) => {
                    let _ = std::fs::remove_dir_all(this.dir.join(&folder));
                    let _ = this.events.send(Event::ProviderLoginFailed { provider: ID.into(), message });
                }
            }
        }));
        // The window opens by itself; there is no link for the GUI to open.
        Ok(String::new())
    }

    /// Opens a plain window for the person to sign in and close, then reads the account's email in the background.
    async fn sign_in(&self, folder: &str) -> Result<String, String> {
        let profile = self.dir.join(folder);
        page::sign_in_window(&profile, SIGN_IN, SIGN_IN_TIME, self.events.network.chromium("")).await?;
        let chrome = page::launch(&profile, false, self.events.network.chromium("")).await?;
        let result = async {
            let cookies = page::cookies(&chrome).await?;
            let signed_in = ["SAPISID", "__Secure-1PAPISID", "__Secure-3PAPISID"].iter().all(|name| cookies.iter().any(|(n, _)| n == name));
            if !signed_in {
                return Err("The window was closed before the Google sign-in finished".to_owned());
            }
            let tab = Tab::new(chrome.clone()).await?;
            tab.go(ACCOUNTS_PAGE).await?;
            tab.wait_for("location.host === 'accounts.google.com' && document.readyState === 'complete'", 40).await;
            let text = tab.eval(LIST_ACCOUNTS).await?;
            email_of(text.as_str().unwrap_or_default()).ok_or_else(|| "Google did not name the signed-in account".to_owned())
        }
        .await;
        page::shut(&chrome).await;
        result
    }

    fn add(&self, folder: String, email: String) -> String {
        let mut state = self.state.lock().unwrap();
        if let Some(index) = state.entries.iter().position(|e| e.label == email) {
            let old = state.entries.remove(index);
            self.file.remove(&old.key);
            self.forget_profile(old.page);
        }
        let saved = SavedAccount { profile: folder };
        let key = self.file.add(saved.clone());
        self.file.set_email(&key, &email);
        state.entries.push(entry(&self.events.network, &self.dir, key.clone(), Some(email), &saved));
        key
    }

    /// Closes the account's browser and deletes its profile.
    fn forget_profile(&self, page: Arc<Page>) {
        tokio::spawn(async move {
            page.close().await;
            let _ = tokio::fs::remove_dir_all(page.profile()).await;
        });
    }

    pub fn remove(&self, email: Option<&str>) {
        let mut state = self.state.lock().unwrap();
        if let Some(login) = state.login.take() {
            login.abort();
        }
        let (gone, kept) = std::mem::take(&mut state.entries).into_iter().partition::<Vec<_>, _>(|e| email.is_none_or(|email| email == e.label));
        state.entries = kept;
        for entry in gone {
            if let Some(verifying) = state.verifying.remove(&entry.key) {
                verifying.task.abort();
            }
            self.file.remove(&entry.key);
            self.forget_profile(entry.page);
        }
        drop(state);
        self.changed(true);
    }

    pub fn set_enabled(self: &Arc<Self>, email: &str, enabled: bool) {
        let keys: Vec<String> = self.state.lock().unwrap().entries.iter().filter(|e| e.label == email).map(|e| e.key.clone()).collect();
        let due: Vec<String> = keys.into_iter().filter(|key| self.file.set_enabled(key, enabled)).collect();
        if !enabled {
            let state = self.state.lock().unwrap();
            for entry in state.entries.iter().filter(|e| e.label == email) {
                let page = entry.page.clone();
                tokio::spawn(async move { page.close().await });
            }
        }
        self.changed(true);
        if !due.is_empty() {
            let this = self.clone();
            tokio::spawn(async move { this.check(Some(&due)).await });
        }
    }

    pub async fn check_account(self: &Arc<Self>, label: &str) {
        let keys: Vec<String> = self.state.lock().unwrap().entries.iter().filter(|e| e.label == label).map(|e| e.key.clone()).collect();
        self.check(Some(&keys)).await;
    }

    pub async fn check_all(self: &Arc<Self>) {
        self.check(None).await;
    }

    /// Runs for the server's whole life.
    pub async fn unload_idle(self: Arc<Self>) {
        loop {
            sleep(UNLOAD_EVERY).await;
            self.unload().await;
        }
    }

    async fn unload(&self) {
        let pages: Vec<Arc<Page>> = self.state.lock().unwrap().entries.iter().map(|e| e.page.clone()).collect();
        let mut open: usize = 0;
        let mut idle = Vec::new();
        for page in pages {
            match page.usage() {
                Usage::Closed => {}
                Usage::Busy => open += 1,
                Usage::Idle(time) => {
                    open += 1;
                    idle.push((time, page));
                }
            }
        }
        idle.sort_by(|a, b| b.0.cmp(&a.0));
        let excess = open.saturating_sub(MAX_OPEN);
        for (rank, (_, page)) in idle.into_iter().enumerate() {
            page.close_idle(if rank < excess { Duration::ZERO } else { IDLE_CLOSE }).await;
        }
    }

    /// Accounts that wait for a scan or hit the minute limit are asked again.
    pub async fn check_periodic(self: &Arc<Self>) {
        let due: Vec<String> = self
            .state
            .lock()
            .unwrap()
            .entries
            .iter()
            .filter(|e| matches!(e.status(), AccountStatus::Verification | AccountStatus::Error { .. }))
            .map(|e| e.key.clone())
            .collect();
        if !due.is_empty() {
            self.check(Some(&due)).await;
        }
    }

    async fn check(self: &Arc<Self>, only: Option<&[String]>) {
        let _checking = self.checking.lock().await;
        let plugins: Vec<(String, Arc<AiStudio>)> = self
            .state
            .lock()
            .unwrap()
            .entries
            .iter_mut()
            .filter(|e| self.file.enabled(&e.key) && only.is_none_or(|keys| keys.contains(&e.key)))
            .map(|e| {
                e.checking = true;
                (e.key.clone(), e.plugin.clone())
            })
            .collect();
        if plugins.is_empty() {
            return;
        }
        self.changed(false);
        let unverified = join_all(plugins.into_iter().map(|(key, plugin)| async move {
            let check = plugin.check(&*self.events.network.transport(ID, &key, &self.net)).await;
            let mut state = self.state.lock().unwrap();
            let entry = state.entries.iter_mut().find(|e| e.key == key && Arc::ptr_eq(&e.plugin, &plugin))?;
            entry.checking = false;
            match check {
                Ok(check) => {
                    entry.pro = Some(check.pro);
                    entry.models = check.models.into_iter().map(model_row).collect();
                    entry.status = if entry.models.is_empty() {
                        AccountStatus::Error { message: "AI Studio did not list any models".into() }
                    } else {
                        AccountStatus::Work
                    };
                    (!check.verified).then_some(key)
                }
                Err(error) => {
                    entry.status = AccountStatus::Error { message: error.to_string() };
                    None
                }
            }
        }))
        .await;
        self.changed(true);
        for key in unverified.into_iter().flatten() {
            self.start_verification(&key);
        }
    }

    pub fn route(&self, model: &ModelRef) -> Result<Route, String> {
        let state = self.state.lock().unwrap();
        let mut serving: Vec<&Entry> = state.entries.iter().filter(|e| self.file.enabled(&e.key) && e.serves(model)).collect();
        if state.prefer_free {
            serving.sort_by_key(|e| e.pro != Some(false));
        }
        if serving.is_empty() {
            return Err(format!("No AI Studio account can take {}", model.model_id));
        }
        let mut soonest = u64::MAX;
        for entry in serving {
            match entry.plugin.limited_until(&model.model_id) {
                Some(until) => soonest = soonest.min(until),
                None => {
                    let endpoint = AiStudio::endpoint().with_signature_namespace(format!("aistudio:{}", entry.key)).with_plugin(entry.plugin.clone());
                    return Ok(Route { core: None, endpoint, options: GenerateOptions::default(), account: Some(entry.key.clone()) });
                }
            }
        }
        Err(format!("Every AI Studio account is limited on this model until {}", time_of(soonest)))
    }

    /// The request failed on `key`: true when the plugin recorded a limit or verification, so another account may take it.
    pub fn limited(self: &Arc<Self>, key: &str, model: &str, error: &ProviderError) -> bool {
        let blocked = {
            let mut state = self.state.lock().unwrap();
            let Some(entry) = state.entries.iter_mut().find(|e| e.key == key) else { return false };
            entry.refused.insert(model.into(), error.message.clone());
            let verify = entry.plugin.needs_verification();
            (entry.plugin.limited_until(model).is_some() || entry.plugin.denied_until(model).is_some() || verify, verify)
        };
        if blocked.1 {
            self.start_verification(key);
        }
        if blocked.0 {
            self.changed(false);
        }
        blocked.0
    }

    /// The latest QR of the account; starts the verification when it does not run.
    pub fn verification_qr(self: &Arc<Self>, email: &str) -> Result<String, String> {
        let key = {
            let state = self.state.lock().unwrap();
            let entry = state.entries.iter().find(|e| e.label == email).ok_or("No such AI Studio account")?;
            if let Some(verifying) = state.verifying.get(&entry.key).filter(|v| !v.task.is_finished()) {
                return Ok(verifying.qr.clone());
            }
            entry.key.clone()
        };
        self.start_verification(&key);
        Ok(String::new())
    }

    /// Opens the verification page in the account's browser and sends each new QR until the scan is done.
    fn start_verification(self: &Arc<Self>, key: &str) {
        let mut state = self.state.lock().unwrap();
        if state.verifying.get(key).is_some_and(|v| !v.task.is_finished()) {
            return;
        }
        let Some(entry) = state.entries.iter().find(|e| e.key == key) else { return };
        let (page, plugin, email) = (entry.page.clone(), entry.plugin.clone(), entry.label.clone());
        let (this, key_owned) = (self.clone(), key.to_owned());
        let shot = self.dir.join(format!("verify-{key}.png"));
        let task = tokio::spawn(async move {
            let shown = |qr: &str| this.show_qr(&key_owned, &email, qr);
            if let Err(message) = verify(&page, &plugin, &*this.events.network.transport(ID, &key_owned, &this.net), &shot, shown).await {
                let _ = this.events.send(Event::ProviderVerification { provider: ID.into(), email: email.clone(), qr: String::new(), error: Some(message.clone()) });
                let _ = this.events.send(Event::ProviderLoginFailed { provider: ID.into(), message: format!("{email}: {message}") });
            }
            this.changed(true);
        });
        state.verifying.insert(key.to_owned(), Verifying { task, qr: String::new() });
    }

    /// Keeps the QR for a popup opened again and sends it to the GUI.
    fn show_qr(&self, key: &str, email: &str, qr: &str) {
        if let Some(verifying) = self.state.lock().unwrap().verifying.get_mut(key) {
            verifying.qr = qr.to_owned();
        }
        let _ = self.events.send(Event::ProviderVerification { provider: ID.into(), email: email.to_owned(), qr: qr.to_owned(), error: None });
    }

    fn changed(&self, providers: bool) {
        let _ = self.events.send(Event::ProviderUpdated { provider: ID.into() });
        if providers {
            let _ = self.events.send(Event::ProvidersChanged);
        }
    }
}

/// Presses "Verify device", sends the QR as it changes and waits for the status to turn verified.
/// When it fails, the page as it was is saved to `shot`.
async fn verify(page: &Page, plugin: &AiStudio, net: &dyn Transport, shot: &Path, shown: impl Fn(&str)) -> Result<(), String> {
    if plugin.verified(net).await.map_err(|e| e.to_string())? {
        return Ok(());
    }
    let tab = page.new_tab().await?;
    let result = async {
        tab.start_verification().await?;
        sleep(Duration::from_secs(6)).await;
        let started = tokio::time::Instant::now();
        let mut last_qr = tokio::time::Instant::now() - QR_EVERY;
        let mut sent = String::new();
        let mut missing = String::new();
        while started.elapsed() < VERIFY_TIME {
            if sent.is_empty() || last_qr.elapsed() >= QR_EVERY {
                last_qr = tokio::time::Instant::now();
                match tab.qr().await {
                    Ok(png) => {
                        let qr = base64::engine::general_purpose::STANDARD.encode(png);
                        if qr != sent {
                            shown(&qr);
                            sent = qr;
                        }
                    }
                    Err(error) => missing = error,
                }
            }
            if sent.is_empty() && started.elapsed() >= QR_WAIT {
                return Err(format!("The verification QR did not appear: {missing}"));
            }
            if plugin.verified(net).await.map_err(|e| e.to_string())? {
                return Ok(());
            }
            sleep(Duration::from_secs(5)).await;
        }
        Err("The verification QR was not scanned in time".to_owned())
    }
    .await;
    let saved = match &result {
        Err(_) => tab.screenshot(json!({ "format": "png" })).await.ok().and_then(|png| std::fs::write(shot, png).ok()),
        Ok(()) => None,
    };
    tab.close().await;
    match saved {
        Some(()) => result.map_err(|error| format!("{error}. The page is saved in {}", shot.display())),
        None => result,
    }
}

/// The first signed-in address of `ListAccounts`: `["gaia.l.a.r", [["gaia.l.a", 1, name, email, ...]]]`.
fn email_of(text: &str) -> Option<String> {
    let value: Value = serde_json::from_str(text.trim()).ok()?;
    value[1].as_array()?.iter().find_map(|a| a[3].as_str().filter(|e| e.contains('@')).map(str::to_owned))
}

fn time_of(unix_ms: u64) -> String {
    chrono::DateTime::from_timestamp_millis(unix_ms as i64).map(|t| t.to_rfc3339()).unwrap_or_default()
}

fn random_folder() -> String {
    let mut bytes = [0u8; 8];
    let _ = getrandom::fill(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn entry(network: &crate::network::Network, dir: &Path, key: String, label: Option<String>, saved: &SavedAccount) -> Entry {
    let mut page = Page::new(dir.join(&saved.profile));
    page.key = key.clone();
    page.network = network.clone();
    let page = Arc::new(page);
    Entry {
        label: label.unwrap_or_else(|| format!("AI Studio · {key}")),
        key,
        plugin: Arc::new(AiStudio::new(page.clone())),
        page,
        pro: None,
        models: Vec::new(),
        status: AccountStatus::Unchecked,
        refused: HashMap::new(),
        checking: false,
    }
}

fn model_row(model: ncore_aistudio::Model) -> Model {
    Model {
        family: if model.id.starts_with("gemma") { "gemma" } else { "gemini" }.into(),
        id: model.id,
        name: model.name,
        efforts: model.efforts,
        context: model.context,
        output: model.output,
        images: true,
        fast: false,
        older: false,
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
