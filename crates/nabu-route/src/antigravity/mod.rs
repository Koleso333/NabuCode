mod check;
mod models;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use futures_util::future::join_all;
use crate::types::{Account as AccountRow, AccountStatus, Event, Model, Provider, Quota, Refusal};
use ncore::Endpoint;
use ncore_antigravity::{Account, Antigravity, Routes, oauth};
use ncore_tokio::{HyperTransport, TokioClock};
use serde_json::json;

use tokio::task::JoinHandle;

use crate::accounts_file::Rested;
use crate::api_keys::{read_switch, write_switch};
use crate::callback::{Callback, PageColors};

// Ports allowed as redirect targets for the Antigravity OAuth client.
const PORTS: [u16; 6] = [51321, 51322, 51323, 51324, 51325, 51326];

struct Entry {
    account: Account,
    tier: Option<String>,
    status: AccountStatus,
    models: Vec<Model>,
    levels: HashMap<String, Vec<String>>,
    served: HashSet<String>,
    quota: Vec<Quota>,
}

#[derive(Default)]
struct State {
    entries: Vec<Entry>,
    login: Option<JoinHandle<()>>,
    /// Plugin over the working accounts, kept while they stay the same so tokens and cooldowns survive.
    plugin: Option<(Vec<String>, Arc<Antigravity>)>,
    prefer_free: bool,
}

/// Google accounts serving Claude and Gemini through Antigravity.
pub struct Accounts {
    path: PathBuf,
    prefer_free_path: PathBuf,
    net: Arc<HyperTransport>,
    events: crate::events::Events,
    state: Mutex<State>,
    rested: Rested,
}

impl Accounts {
    /// Reads `path` in the ReProxy/NaProxy format `{"accounts": [...]}`.
    pub fn load(
        path: PathBuf,
        net: Arc<HyperTransport>,
        events: impl Into<crate::events::Events>,
    ) -> Arc<Self> {
        let events = events.into();
        let entries = std::fs::read(&path)
            .ok()
            .and_then(|raw| Account::parse_file(&raw).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|account| Entry {
                account,
                tier: None,
                status: AccountStatus::Unchecked,
                models: Vec::new(),
                levels: HashMap::new(),
                served: HashSet::new(),
                quota: Vec::new(),
            })
            .collect();
        let prefer_free_path = path.with_file_name("antigravity-prefer-free.json");
        let state = Mutex::new(State {
            entries,
            prefer_free: read_switch(&prefer_free_path),
            ..State::default()
        });
        Arc::new(Self {
            path,
            prefer_free_path,
            net,
            events,
            state,
            rested: Rested::default(),
        })
    }

    fn transport(&self, key: &str) -> Arc<HyperTransport> {
        self.events.network.select("antigravity", key).unwrap_or_else(|| self.net.clone())
    }

    fn row(&self, e: &Entry) -> AccountRow {
        AccountRow {
            email: e.account.email.clone(),
            id: None,
            max_credits: None,
            tier: e.tier.clone(),
            status: e.status.clone(),
            enabled: e.account.enabled,
        }
    }

    pub fn list(&self) -> Vec<AccountRow> {
        let state = self.state.lock().unwrap();
        state
            .entries
            .iter()
            .map(|e| self.row(e))
            .collect()
    }

    /// Why the account behind `key` cannot take `model` though it works.
    pub(crate) fn refusal(&self, key: &str, model: &crate::types::ModelRef) -> Option<Refusal> {
        let state = self.state.lock().unwrap();
        let entry = state.entries.iter().find(|entry| entry.account.email == key)?;
        let waiting = || state.plugin.as_ref()?.1.refusal(key, &model.model_id).map(|message| Refusal::Limit { message });
        Refusal::of_models(&entry.models, model).or_else(waiting)
    }

    pub(crate) fn details(&self) -> Vec<crate::types::AccountDetails> {
        let state = self.state.lock().unwrap();
        state
            .entries
            .iter()
            .map(|e| crate::types::AccountDetails {
                key: e.account.email.clone(),
                account: self.row(e),
                usage: crate::providers::shares(e.quota.clone(), false),
            })
            .collect()
    }

    /// The provider, present once at least one account works; models are the union over working accounts.
    pub fn provider(&self) -> Option<Provider> {
        let state = self.state.lock().unwrap();
        let mut models: Vec<Model> = Vec::new();
        for entry in state
            .entries
            .iter()
            .filter(|e| !matches!(e.status, AccountStatus::Error { .. }) && e.account.enabled)
        {
            for model in &entry.models {
                if !models.iter().any(|m| m.id == model.id) {
                    models.push(model.clone());
                }
            }
        }
        if models.is_empty() {
            return None;
        }
        models.sort_by(crate::models::strongest_first);
        Some(Provider {
            id: "antigravity".into(),
            name: "Antigravity".into(),
            models,
            custom: false,
        })
    }

