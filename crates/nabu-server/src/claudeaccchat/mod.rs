mod cookies;
#[cfg(test)]
mod tests;

use crate::{accounts_file::AccountsFile, models::Route};
use cookies::{CookieTransport, StoredCookie};
use nabu_protocol::{Account, AccountStatus, Event, Model, ModelRef, Provider};
use ncore::rt::{BoxFuture, boxed};
use ncore::{GenerateOptions, Transport, core::ir};
use ncore_claudeaccchat::{ClaudeAccChat, Config, CredentialStore, Credentials};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

pub const ID: &str = "claudeaccchat";

#[derive(Clone, Serialize, Deserialize)]
struct SavedAccount {
    #[serde(default)]
    generation: String,
    cookies: Vec<StoredCookie>,
    organization: String,
    #[serde(default)]
    quota: Vec<nabu_protocol::Quota>,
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
}

pub struct Accounts {
    file: Arc<AccountsFile<SavedAccount>>,
    net: Arc<dyn Transport>,
    events: broadcast::Sender<Event>,
    entries: Mutex<Vec<Entry>>,
    checking: tokio::sync::Mutex<()>,
    sessions: Mutex<std::collections::HashMap<String, String>>,
}

impl Accounts {
    pub fn load(
        dir: &Path,
        net: Arc<dyn Transport>,
        events: broadcast::Sender<Event>,
    ) -> Arc<Self> {
        let file: Arc<AccountsFile<SavedAccount>> =
            AccountsFile::load(dir.join("claudeaccchat-accounts.json"), None);
        let entries = file
            .list()
            .into_iter()
            .map(|s| {
                make_entry(
                    &file,
                    net.clone(),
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
        })
    }

    fn changed(&self) {
        let _ = self.events.send(Event::ProviderUpdated {
            provider: ID.into(),
        });
        let _ = self.events.send(Event::ProvidersChanged);
    }

    pub fn list(&self) -> Vec<Account> {
        self.entries
            .lock()
            .unwrap()
            .iter()
            .map(|e| Account {
                email: e.email.clone(),
                id: Some(e.key.clone()),
                tier: None,
                max_credits: None,
                status: if e.checking {
                    AccountStatus::Checking
                } else {
                    current_status(e)
                },
            })
            .collect()
    }

    pub fn quota(&self) -> Vec<nabu_protocol::Quota> {
        let entries = self.entries.lock().unwrap();
        let quotas: Vec<_> = entries
            .iter()
            .filter(|e| {
                matches!(
                    current_status(e),
                    AccountStatus::Work | AccountStatus::Limit { .. }
                )
            })
            .flat_map(|e| active_quota(&e.store.current.lock().unwrap()))
            .collect();
        crate::quota::combine(quotas.iter())
    }

    pub fn quota_partial(&self) -> bool {
        self.entries
            .lock()
            .unwrap()
            .iter()
            .filter(|e| {
                matches!(
                    current_status(e),
                    AccountStatus::Work | AccountStatus::Limit { .. }
                )
            })
            .any(|e| active_quota(&e.store.current.lock().unwrap()).is_empty())
    }

    pub fn limited(&self, key: &str, message: &str) {
        let mut entries = self.entries.lock().unwrap();
        if let Some(entry) = entries.iter_mut().find(|e| e.key == key) {
            let mut saved = entry.store.current.lock().unwrap();
            let reset = active_quota(&saved)
                .iter()
                .filter(|q| q.remaining <= 0.0)
                .filter_map(|q| {
                    q.reset
                        .as_ref()
                        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                        .map(|d| d.timestamp())
                })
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

    pub fn provider(&self) -> Option<Provider> {
        let mut models = Vec::<Model>::new();
        for entry in self.entries.lock().unwrap().iter().filter(|e| {
            matches!(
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
        let cookies = cookies::import(raw)?;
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
            self.net.clone(),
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
        let member = memberships
            .iter()
            .find(|m| m["organization"]["uuid"] == saved.organization)
            .or_else(|| memberships.first())
            .ok_or("Claude account has no organizations")?;
        let organization = member["organization"]["uuid"]
            .as_str()
            .filter(|s| valid_uuid(s))
            .ok_or("Invalid Claude organization")?
            .to_owned();
        let models = if organization == saved.organization {
            catalog(member, &bootstrap)
        } else {
            probe.store.current.lock().unwrap().organization = organization.clone();
            let refreshed = probe.plugin.bootstrap().await.map_err(|e| e.to_string())?;
            let member = refreshed["account"]["memberships"]
                .as_array()
                .and_then(|m| m.iter().find(|m| m["organization"]["uuid"] == organization))
                .ok_or("Claude organization disappeared during import")?;
            catalog(member, &refreshed)
        };
        if models.is_empty() {
            return Err("Claude did not return models for this organization".into());
        }
        let mut current = probe.store.current.lock().unwrap().clone();
        current.organization = organization;
        if let Ok(usage) = probe.plugin.usage().await {
            current.quota = quota_from_usage(&usage);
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
        let mut entry = make_entry(&self.file, self.net.clone(), key.clone(), email, current);
        entry.models = models;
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

    pub async fn check_all(&self) {
        let _guard = self.checking.lock().await;
        let plugins: Vec<_> = self
            .entries
            .lock()
            .unwrap()
            .iter_mut()
            .map(|e| {
                e.checking = true;
                (e.key.clone(), e.plugin.clone())
            })
            .collect();
        self.changed();
        for (key, plugin) in plugins {
            let result = plugin.bootstrap().await;
            let usage = if result.is_ok() {
                plugin.usage().await.ok()
            } else {
                None
            };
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
                    if let Some(usage) = usage {
                        let incoming = quota_from_usage(&usage);
                        if !incoming.is_empty() {
                            let mut current = entry.store.current.lock().unwrap();
                            for q in incoming {
                                current.quota.retain(|old| old.family != q.family);
                                current.quota.push(q);
                            }
                            current.limited_until = None;
                            let updated = current.clone();
                            let _ = self.file.try_update(&key, |saved| {
                                if saved.credentials.generation == updated.generation {
                                    saved.credentials = updated;
                                }
                            });
                        }
                    }
                    let saved = self.file.credentials(&key);
                    let member = value["account"]["memberships"].as_array().and_then(|m| {
                        m.iter().find(|m| {
                            Some(m["organization"]["uuid"].as_str().unwrap_or(""))
                                == saved.as_ref().map(|s| s.organization.as_str())
                        })
                    });
                    entry.models = member.map(|m| catalog(m, &value)).unwrap_or_default();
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
        }
        self.changed();
    }

    pub fn route(
        &self,
        session: &str,
        model: &ModelRef,
        request: &mut ir::Request,
    ) -> Result<Route, String> {
        let entries = self.entries.lock().unwrap();
        let usable = |e: &&Entry| {
            matches!(current_status(e), AccountStatus::Work)
                && e.models.iter().any(|m| m.id == model.model_id)
        };
        let mut sessions = self.sessions.lock().unwrap();
        let previous = sessions
            .get(session)
            .and_then(|key| entries.iter().filter(usable).find(|e| &e.key == key));
        let entry = previous
            .or_else(|| {
                entries
                    .iter()
                    .filter(usable)
                    .max_by(|a, b| headroom(a).total_cmp(&headroom(b)))
            })
            .ok_or("No Claude Chat account with this model has available quota")?;
        sessions.insert(session.into(), entry.key.clone());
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
        request.system.push(ir::Block::text(
            "Tool-use communication rule: invoke available tools directly. Do not announce or narrate internal tool discovery, tool_search, or preparing/loading tools before ordinary file reads, searches, edits, or commands. Avoid empty preambles such as 'First I will load the tools', 'Сначала загружу инструменты для чтения файлов', or 'Найду инструменты для правки файлов'. Internal Claude tool discovery should be silent. This rule does not restrict NabuCode's real dynamic tool loading: you may call the tools tool to load deferred groups and accurately describe that concrete operation when you actually perform it. Keep useful progress updates about the user's task; describe real work rather than internal tool preparation."
        ));
        let mut options = GenerateOptions::default();
        options.cache = Some(ncore::CachePolicy::none());
        options.encode.default_max_tokens = Some(16384);
        options.headers.push(ClaudeAccChat::session(format!(
            "{}:{}",
            session,
            crate::accounts_file::new_key()
        )));
        Ok(Route {
            endpoint: ClaudeAccChat::endpoint().with_plugin(entry.plugin.clone()),
            options,
            account: Some(entry.key.clone()),
        })
    }

    pub async fn finish(&self, route: &Route) {
        let plugin = self
            .entries
            .lock()
            .unwrap()
            .iter()
            .find(|e| Some(&e.key) == route.account.as_ref())
            .map(|e| (e.plugin.clone(), e.store.clone(), e.key.clone()));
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
                    current.quota = quota.clone();
                    let generation = current.generation.clone();
                    let _ = self.file.try_update(&account, |saved| {
                        if saved.credentials.generation == generation {
                            saved.credentials.quota = quota;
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
    let plugin = Arc::new(ClaudeAccChat::with_config(
        store.clone(),
        transport,
        Config {
            replay_history: true,
            ..Config::default()
        },
    ));
    Entry {
        key,
        email,
        plugin,
        store,
        status: AccountStatus::Unchecked,
        checking: false,
        models: Vec::new(),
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

fn quota_from_limits(value: &Value) -> Vec<nabu_protocol::Quota> {
    value["windows"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(family, window)| {
            let used = window["utilization"].as_f64()?;
            if !used.is_finite() {
                return None;
            }
            let reset =
                chrono::DateTime::from_timestamp(window["resets_at"].as_i64()?, 0)?.to_rfc3339();
            Some(nabu_protocol::Quota {
                family: family.clone(),
                remaining: (1.0 - used).clamp(0.0, 1.0),
                reset: Some(reset),
            })
        })
        .collect()
}

fn active_quota(saved: &SavedAccount) -> Vec<nabu_protocol::Quota> {
    saved
        .quota
        .iter()
        .filter(|q| {
            q.reset
                .as_ref()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .is_some_and(|d| d.timestamp() > chrono::Utc::now().timestamp())
        })
        .cloned()
        .collect()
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
        AccountStatus::Limit {
            message: "Claude Chat quota exhausted; waiting for reset".into(),
        }
    } else {
        AccountStatus::Work
    }
}

fn quota_from_usage(value: &Value) -> Vec<nabu_protocol::Quota> {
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
        let reset = window["resets_at"].as_str()?;
        chrono::DateTime::parse_from_rfc3339(reset).ok()?;
        Some(nabu_protocol::Quota {
            family: family.into(),
            remaining: (1.0 - used / 100.0).clamp(0.0, 1.0),
            reset: Some(reset.into()),
        })
    })
    .collect()
}
