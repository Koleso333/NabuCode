mod cookies;
#[cfg(test)]
mod tests;

use crate::{
    accounts_file::AccountsFile,
    api_keys::{read_switch, write_switch},
    models::Route,
};
use cookies::{CookieTransport, StoredCookie};
use crate::types::{Account, AccountStatus, Event, Model, ModelRef, Provider};
use ncore::core::{ErrorKind, ProviderError};
use ncore::rt::{BoxFuture, boxed};
use ncore::{GenerateOptions, Transport, core::ir};
use ncore_claudeaccchat::{ClaudeAccChat, Config, CredentialStore, Credentials};
use ncore_tokio::{TokioClock, TokioSpawner};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
#[cfg(test)]
use tokio::sync::broadcast;

pub const ID: &str = "claudeaccchat";

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct SavedAccount {
    #[serde(default)]
    generation: String,
    cookies: Vec<StoredCookie>,
    organization: String,
    #[serde(default)]
    quota: Vec<crate::types::Quota>,
    #[serde(default)]
    limited_until: Option<i64>,
}

struct Store {
    file: Arc<AccountsFile<SavedAccount>>,
    key: String,
    current: Mutex<SavedAccount>,
}

impl CredentialStore for Store {
    fn load(&self) -> BoxFuture<'_, Result<Credentials, String>> {
        boxed(async {
            let saved = self.current.lock().unwrap();
            if !self.key.is_empty()
                && self
                    .file
                    .credentials(&self.key)
                    .is_none_or(|current| current.generation != saved.generation)
            {
                return Err("Claude Chat account was removed or its session was replaced".into());
            }
            Ok(Credentials {
                cookie: cookies::header(&saved.cookies, "/"),
                organization: saved.organization.clone(),
            })
        })
    }
}

struct Entry {
    key: String,
    email: String,
    plugin: Arc<ClaudeAccChat>,
    store: Arc<Store>,
    status: AccountStatus,
    checking: bool,
    models: Vec<Model>,
    tier: Option<&'static str>,
    watch: Watch,
}

impl Entry {
    fn is_free(&self) -> bool {
        self.tier == Some("free")
    }
}

struct Switch {
    path: PathBuf,
    on: AtomicBool,
}

impl Switch {
    fn load(path: PathBuf) -> Self {
        let on = AtomicBool::new(read_switch(&path));
        Self { path, on }
    }

    fn get(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    fn set(&self, enabled: bool) -> std::io::Result<()> {
        write_switch(&self.path, enabled)?;
        self.on.store(enabled, Ordering::Relaxed);
        Ok(())
    }
}

/// When the account's quota was last seen, probed and used by the person; drives auto-probing.
#[derive(Default)]
struct Watch {
    seen: Option<Instant>,
    probed: Option<Instant>,
    used: Option<Instant>,
    flat: u32,
}

const FRESH: Duration = Duration::from_secs(30 * 60);
const PROBE_COOLDOWN: Duration = Duration::from_secs(60 * 60);
const FLAT_RECHECK: Duration = Duration::from_secs(6 * 60 * 60);
const FLAT_PROBES: u32 = 3;
const FLAT_DELTA: f64 = 0.02;

impl Watch {
    fn due(&self, now: Instant) -> bool {
        let since = |t: Option<Instant>| t.map_or(Duration::MAX, |t| now.duration_since(t));
        if since(self.seen) < FRESH {
            return false;
        }
        let idle_flat = self.flat >= FLAT_PROBES && since(self.used) > since(self.probed);
        since(self.probed) >= if idle_flat { FLAT_RECHECK } else { PROBE_COOLDOWN }
    }

    fn probed(&mut self, now: Instant, changed: bool) {
        let worked = self.used.is_some_and(|used| self.probed.is_none_or(|p| used > p));
        self.flat = if changed || worked { 0 } else { self.flat + 1 };
        self.probed = Some(now);
        self.seen = Some(now);
    }
}

pub struct Accounts {
    file: Arc<AccountsFile<SavedAccount>>,
    net: Arc<dyn Transport>,
    events: crate::events::Events,
    entries: Mutex<Vec<Entry>>,
    checking: tokio::sync::Mutex<()>,
    sessions: Mutex<std::collections::HashMap<String, String>>,
    prefer_free: Switch,
    free_limit: Switch,
}

impl Accounts {
    pub fn load(
        dir: &Path,
        net: Arc<dyn Transport>,
        events: impl Into<crate::events::Events>,
    ) -> Arc<Self> {
        let events = events.into();
        let file: Arc<AccountsFile<SavedAccount>> =
            AccountsFile::load(dir.join("claudeaccchat-accounts.json"), None);
        let entries = file
            .list()
            .into_iter()
            .map(|s| {
                make_entry(
                    &file,
                    events.network.transport(ID, &s.key, &net),
                    s.key,
                    s.email.unwrap_or_default(),
                    s.credentials,
                )
            })
            .collect();
        Arc::new(Self {
            file,
            net,
            events,
            entries: Mutex::new(entries),
            checking: tokio::sync::Mutex::new(()),
            sessions: Mutex::default(),
            prefer_free: Switch::load(dir.join("claudeaccchat-prefer-free.json")),
            free_limit: Switch::load(dir.join("claudeaccchat-free-limit.json")),
        })
    }