    /// Endpoint that spreads requests over the working accounts; `None` when none works.
    pub fn endpoint(self: &Arc<Self>) -> Option<Endpoint> {
        let mut state = self.state.lock().unwrap();
        let working: Vec<&Entry> = state
            .entries
            .iter()
            .filter(|e| e.status == AccountStatus::Work && e.account.enabled)
            .collect();
        if working.is_empty() {
            return None;
        }
        let emails: Vec<String> = working.iter().map(|e| e.account.email.clone()).collect();
        let mut routes = Routes::default();
        for entry in &working {
            let email = &entry.account.email;
            routes.levels.extend(entry.levels.clone());
            routes.served.insert(email.clone(), entry.served.clone());
            if state.prefer_free && entry.tier.as_deref() == Some("free") {
                routes.preferred.insert(email.clone());
            }
        }
        let plugin = match &state.plugin {
            Some((cached, plugin)) if *cached == emails => plugin.clone(),
            _ => {
                let plugin = Arc::new(Antigravity::new(working.iter().map(|e| e.account.clone()).collect()));
                if let Some(resolve) = self.events.network.0.clone() {
                    let network = crate::network::Network(Some(resolve));
                    plugin.set_transport(Arc::new(move |email| network.select("antigravity", email).unwrap()));
                }
                let accounts = Arc::downgrade(self);
                plugin.set_reporter(Arc::new(move |email, raw| {
                    if let (Some(accounts), Some(message)) = (accounts.upgrade(), check::account_error(raw)) {
                        accounts.failed(email, message);
                    }
                }));
                state.plugin = Some((emails, plugin.clone()));
                plugin
            }
        };
        plugin.set_routes(routes);
        Some(Antigravity::endpoint().with_plugin(plugin))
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

    /// Quota over every account that reported one.
    /// Empty until some working account reports a quota.
    pub fn quota(&self) -> Vec<Quota> {
        let state = self.state.lock().unwrap();
        if !state
            .entries
            .iter()
            .any(|e| e.status == AccountStatus::Work && e.account.enabled && !e.quota.is_empty())
        {
            return Vec::new();
        }
        crate::quota::combine(
            state
                .entries
                .iter()
                .filter(|e| e.account.enabled)
                .flat_map(|e| &e.quota),
        )
    }

    /// Starts a browser sign-in and returns its URL; the account arrives later as an event.
    pub async fn login(self: &Arc<Self>, colors: Option<PageColors>) -> Result<String, String> {
        if let Some(previous) = self.state.lock().unwrap().login.take() {
            previous.abort();
        }
        let callback = Callback::bind(&PORTS, "/oauth-callback", colors)
            .await
            .map_err(|e| format!("Could not open the sign-in callback: {e}"))?;
        let start = oauth::start_login(&callback.redirect);
        let url = start.url.clone();
        let this = self.clone();
        let task = tokio::spawn(async move {
            let redirect = callback.redirect.clone();
            let result = match callback.code(start.state).await {
                Ok(code) => {
                    oauth::finish_login(&*this.transport(""), &TokioClock, &code, &start.verifier, &redirect)
                        .await
                        .map_err(|e| e.to_string())
                }
                Err(e) => Err(e),
            };
            match result {
                Ok(account) => this.add(account).await,
                Err(message) => {
                    let _ = this.events.send(Event::AntigravityLoginFailed { message });
                }
            }
        });
        self.state.lock().unwrap().login = Some(task);
        Ok(url)
    }

    pub fn cancel_login(&self) {
        if let Some(login) = self.state.lock().unwrap().login.take() {
            login.abort();
        }
    }

    async fn add(self: &Arc<Self>, account: Account) {
        let email = account.email.clone();
        {
            let mut state = self.state.lock().unwrap();
            state.entries.retain(|e| e.account.email != email);
            state.entries.push(Entry {
                account,
                tier: None,
                status: AccountStatus::Unchecked,
                models: Vec::new(),
                levels: HashMap::new(),
                served: HashSet::new(),
                quota: Vec::new(),
            });
        }
        self.save();
        self.check(&[email], true).await;
    }

    pub fn remove(&self, email: &str) {
        self.state
            .lock()
            .unwrap()
            .entries
            .retain(|e| e.account.email != email);
        self.save();
        self.changed(true);
    }

    pub fn set_enabled(self: &Arc<Self>, email: &str, enabled: bool) {
        let due = {
            let mut state = self.state.lock().unwrap();
            let mut changed = false;
            for entry in state.entries.iter_mut().filter(|e| e.account.email == email) {
                changed |= entry.account.enabled != enabled;
                entry.account.enabled = enabled;
            }
            enabled && changed && self.rested.turned_on(email)
        };
        if !enabled {
            self.rested.turned_off(email);
        }
        self.save();
        self.changed(true);
        if due {
            let this = self.clone();
            let emails = [email.to_owned()];
            tokio::spawn(async move { this.check(&emails, true).await });
        }
    }

    pub fn remove_all(&self) {
        self.state.lock().unwrap().entries.clear();
        self.save();
        self.changed(true);
    }

    pub async fn check_account(self: &Arc<Self>, email: &str) {
        self.check(&[email.to_owned()], false).await;
    }

    /// Re-checks every account without a probe request.
    pub async fn check_all(self: &Arc<Self>) {
        let emails: Vec<String> = self
            .state
            .lock()
            .unwrap()
            .entries
            .iter()
            .map(|e| e.account.email.clone())
            .collect();
        self.check(&emails, false).await;
    }

    /// Re-checks the accounts at their limit, whose quota may be back.
    pub async fn check_limited(self: &Arc<Self>) {
        let emails: Vec<String> = {
            let state = self.state.lock().unwrap();
            state
                .entries
                .iter()
                .filter(|e| matches!(e.status, AccountStatus::Limit { .. }))
                .map(|e| e.account.email.clone())
                .collect()
        };
        if !emails.is_empty() {
            self.check(&emails, false).await;
        }
    }

    /// A chat found the account banned or asked to verify it; it leaves the rotation until checked again.
    fn failed(&self, email: &str, message: String) {
        {
            let mut state = self.state.lock().unwrap();
            if let Some(entry) = state.entries.iter_mut().find(|e| e.account.email == email) {
                entry.status = AccountStatus::Error { message };
            }
        }
        self.changed(true);
    }

    /// Reads only the quota of every account; an account whose read fails keeps its last one.
    pub async fn refresh_quota(&self) {
        let accounts: Vec<Account> = self
            .state
            .lock()
            .unwrap()
            .entries
            .iter()
            .filter(|e| e.account.enabled)
            .map(|e| e.account.clone())
            .collect();
        let quotas = join_all(
            accounts
                .iter()
                .map(|account| async move { check::quota(&self.transport(&account.email), account).await }),
        )
        .await;
        {
            let mut state = self.state.lock().unwrap();
            for (account, quota) in accounts.iter().zip(quotas) {
                if let Some(entry) = state
                    .entries
                    .iter_mut()
                    .find(|e| e.account.email == account.email)
                    && let Ok(quota) = quota
                {
                    entry.quota = quota;
                }
            }
        }
        self.changed(false);
    }

    async fn check(self: &Arc<Self>, emails: &[String], probe: bool) {
        let accounts: Vec<Account> = {
            let mut state = self.state.lock().unwrap();
            state
                .entries
                .iter_mut()
                .filter(|e| emails.contains(&e.account.email) && e.account.enabled)
                .map(|e| {
                    e.status = AccountStatus::Checking;
                    e.account.clone()
                })
                .collect()
        };
        self.changed(false);

        join_all(accounts.into_iter().map(|account| async move {
            let report = check::check(&self.transport(&account.email), &account, probe).await;
            {
                let mut state = self.state.lock().unwrap();
                if let Some(entry) = state
                    .entries
                    .iter_mut()
                    .find(|e| e.account.email == account.email)
                {
                    entry.tier = report.tier;
                    entry.models = report.models;
                    entry.levels = report.levels;
                    entry.served = report.served;
                    entry.quota = report.quota;
                    entry.status = report.status;
                }
            }
            self.changed(false);
        }))
        .await;
        self.changed(true);
    }

    fn changed(&self, providers: bool) {
        let _ = self.events.send(Event::AntigravityAccounts {
            accounts: self.list(),
        });
        let _ = self.events.send(Event::AntigravityQuota {
            quota: self.quota(),
        });
        if providers {
            let _ = self.events.send(Event::ProvidersChanged);
        }
    }

    fn save(&self) {
        let accounts: Vec<Account> = self
            .state
            .lock()
            .unwrap()
            .entries
            .iter()
            .map(|e| e.account.clone())
            .collect();
        let body =
            serde_json::to_string_pretty(&json!({ "accounts": accounts })).expect("serializable");
        let write = || -> std::io::Result<()> {
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = self.path.with_extension("json.tmp");
            std::fs::write(&tmp, body)?;
            std::fs::rename(tmp, &self.path)
        };
        if let Err(e) = write() {
            eprintln!("[antigravity] could not save accounts: {e}");
        }
    }
}

#[cfg(test)]
impl Accounts {
    /// A working account with one model, for tests; returns its key.
    pub(crate) fn seed(&self, model: Model) -> String {
        let account = Account { email: "antigravity@example.test".into(), refresh_token: "r".into(), project_id: None, enabled: true };
        let key = account.email.clone();
        self.state.lock().unwrap().entries.push(Entry {
            account,
            tier: None,
            status: AccountStatus::Work,
            served: HashSet::from([model.id.clone()]),
            models: vec![model],
            levels: HashMap::new(),
            quota: Vec::new(),
        });
        key
    }
}