    pub fn prefer_free(&self) -> bool {
        self.prefer_free.get()
    }

    pub fn set_prefer_free(&self, enabled: bool) -> std::io::Result<()> {
        self.prefer_free.set(enabled)?;
        self.changed();
        Ok(())
    }

    pub fn free_limit(&self) -> bool {
        self.free_limit.get()
    }

    pub fn set_free_limit(&self, enabled: bool) -> std::io::Result<()> {
        self.free_limit.set(enabled)?;
        self.changed();
        Ok(())
    }

    fn changed(&self) {
        let _ = self.events.send(Event::ProviderUpdated {
            provider: ID.into(),
        });
        let _ = self.events.send(Event::ProvidersChanged);
    }

    pub(crate) fn forget_session(&self, session: &str) {
        self.sessions.lock().unwrap().remove(session);
    }

    fn row(&self, e: &Entry) -> Account {
        Account {
            email: e.email.clone(),
            id: Some(e.key.clone()),
            tier: e.tier.map(str::to_owned),
            max_credits: None,
            status: if e.checking {
                AccountStatus::Checking
            } else {
                current_status(e)
            },
            enabled: self.file.enabled(&e.key),
        }
    }

    pub fn list(&self) -> Vec<Account> {
        self.entries
            .lock()
            .unwrap()
            .iter()
            .map(|e| self.row(e))
            .collect()
    }

    /// Why the account behind `key` cannot take `model` though it works.
    pub(crate) fn refusal(&self, key: &str, model: &crate::types::ModelRef) -> Option<crate::types::Refusal> {
        self.entries.lock().unwrap().iter().find(|entry| entry.key == key).and_then(|entry| crate::types::Refusal::of_models(&entry.models, model))
    }

    pub(crate) fn details(&self) -> Vec<crate::types::AccountDetails> {
        self.entries
            .lock()
            .unwrap()
            .iter()
            .map(|e| crate::types::AccountDetails {
                key: e.key.clone(),
                account: self.row(e),
                usage: crate::providers::shares(active_quota(&e.store.current.lock().unwrap()), true),
            })
            .collect()
    }

    pub fn quota(&self) -> Vec<crate::types::Quota> {
        let entries = self.entries.lock().unwrap();
        let quotas: Vec<_> = entries
            .iter()
            .filter(|e| {
                self.file.enabled(&e.key)
                    && matches!(
                        current_status(e),
                        AccountStatus::Work | AccountStatus::Limit { .. }
                    )
            })
            .flat_map(|e| active_quota(&e.store.current.lock().unwrap()))
            .collect();
        let mut combined = crate::quota::combine(quotas.iter());
        let order = |family: &str| match family {
            "5h" => 0,
            "7d" => 1,
            _ => 2,
        };
        combined.sort_by(|a, b| {
            order(&a.family)
                .cmp(&order(&b.family))
                .then_with(|| a.family.cmp(&b.family))
        });
        combined
    }

    pub fn limited(&self, key: &str, message: &str) {
        let mut entries = self.entries.lock().unwrap();
        if let Some(entry) = entries.iter_mut().find(|e| e.key == key) {
            let mut saved = entry.store.current.lock().unwrap();
            let limits = entry.plugin.message_limits();
            if let Some(limits) = &limits {
                let quota = quota_from_limits(limits);
                if !quota.is_empty() {
                    merge_quota(&mut saved.quota, quota);
                }
            }
            let exceeded = limits.as_ref().and_then(exceeded_reset);
            let reset = active_quota(&saved)
                .iter()
                .filter(|q| q.remaining <= 0.0)
                .filter_map(|q| {
                    q.reset
                        .as_ref()
                        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                        .map(|d| d.timestamp())
                })
                .chain(exceeded)
                .max();
            saved.limited_until =
                Some(reset.unwrap_or_else(|| chrono::Utc::now().timestamp() + 300));
            entry.status = AccountStatus::Limit {
                message: message.into(),
            };
            let current = saved.clone();
            let _ = self.file.try_update(key, |s| {
                if s.credentials.generation == current.generation {
                    s.credentials = current;
                }
            });
        }
        self.sessions.lock().unwrap().retain(|_, v| v != key);
        drop(entries);
        self.changed();
    }

    pub fn errored(&self, key: &str, message: &str) {
        let mut entries = self.entries.lock().unwrap();
        if let Some(entry) = entries.iter_mut().find(|e| e.key == key) {
            entry.status = AccountStatus::Error {
                message: message.into(),
            };
        }
        self.sessions.lock().unwrap().retain(|_, v| v != key);
        drop(entries);
        self.changed();
    }

    pub fn handle_error(&self, key: &str, error: &ProviderError) -> bool {
        match error.kind {
            // Busy for a moment, quota is fine: the account stays usable
            ErrorKind::RateLimited if ncore_claudeaccchat::is_concurrent_limit(&error.raw) => false,
            ErrorKind::RateLimited => {
                self.limited(key, &error.message);
                true
            }
            ErrorKind::Auth | ErrorKind::PermissionDenied => {
                self.errored(key, &error.message);
                true
            }
            _ => false,
        }
    }

    pub fn provider(&self) -> Option<Provider> {
        let mut models = Vec::<Model>::new();
        for entry in self.entries.lock().unwrap().iter().filter(|e| {
            self.file.enabled(&e.key)
                && matches!(
                    current_status(e),
                    AccountStatus::Work | AccountStatus::Limit { .. }
                )
        }) {
            for model in &entry.models {
                if !models.iter().any(|m| m.id == model.id) {
                    models.push(model.clone());
                }
            }
        }
        models.sort_by(crate::models::strongest_first);
        (!models.is_empty()).then(|| Provider {
            id: ID.into(),
            name: "Claude Chat".into(),
            models,
            custom: false,
        })
    }

    pub async fn import(&self, raw: &str) -> Result<(), String> {
        let _guard = self.checking.lock().await;
        let batch = cookies::import_many(raw)?;
        let total = batch.len();
        let mut imported = 0usize;
        let mut last_err = None;
        for (idx, cookies) in batch.into_iter().enumerate() {
            match self.import_one(cookies).await {
                Ok(()) => imported += 1,
                Err(err) => {
                    if total == 1 {
                        return Err(err);
                    }
                    eprintln!("[ClaudeAccChat] batch import #{}/{} failed: {err}", idx + 1, total);
                    last_err = Some(err);
                }
            }
        }
        if imported == 0 {
            return Err(last_err.unwrap_or_else(|| "No valid Claude Chat cookies found".into()));
        }
        Ok(())
    }

    async fn import_one(&self, cookies: Vec<StoredCookie>) -> Result<(), String> {
        let organization = cookies
            .iter()
            .find(|c| c.name == "lastActiveOrg")
            .map(|c| c.value.clone())
            .filter(|s| valid_uuid(s))
            .unwrap_or_else(|| "00000000-0000-0000-0000-000000000000".into());
        let saved = SavedAccount {
            generation: crate::accounts_file::new_key(),
            cookies,
            organization,
            quota: Vec::new(),
            limited_until: None,
        };
        let probe = make_entry(
            &self.file,
            self.events.network.transport(ID, "", &self.net),
            String::new(),
            String::new(),
            saved.clone(),
        );
        let bootstrap = probe.plugin.bootstrap().await.map_err(|e| e.to_string())?;
        let account = &bootstrap["account"];
        let email = account["email_address"]
            .as_str()
            .ok_or("Claude did not return an account email")?
            .to_owned();
        let memberships = account["memberships"]
            .as_array()
            .ok_or("Claude account has no organizations")?;
        let member = chat_member(memberships, &saved.organization)
            .ok_or("Claude account has no organizations")?;
        let organization = member["organization"]["uuid"]
            .as_str()
            .filter(|s| valid_uuid(s))
            .ok_or("Invalid Claude organization")?
            .to_owned();
        let (models, tier) = if organization == saved.organization {
            (catalog(member, &bootstrap), tier_of(member))
        } else {
            probe.store.current.lock().unwrap().organization = organization.clone();
            let refreshed = probe.plugin.bootstrap().await.map_err(|e| e.to_string())?;
            let member = refreshed["account"]["memberships"]
                .as_array()
                .and_then(|m| m.iter().find(|m| m["organization"]["uuid"] == organization))
                .ok_or("Claude organization disappeared during import")?;
            (catalog(member, &refreshed), tier_of(member))
        };
        if models.is_empty() {
            return Err("Claude did not return models for this organization".into());
        }
        let mut current = probe.store.current.lock().unwrap().clone();
        current.organization = organization;
        if let Ok(usage) = probe.plugin.usage().await {
            current.quota = quota_from_usage(&usage);
        }
        let mut watch = Watch::default();
        if let Some(model) = probe_model(&models)
            && let Ok(Some(limits)) = probe.plugin.probe(&model).await
        {
            let probed = quota_from_limits(&limits);
            if !probed.is_empty() {
                merge_quota(&mut current.quota, probed);
                let now = Instant::now();
                watch.probed(now, true);
            }
        }
        let old = self
            .file
            .list()
            .into_iter()
            .find(|s| s.email.as_deref() == Some(&email));
        let key = if let Some(old) = old {
            self.file.try_replace(&old.key, &current)?;
            old.key
        } else {
            self.file.try_add(current.clone())?
        };
        self.file
            .try_update(&key, |saved| saved.email = Some(email.clone()))?;
        let mut entry = make_entry(&self.file, self.events.network.transport(ID, &key, &self.net), key.clone(), email, current);
        entry.models = models;
        entry.tier = tier;
        entry.watch = watch;
        entry.status = AccountStatus::Work;
        let mut entries = self.entries.lock().unwrap();
        entries.retain(|e| e.key != key);
        entries.push(entry);
        drop(entries);
        self.changed();
        Ok(())
    }

    pub fn remove(&self, email: Option<&str>, id: Option<&str>) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        let keys: Vec<_> = entries
            .iter()
            .filter(|e| {
                id.map_or_else(
                    || email.is_none_or(|email| email == e.email),
                    |id| e.key == id,
                )
            })
            .map(|e| e.key.clone())
            .collect();
        self.file.try_remove_many(&keys)?;
        entries.retain(|e| !keys.contains(&e.key));
        drop(entries);
        self.changed();
        Ok(())
    }

    pub fn set_enabled(self: &Arc<Self>, email: &str, id: Option<&str>, enabled: bool) {
        let keys: Vec<String> = self
            .entries
            .lock()
            .unwrap()
            .iter()
            .filter(|e| id.map_or_else(|| e.email == email, |id| e.key == id))
            .map(|e| e.key.clone())
            .collect();
        let due: Vec<String> = keys
            .iter()
            .filter(|key| self.file.set_enabled(key, enabled))
            .cloned()
            .collect();
        if !enabled {
            self.sessions.lock().unwrap().retain(|_, key| !keys.contains(key));
        }
        self.changed();
        if !due.is_empty() {
            let this = self.clone();
            tokio::spawn(async move {
                for key in due {
                    this.check(true, Some(&key)).await;
                }
            });
        }
    }

    pub async fn check_account(&self, email: &str, id: Option<&str>) {
        let key = self.entries.lock().unwrap().iter().find(|e| id.map_or_else(|| e.email == email, |id| e.key == id)).map(|e| e.key.clone());
        if let Some(key) = key {
            self.check(true, Some(&key)).await;
        }
    }

    pub async fn check_all(&self) {
        self.check(true, None).await;
    }

    pub async fn check_periodic(&self) {
        self.check(false, None).await;
    }

    async fn check(&self, force: bool, only: Option<&str>) {
        let _guard = self.checking.lock().await;
        let now = Instant::now();
        let plugins: Vec<_> = self
            .entries
            .lock()
            .unwrap()
            .iter_mut()
            .filter(|e| {
                self.file.enabled(&e.key)
                    && only.is_none_or(|key| key == e.key)
                    && (force || !matches!(e.status, AccountStatus::Error { .. }))
            })
            .map(|e| {
                e.checking = true;
                let limited = matches!(current_status(e), AccountStatus::Limit { .. });
                let probe = (force || !limited && e.watch.due(now))
                    .then(|| probe_model(&e.models))
                    .flatten();
                (e.key.clone(), e.plugin.clone(), probe)
            })
            .collect();
        self.changed();
        use futures_util::{StreamExt, stream::FuturesUnordered};
        let mut pending: FuturesUnordered<_> = plugins
            .into_iter()
            .map(|(key, plugin, probe)| async move {
                let result = plugin.bootstrap().await;
                let usage = if result.is_ok() {
                    plugin.usage().await.ok()
                } else {
                    None
                };
                let tried = probe.is_some();
                let limits = match (&result, probe) {
                    (Ok(_), Some(model)) => plugin.probe(&model).await.ok().flatten(),
                    _ => None,
                };
                (key, plugin, result, usage, tried, limits)
            })
            .collect();
        while let Some((key, plugin, result, usage, tried, limits)) = pending.next().await {
            let mut entries = self.entries.lock().unwrap();
            let Some(entry) = entries
                .iter_mut()
                .find(|e| e.key == key && Arc::ptr_eq(&e.plugin, &plugin))
            else {
                continue;
            };
            entry.checking = false;
            match result {
                Ok(value) => {
                    let from_usage = usage.as_ref().map(quota_from_usage);
                    let mut incoming = from_usage.clone().unwrap_or_default();
                    let probed = limits.as_ref().map(quota_from_limits).unwrap_or_default();
                    if !probed.is_empty() {
                        let changed = quota_changed(&entry.store.current.lock().unwrap(), &probed);
                        entry.watch.probed(Instant::now(), changed);
                        incoming.extend(probed);
                    } else if tried {
                        entry.watch.probed = Some(Instant::now());
                    }
                    if !incoming.is_empty() || from_usage.is_some() {
                        let mut current = entry.store.current.lock().unwrap();
                        merge_quota(&mut current.quota, incoming);
                        if let Some(from_usage) = &from_usage {
                            drop_missing_scoped(&mut current.quota, from_usage);
                        }
                        if !active_quota(&current).iter().any(|q| q.remaining <= 0.0) {
                            current.limited_until = None;
                        }
                        let updated = current.clone();
                        entry.watch.seen = Some(Instant::now());
                        let _ = self.file.try_update(&key, |saved| {
                            if saved.credentials.generation == updated.generation {
                                saved.credentials = updated;
                            }
                        });
                    }
                    let saved = self.file.credentials(&key);
                    let member = value["account"]["memberships"].as_array().and_then(|m| {
                        m.iter().find(|m| {
                            Some(m["organization"]["uuid"].as_str().unwrap_or(""))
                                == saved.as_ref().map(|s| s.organization.as_str())
                        })
                    });
                    entry.models = member.map(|m| catalog(m, &value)).unwrap_or_default();
                    entry.tier = member.and_then(tier_of);
                    entry.status = if entry.models.is_empty() {
                        AccountStatus::Error {
                            message: "No models available for this Claude organization".into(),
                        }
                    } else {
                        AccountStatus::Work
                    };
                }
                Err(error) => {
                    entry.status = AccountStatus::Error {
                        message: error.to_string(),
                    }
                }
            }
            drop(entries);
            self.changed();
        }
        self.changed();
    }

    fn usable(&self, entry: &Entry, model: &str) -> bool {
        self.file.enabled(&entry.key)
            && matches!(current_status(entry), AccountStatus::Work)
            && entry.models.iter().any(|m| m.id == model)
    }

    /// The lowered context window of `entry`, if the limit applies to it.
    fn cap(&self, entry: &Entry, model: &str) -> Option<u64> {
        (self.free_limit.get() && entry.is_free())
            .then(|| free_cap(model))
            .flatten()
    }

    /// With Free first: a Free account the chat fits, then a paid one, then an outgrown Free.
    fn rank(&self, entry: &Entry, model: &str, size: u64) -> u8 {
        if !self.prefer_free.get() {
            0
        } else if !entry.is_free() {
            1
        } else if self.cap(entry, model).is_none_or(|cap| size < cap) {
            2
        } else {
            0
        }
    }

    /// The best-ranked account; among equals the session's own, then the one with the most quota.
    fn pick<'a>(&self, entries: &'a [Entry], session: &str, model: &str, size: u64) -> Option<&'a Entry> {
        let previous = self.sessions.lock().unwrap().get(session).cloned();
        let own = |e: &Entry| previous.as_ref() == Some(&e.key);
        entries
            .iter()
            .filter(|e| self.usable(e, model))
            .max_by(|a, b| {
                self.rank(a, model, size)
                    .cmp(&self.rank(b, model, size))
                    .then(own(a).cmp(&own(b)))
                    .then(headroom(a).total_cmp(&headroom(b)))
            })
    }

    /// Context window of the session: with Free first the chat can move to any account, otherwise it is the picked one's.
    pub fn context(&self, session: &str, model: &str) -> Option<u64> {
        let entries = self.entries.lock().unwrap();
        let window = |e: &Entry| {
            let full = e.models.iter().find(|m| m.id == model)?.context;
            Some(self.cap(e, model).map_or(full, |cap| cap.min(full)))
        };
        if self.prefer_free.get() {
            entries.iter().filter(|e| self.usable(e, model)).filter_map(window).max()
        } else {
            self.pick(&entries, session, model, 0).and_then(window)
        }
    }

    /// Whether a chat of `size` tokens should leave `account` for a better one.
    pub fn outranked(&self, session: &str, model: &str, size: u64, account: &str) -> bool {
        let entries = self.entries.lock().unwrap();
        let Some(current) = entries.iter().find(|e| e.key == account) else {
            return false;
        };
        self.pick(&entries, session, model, size)
            .is_some_and(|best| self.rank(best, model, size) > self.rank(current, model, size))
    }

    pub fn route(
        &self,
        session: &str,
        model: &ModelRef,
        request: &mut ir::Request,
        size: u64,
    ) -> Result<Route, String> {
        let entries = self.entries.lock().unwrap();
        let entry = self
            .pick(&entries, session, &model.model_id, size)
            .ok_or("No Claude Chat account with this model has available quota")?;
        self.sessions.lock().unwrap().insert(session.into(), entry.key.clone());
        let known = entry
            .models
            .iter()
            .find(|m| m.id == model.model_id)
            .unwrap();
        request.reasoning = model
            .variant
            .as_ref()
            .filter(|e| known.efforts.contains(e))
            .map(|effort| ir::ReasoningCfg {
                mode: Some(ir::ReasoningMode::Adaptive),
                effort: Some(effort.clone()),
                include: Some(true),
                ..Default::default()
            });
        let mut options = GenerateOptions::default();
        options.cache = Some(ncore::CachePolicy::none());
        options.encode.default_max_tokens = Some(16384);
        options.headers.push(ClaudeAccChat::session(format!(
            "{}:{}",
            session,
            crate::accounts_file::new_key()
        )));
        Ok(Route {
            core: None,
            endpoint: ClaudeAccChat::endpoint().with_plugin(entry.plugin.clone()),
            options,
            account: Some(entry.key.clone()),
        })
    }

    pub async fn finish(&self, route: &Route) {
        let now = Instant::now();
        let plugin = self
            .entries
            .lock()
            .unwrap()
            .iter_mut()
            .find(|e| Some(&e.key) == route.account.as_ref())
            .map(|e| {
                e.watch.used = Some(now);
                (e.plugin.clone(), e.store.clone(), e.key.clone())
            });
        let key = route
            .options
            .headers
            .iter()
            .find(|(name, _)| name == ncore_claudeaccchat::SESSION_HEADER)
            .map(|(_, value)| value.clone());
        if let (Some((plugin, store, account)), Some(key)) = (plugin, key) {
            if let Some(limits) = plugin.message_limits() {
                let quota = quota_from_limits(&limits);
                if !quota.is_empty() {
                    let mut current = store.current.lock().unwrap();
                    merge_quota(&mut current.quota, quota);
                    let generation = current.generation.clone();
                    let merged = current.quota.clone();
                    drop(current);
                    if let Some(entry) = self.entries.lock().unwrap().iter_mut().find(|e| e.key == account) {
                        entry.watch.seen = Some(now);
                    }
                    let _ = self.file.try_update(&account, |saved| {
                        if saved.credentials.generation == generation {
                            saved.credentials.quota = merged;
                        }
                    });
                }
                self.changed();
            }
            if plugin.close_session(&key).await.is_err() {
                eprintln!("[ClaudeAccChat] temporary conversation cleanup failed");
            }
        }
    }
}

fn make_entry(
    file: &Arc<AccountsFile<SavedAccount>>,
    net: Arc<dyn Transport>,
    key: String,
    email: String,
    saved: SavedAccount,
) -> Entry {
    let store = Arc::new(Store {
        file: file.clone(),
        key: key.clone(),
        current: Mutex::new(saved),
    });
    let transport = Arc::new(CookieTransport {
        net,
        store: store.clone(),
    });
    let plugin = Arc::new(
        ClaudeAccChat::with_config(
            store.clone(),
            transport,
            Config {
                replay_history: true,
                ..Config::default()
            },
        )
        .with_runtime(Arc::new(TokioClock), Arc::new(TokioSpawner)),
    );
    Entry {
        key,
        email,
        plugin,
        store,
        status: AccountStatus::Unchecked,
        checking: false,
        models: Vec::new(),
        tier: None,
        watch: Watch::default(),
    }
}

fn tier_of(member: &Value) -> Option<&'static str> {
    let capabilities = member["organization"]["capabilities"].as_array()?;
    let has = |name: &str| capabilities.iter().any(|c| c == name);
    Some(if has("claude_max") {
        "max"
    } else if has("claude_pro") {
        "pro"
    } else if has("raven") {
        "team"
    } else {
        "free"
    })
}

fn free_cap(model: &str) -> Option<u64> {
    if model.contains("sonnet") {
        Some(150_000)
    } else if model.contains("haiku") {
        Some(200_000)
    } else {
        None
    }
}

fn valid_uuid(value: &str) -> bool {
    value.len() == 36
        && value.chars().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

/// An account can also own an API console organization, which has no chat models.
fn chat_member<'a>(memberships: &'a [Value], preferred: &str) -> Option<&'a Value> {
    let chat = |m: &&Value| {
        m["organization"]["capabilities"]
            .as_array()
            .is_some_and(|caps| caps.iter().any(|c| c == "chat"))
    };
    memberships
        .iter()
        .filter(chat)
        .find(|m| m["organization"]["uuid"] == preferred)
        .or_else(|| memberships.iter().find(chat))
        .or_else(|| memberships.iter().find(|m| m["organization"]["uuid"] == preferred))
        .or_else(|| memberships.first())
}

fn catalog(member: &Value, bootstrap: &Value) -> Vec<Model> {
    member["organization"]["claude_ai_bootstrap_models_config"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let id = v["model"].as_str()?;
            let selected = bootstrap["model_selector_config"]
                .as_array()
                .and_then(|configs| configs.iter().find(|v| v["id"] == "chat"))
                .and_then(|config| config["models"].as_array())
                .and_then(|models| models.iter().find(|v| v["id"] == id))?;
            if selected["disabled"] == true || !selected["disabled_reason"].is_null() {
                return None;
            }
            let selected = Some(selected);
            Some(Model {
                id: id.into(),
                name: v["name"].as_str().unwrap_or(id).into(),
                family: "claude".into(),
                efforts: selected
                    .and_then(|v| v["thinking"]["effort_options"].as_array())
                    .map(|options| {
                        options
                            .iter()
                            .filter_map(|v| v["id"].as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
                context: v["hard_limit"].as_u64().unwrap_or(200_000),
                output: 0,
                images: selected.is_some_and(|v| v["capabilities"]["mm_images"] == true),
                fast: false,
                older: false,
            })
        })
        .collect()
}

/// Chat limit windows other than 5h and 7d carry codenames (like 7d_oi); their named form comes from the usage page.
fn quota_from_limits(value: &Value) -> Vec<crate::types::Quota> {
    value["windows"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(family, _)| matches!(family.as_str(), "5h" | "7d"))
        .filter_map(|(family, window)| {
            let used = window["utilization"].as_f64()?;
            if !used.is_finite() {
                return None;
            }
            let reset = window["resets_at"]
                .as_i64()
                .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                .map(|d| d.to_rfc3339());
            Some(crate::types::Quota {
                family: family.clone(),
                remaining: (1.0 - used).clamp(0.0, 1.0),
                reset,
            })
        })
        .collect()
}

fn exceeded_reset(value: &Value) -> Option<i64> {
    value["windows"]
        .as_object()?
        .values()
        .filter(|w| w["utilization"].as_f64().is_some_and(|used| used >= 1.0))
        .filter_map(|w| w["resets_at"].as_i64())
        .max()
}

/// A window whose reset has passed starts over: full and idle until the next request.
fn active_quota(saved: &SavedAccount) -> Vec<crate::types::Quota> {
    let now = chrono::Utc::now().timestamp();
    saved
        .quota
        .iter()
        .map(|q| {
            let ended = q
                .reset
                .as_ref()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .is_some_and(|d| d.timestamp() <= now);
            if ended {
                crate::types::Quota {
                    family: q.family.clone(),
                    remaining: 1.0,
                    reset: None,
                }
            } else {
                q.clone()
            }
        })
        .collect()
}

fn reset_time(q: &crate::types::Quota) -> Option<i64> {
    let reset = q.reset.as_deref()?;
    chrono::DateTime::parse_from_rfc3339(reset).ok().map(|d| d.timestamp())
}

/// The usage page lags behind the chat's own limit signal; inside one window usage only grows, so the fuller reading wins.
fn merge_quota(current: &mut Vec<crate::types::Quota>, incoming: Vec<crate::types::Quota>) {
    for mut q in incoming {
        let same_window = |old: &crate::types::Quota| {
            old.family == q.family
                && matches!((reset_time(old), reset_time(&q)), (Some(a), Some(b)) if (a - b).abs() <= 120)
        };
        if let Some(old) = current.iter().find(|old| same_window(old)) {
            q.remaining = q.remaining.min(old.remaining);
        }
        current.retain(|old| old.family != q.family);
        current.push(q);
    }
}
fn headroom(entry: &Entry) -> f64 {
    active_quota(&entry.store.current.lock().unwrap())
        .iter()
        .map(|q| q.remaining)
        .fold(1.0, f64::min)
}
fn current_status(entry: &Entry) -> AccountStatus {
    if !matches!(
        entry.status,
        AccountStatus::Work | AccountStatus::Limit { .. }
    ) {
        return entry.status.clone();
    }
    let saved = entry.store.current.lock().unwrap();
    if saved
        .limited_until
        .is_some_and(|t| t > chrono::Utc::now().timestamp())
        || active_quota(&saved).iter().any(|q| q.remaining <= 0.0)
    {
        match &entry.status {
            AccountStatus::Limit { message } => AccountStatus::Limit { message: message.clone() },
            _ => AccountStatus::Limit { message: "Claude Chat quota exhausted; waiting for reset".into() },
        }
    } else {
        AccountStatus::Work
    }
}

fn probe_model(models: &[Model]) -> Option<String> {
    models
        .iter()
        .filter(|m| m.id.contains("haiku"))
        .max_by(|a, b| a.id.cmp(&b.id))
        .map(|m| m.id.clone())
}

fn quota_changed(saved: &SavedAccount, incoming: &[crate::types::Quota]) -> bool {
    let before = active_quota(saved);
    incoming.iter().any(|new| {
        before
            .iter()
            .find(|old| old.family == new.family)
            .is_none_or(|old| (old.remaining - new.remaining).abs() > FLAT_DELTA)
    })
}

fn quota_from_usage(value: &Value) -> Vec<crate::types::Quota> {
    [
        ("five_hour", "5h"),
        ("seven_day", "7d"),
        ("seven_day_opus", "7d_opus"),
        ("seven_day_sonnet", "7d_sonnet"),
    ]
    .into_iter()
    .filter_map(|(key, family)| {
        let window = &value[key];
        let used = window["utilization"].as_f64()?;
        if !used.is_finite() {
            return None;
        }
        let reset = window["resets_at"]
            .as_str()
            .filter(|s| chrono::DateTime::parse_from_rfc3339(s).is_ok())
            .map(String::from);
        Some(crate::types::Quota {
            family: family.into(),
            remaining: (1.0 - used / 100.0).clamp(0.0, 1.0),
            reset,
        })
    })
    .chain(scoped_from_usage(value))
    .collect()
}

/// Weekly limits of a single model, like the separate Fable week.
fn scoped_from_usage(value: &Value) -> Vec<crate::types::Quota> {
    value["limits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|l| l["kind"] == "weekly_scoped")
        .filter_map(|l| {
            let name = l["scope"]["model"]["display_name"].as_str()?;
            let used = l["percent_precise"].as_f64().or_else(|| l["percent"].as_f64())?;
            if !used.is_finite() {
                return None;
            }
            let reset = l["resets_at"]
                .as_str()
                .filter(|s| chrono::DateTime::parse_from_rfc3339(s).is_ok())
                .map(String::from);
            Some(crate::types::Quota {
                family: format!("7d {name}"),
                remaining: (1.0 - used / 100.0).clamp(0.0, 1.0),
                reset,
            })
        })
        .collect()
}

/// The usage page lists every model limit, so a model window it no longer shows is gone.
fn drop_missing_scoped(quota: &mut Vec<crate::types::Quota>, usage: &[crate::types::Quota]) {
    quota.retain(|q| matches!(q.family.as_str(), "5h" | "7d") || usage.iter().any(|u| u.family == q.family));
}

#[cfg(feature = "test-support")]
impl Accounts {
    pub fn limited_until(&self, key: &str) -> Option<i64> {
        self.file.credentials(key).unwrap().limited_until
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn add_fixture(accounts: &Accounts, name: &str, remaining: Option<f64>) -> String {
    let saved = SavedAccount {
        generation: crate::accounts_file::new_key(),
        cookies: cookies::import(&format!("sessionKey={name}")).unwrap(),
        organization: "11111111-1111-4111-8111-111111111111".into(),
        quota: remaining
            .map(|r| {
                vec![crate::types::Quota {
                    family: "5h".into(),
                    remaining: r,
                    reset: Some((chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339()),
                }]
            })
            .unwrap_or_default(),
        limited_until: None,
    };
    let key = accounts.file.try_add(saved.clone()).unwrap();
    let mut entry = make_entry(
        &accounts.file,
        accounts.net.clone(),
        key.clone(),
        format!("{name}@example.test"),
        saved,
    );
    entry.models = vec![crate::types::Model {
        id: "fixture".into(),
        name: "Fixture".into(),
        family: "claude".into(),
        efforts: vec![],
        context: 200000,
        output: 0,
        images: true,
        fast: false,
        older: false,
    }];
    entry.status = AccountStatus::Work;
    accounts.entries.lock().unwrap().push(entry);
    key
}

