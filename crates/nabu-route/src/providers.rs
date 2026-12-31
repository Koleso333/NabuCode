//! The same requests for every built-in provider, whatever way it signs in, and the switch that turns a provider off.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use crate::types::{
    Account, AccountStatus, Credits, Event, ModelKey, ProviderAuth, ProviderEntry, Quota, UsageBar, UsageUnit,
};
use crate::types::{ModelRef, Refusal, RefusedAccount};
use serde::{Deserialize, Serialize};

use crate::{Router, api_keys::ApiKeyAccounts};
use crate::callback::PageColors;

/// Built-in providers in the order they are offered.
pub(crate) const BUILTIN: [(&str, &str, ProviderAuth); 14] = [
    ("claude-account", "Claude", ProviderAuth::Account),
    ("claudeaccchat", "Claude Chat", ProviderAuth::Account),
    ("chatgpt-account", "ChatGPT", ProviderAuth::Account),
    ("zcode-account", "ZCode Account", ProviderAuth::Account),
    ("grok-account", "Grok Account", ProviderAuth::Account),
    ("workbuddy-account", "WorkBuddy Account", ProviderAuth::Account),
    ("deepai-account", "DeepAI Account", ProviderAuth::Account),
    ("antigravity", "Antigravity", ProviderAuth::Account),
    ("aistudio", "AI Studio", ProviderAuth::Account),
    ("agentrouter", "Agent Router", ProviderAuth::Key),
    ("coarena", "CoArena", ProviderAuth::Key),
    ("clauden", "Clauden", ProviderAuth::Key),
    ("gemini", "Gemini API", ProviderAuth::Key),
    ("nvidiabuild", "Nvidia Build", ProviderAuth::Key),
];

#[derive(Clone)]
pub(crate) enum Handle {
    Antigravity(Arc<crate::antigravity::Accounts>),
    Claude(Arc<crate::claude::ClaudeAccounts>),
    ClaudeAccChat(Arc<crate::claudeaccchat::Accounts>),
    ChatGpt(Arc<crate::chatgpt::ChatGptAccounts>),
    ZCode(Arc<crate::zcode::ZCodeAccounts>),
    Grok(Arc<crate::grok::GrokAccounts>),
    AiStudio(Arc<crate::aistudio::Accounts>),
    WorkBuddy(Arc<crate::workbuddy::WorkBuddyAccounts>),
    DeepAi(Arc<crate::deepai::DeepAIAccounts>),
    CoArena(Arc<ApiKeyAccounts>),
    Keys(Arc<ApiKeyAccounts>),
}

impl Handle {
    fn accounts(&self) -> Vec<Account> {
        match self {
            Self::Antigravity(p) => p.list(),
            Self::Claude(p) => p.list(),
            Self::ClaudeAccChat(p) => p.list(),
            Self::ChatGpt(p) => p.list(),
            Self::ZCode(p) => p.list(),
            Self::Grok(p) => p.list(),
            Self::AiStudio(p) => p.list(),
            Self::WorkBuddy(p) => p.list(),
            Self::DeepAi(p) => p.list(),
            Self::CoArena(p) | Self::Keys(p) => p.list(),
        }
    }

    /// Why the working account behind `key` cannot take `model`.
    fn refusal(&self, key: &str, model: &ModelRef) -> Option<Refusal> {
        match self {
            Self::Antigravity(p) => p.refusal(key, model),
            Self::Claude(p) => p.refusal(key, model),
            Self::ClaudeAccChat(p) => p.refusal(key, model),
            Self::ChatGpt(p) => p.refusal(key, model),
            Self::ZCode(p) => p.refusal(key, model),
            Self::Grok(p) => p.refusal(key, model),
            Self::AiStudio(p) => p.refusal(key, model),
            Self::WorkBuddy(p) => p.refusal(key, model),
            Self::DeepAi(p) => p.refusal(key, model),
            Self::CoArena(p) | Self::Keys(p) => p.refusal(key, model),
        }
    }

    fn details(&self) -> Vec<crate::types::AccountDetails> {
        match self {
            Self::Antigravity(p) => p.details(),
            Self::Claude(p) => p.details(),
            Self::ClaudeAccChat(p) => p.details(),
            Self::ChatGpt(p) => p.details(),
            Self::ZCode(p) => p.details(),
            Self::Grok(p) => p.details(),
            Self::AiStudio(p) => p.details(),
            Self::WorkBuddy(p) => p.details(),
            Self::DeepAi(p) => p.details(),
            Self::CoArena(p) | Self::Keys(p) => p.details(),
        }
    }

    fn usage(&self) -> Vec<UsageBar> {
        match self {
            Self::Antigravity(p) => shares(p.quota(), false),
            Self::Claude(p) => shares(p.quota(), false),
            Self::ClaudeAccChat(p) => shares(p.quota(), true),
            Self::ChatGpt(p) => shares(p.quota(), false),
            // Their windows reset on a fixed schedule, used or not
            Self::ZCode(p) => shares(p.quota(), true),
            Self::Grok(p) => shares(p.quota(), true),
            Self::AiStudio(_) => Vec::new(),
            Self::WorkBuddy(p) => credits(p.credits()),
            Self::DeepAi(p) => credits(p.credits()),
            Self::CoArena(p) => {
                let quota = p.coarena_quota();
                let keys = p.clone();
                tokio::spawn(async move { keys.refresh_coarena().await });
                let bar = UsageBar {
                    label: None,
                    unit: UsageUnit::Usd,
                    used: quota.used_usd,
                    total: quota.total_usd,
                    reset: quota.reset.clone(),
                    idle: false,
                    partial: quota.partial,
                };
                quota.reset.map(|_| bar).into_iter().collect()
            }
            Self::Keys(_) => Vec::new(),
        }
    }

    async fn login(&self, language: Option<String>, timezone: Option<String>, colors: Option<PageColors>) -> Result<String, String> {
        match self {
            Self::Antigravity(p) => p.login(colors).await,
            Self::Claude(p) => p.login(),
            Self::ClaudeAccChat(_) => Err("Use cookie import for ClaudeAccChat".into()),
            Self::ChatGpt(p) => p.login(colors).await,
            Self::ZCode(p) => p.login(language.unwrap_or_default(), timezone.unwrap_or_default()).await,
            Self::Grok(p) => p.login(colors).await,
            Self::AiStudio(p) => p.login().await,
            Self::WorkBuddy(p) => p.login().await,
            Self::DeepAi(p) => p.login(colors).await,
            Self::CoArena(_) | Self::Keys(_) => Err("This provider takes API keys, not a sign-in".into()),
        }
    }

    fn cancel_login(&self) {
        match self {
            Self::Antigravity(p) => p.cancel_login(),
            Self::Claude(p) => p.cancel_login(),
            Self::ChatGpt(p) => p.cancel_login(),
            Self::ZCode(p) => p.cancel_login(),
            Self::Grok(p) => p.cancel_login(),
            Self::WorkBuddy(p) => p.cancel_login(),
            Self::DeepAi(p) => p.cancel_login(),
            // AI Studio signs in through its own Chrome window, which the person closes
            Self::AiStudio(_) | Self::ClaudeAccChat(_) | Self::CoArena(_) | Self::Keys(_) => {}
        }
    }

    /// One account, or every one without `email`.
    fn remove(&self, email: Option<&str>, id: Option<&str>) -> Result<(), String> {
        match (self, email) {
            (Self::Antigravity(p), Some(email)) => p.remove(email),
            (Self::Antigravity(p), None) => p.remove_all(),
            (Self::Claude(p), Some(email)) => p.remove(email),
            (Self::Claude(p), None) => p.remove_all(),
            (Self::ChatGpt(p), Some(email)) => p.remove(email),
            (Self::ChatGpt(p), None) => p.remove_all(),
            (Self::ZCode(p), _) => p.remove(email),
            (Self::Grok(p), _) => p.remove(email),
            (Self::AiStudio(p), _) => p.remove(email),
            (Self::WorkBuddy(p), _) => p.remove(email),
            (Self::DeepAi(p), _) => return p.remove(email, id),
            (Self::ClaudeAccChat(p), _) => return p.remove(email, id),
            (Self::CoArena(p) | Self::Keys(p), _) => p.remove(email),
        }
        Ok(())
    }

    /// Turns one account or key off or on: it stays saved but is neither used nor checked while off.
    fn set_enabled(&self, email: &str, id: Option<&str>, enabled: bool) {
        match self {
            Self::Antigravity(p) => p.set_enabled(email, enabled),
            Self::Claude(p) => p.set_enabled(email, enabled),
            Self::ChatGpt(p) => p.set_enabled(email, enabled),
            Self::Grok(p) => p.set_enabled(email, enabled),
            Self::AiStudio(p) => p.set_enabled(email, enabled),
            Self::WorkBuddy(p) => p.set_enabled(email, enabled),
            Self::ZCode(p) => p.set_enabled(email, enabled),
            Self::DeepAi(p) => p.set_enabled(email, id, enabled),
            Self::ClaudeAccChat(p) => p.set_enabled(email, id, enabled),
            Self::CoArena(p) | Self::Keys(p) => p.set_enabled(email, enabled),
        }
    }

    /// Checks every account, as on startup.
    pub async fn check_all(&self) {
        match self {
            // No probe: a request from every account at once looks nothing like a real client.
            Self::Antigravity(p) => p.check_all().await,
            Self::Claude(p) => p.check_all().await,
            Self::ClaudeAccChat(p) => p.check_all().await,
            Self::ChatGpt(p) => p.check_all().await,
            Self::ZCode(p) => p.check_all().await,
            Self::Grok(p) => p.check_all().await,
            Self::AiStudio(p) => p.check_all().await,
            Self::WorkBuddy(p) => p.check_all().await,
            Self::DeepAi(p) => p.check_all().await,
            Self::CoArena(p) | Self::Keys(p) => p.check_all().await,
        }
    }

    /// Checks one account the way the provider checks all of them.
    pub async fn check_account(&self, email: &str, id: Option<&str>) {
        match self {
            Self::Antigravity(p) => p.check_account(email).await,
            Self::Claude(p) => p.check_account(email).await,
            Self::ClaudeAccChat(p) => p.check_account(email, id).await,
            Self::ChatGpt(p) => p.check_account(email).await,
            Self::ZCode(p) => p.check_account(email).await,
            Self::Grok(p) => p.check_account(email).await,
            Self::AiStudio(p) => p.check_account(email).await,
            Self::WorkBuddy(p) => p.check_account(email).await,
            Self::DeepAi(p) => p.check_account(email, id).await,
            Self::CoArena(p) | Self::Keys(p) => p.check_account(email).await,
        }
    }

    /// The check every few minutes: mostly the accounts that hit a limit.
    pub async fn check_periodic(&self) {
        match self {
            Self::Antigravity(p) => p.check_limited().await,
            Self::Claude(p) => p.check_limited().await,
            Self::ClaudeAccChat(p) => p.check_periodic().await,
            Self::ChatGpt(p) => p.check_periodic().await,
            Self::ZCode(p) => p.check_limited().await,
            Self::Grok(p) => p.check_all().await,
            Self::AiStudio(p) => p.check_periodic().await,
            Self::WorkBuddy(p) => p.check_all().await,
            Self::DeepAi(p) => p.check_limited().await,
            Self::CoArena(p) => p.refresh_coarena().await,
            Self::Keys(p) => p.check_limited().await,
        }
    }
}

fn all_failed(accounts: &[Account]) -> bool {
    let mut on = accounts.iter().filter(|account| account.enabled).peekable();
    on.peek().is_some() && on.all(|account| matches!(account.status, AccountStatus::Error { .. }))
}

pub(crate) fn shares(quota: Vec<Quota>, fixed_reset: bool) -> Vec<UsageBar> {
    quota
        .into_iter()
        .map(|q| UsageBar {
            idle: q.remaining >= 1.0 && !fixed_reset,
            label: Some(q.family),
            unit: UsageUnit::Share,
            used: 1.0 - q.remaining,
            total: 1.0,
            reset: q.reset,
            partial: false,
        })
        .collect()
}

pub(crate) fn credits(credits: Option<Credits>) -> Vec<UsageBar> {
    credits
        .map(|c| UsageBar {
            label: None,
            unit: UsageUnit::Credits,
            used: (c.total - c.remaining).max(0.0),
            total: c.total,
            reset: c.reset,
            idle: false,
            partial: false,
        })
        .into_iter()
        .collect()
}

/// Which providers are turned off; kept in `providers.json` of the data folder.
pub struct Switches {
    path: PathBuf,
    file: RwLock<SwitchesFile>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct SwitchesFile {
    disabled: BTreeSet<String>,
    #[serde(default)]
    hidden_models: BTreeSet<ModelKey>,
}

impl Switches {
    pub fn load(data_dir: &Path) -> Arc<Self> {
        let path = data_dir.join("providers.json");
        let file: SwitchesFile =
            std::fs::read(&path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        Arc::new(Self { path, file: RwLock::new(file) })
    }

    pub fn enabled(&self, provider: &str) -> bool {
        !self.file.read().unwrap().disabled.contains(provider)
    }

    fn set(&self, provider: &str, enabled: bool) -> std::io::Result<()> {
        self.change(|file| {
            if enabled {
                file.disabled.remove(provider);
            } else {
                file.disabled.insert(provider.to_owned());
            }
        })
    }

    fn hidden_models(&self) -> Vec<ModelKey> {
        self.file.read().unwrap().hidden_models.iter().cloned().collect()
    }

    fn set_hidden(&self, models: Vec<ModelKey>, hidden: bool) -> std::io::Result<()> {
        self.change(|file| {
            for model in models {
                if hidden {
                    file.hidden_models.insert(model);
                } else {
                    file.hidden_models.remove(&model);
                }
            }
        })
    }

    fn change(&self, edit: impl FnOnce(&mut SwitchesFile)) -> std::io::Result<()> {
        let mut current = self.file.write().unwrap();
        let mut file = current.clone();
        edit(&mut file);
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&file).expect("serializable"))?;
        std::fs::rename(tmp, &self.path)?;
        *current = file;
        Ok(())
    }
}

/// Checks wait while traffic is off; one skipped or cut off then is missed and runs once traffic is back.
#[derive(Clone)]
pub(crate) struct Pause {
    off: tokio::sync::watch::Sender<bool>,
    missed: Arc<std::sync::atomic::AtomicBool>,
}

impl Default for Pause {
    fn default() -> Self {
        Self { off: tokio::sync::watch::channel(false).0, missed: Default::default() }
    }
}

impl Pause {
    pub fn set(&self, off: bool) {
        self.off.send_replace(off);
    }

    pub fn take_missed(&self) -> bool {
        self.missed.swap(false, std::sync::atomic::Ordering::Relaxed)
    }

    /// `missable`: skipping it leaves something unknown, as a periodic check does not.
    pub async fn run<T>(&self, check: impl Future<Output = T>, missable: bool) {
        let miss = || if missable { self.missed.store(true, std::sync::atomic::Ordering::Relaxed) };
        if *self.off.borrow() {
            return miss();
        }
        let mut off = self.off.subscribe();
        tokio::select! {
            _ = check => {}
            _ = off.wait_for(|off| *off) => miss(),
        }
    }
}

/// The built-in providers, for checking them apart from the server.
#[derive(Clone)]
pub(crate) struct Registry {
    handles: Vec<(&'static str, ProviderAuth, Handle)>,
    switches: Arc<Switches>,
    pub pause: Pause,
}

impl Registry {
    /// Checks the providers that are on of these kinds; `periodic` only rechecks the limited ones.
    pub async fn check(&self, auths: &[ProviderAuth], periodic: bool) {
        let handles = auths.iter().flat_map(|auth| self.enabled(*auth));
        let checks = futures_util::future::join_all(handles.map(|handle| async move {
            if periodic { handle.check_periodic().await } else { handle.check_all().await }
        }));
        self.pause.run(checks, !periodic).await;
    }

    pub fn enabled_ids(&self, auth: ProviderAuth) -> Vec<&'static str> {
        self.handles.iter().filter(|(id, kind, _)| *kind == auth && self.switches.enabled(id)).map(|(id, ..)| *id).collect()
    }

    /// The providers that are on, account ones or key ones.
    pub fn enabled(&self, auth: ProviderAuth) -> Vec<Handle> {
        self.handles
            .iter()
            .filter(|(id, kind, _)| *kind == auth && self.switches.enabled(id))
            .map(|(.., handle)| handle.clone())
            .collect()
    }
}

/// The provider a built-in provider's old event is about, and the failed sign-in it reports.
fn event_provider(event: &Event) -> Option<(&'static str, Option<&str>)> {
    Some(match event {
        Event::AntigravityAccounts { .. } | Event::AntigravityQuota { .. } => ("antigravity", None),
        Event::AntigravityLoginFailed { message } => ("antigravity", Some(message)),
        Event::ClaudeAccounts { .. } | Event::ClaudeQuota { .. } => ("claude-account", None),
        Event::ChatGptAccounts { .. } | Event::ChatGptQuota { .. } => ("chatgpt-account", None),
        Event::ChatGptLoginFailed { message } => ("chatgpt-account", Some(message)),
        Event::GrokAccounts { .. } | Event::GrokQuota { .. } => ("grok-account", None),
        Event::GrokLoginFailed { message } => ("grok-account", Some(message)),
        Event::ZCodeAccounts { .. } | Event::ZCodeQuota { .. } => ("zcode-account", None),
        Event::ZCodeLoginFailed { message } => ("zcode-account", Some(message)),
        Event::WorkBuddyAccounts { .. } | Event::WorkBuddyCredits { .. } => ("workbuddy-account", None),
        Event::WorkBuddyLoginFailed { message } => ("workbuddy-account", Some(message)),
        Event::DeepAiAccounts { .. } | Event::DeepAiCredits { .. } => ("deepai-account", None),
        Event::DeepAiLoginFailed { message } => ("deepai-account", Some(message)),
        Event::AgentRouterAccounts { .. } => ("agentrouter", None),
        Event::CoArenaAccounts { .. } | Event::CoArenaQuota { .. } => ("coarena", None),
        Event::ClaudenAccounts { .. } => ("clauden", None),
        Event::GeminiAccounts { .. } => ("gemini", None),
        Event::NvidiaBuildAccounts { .. } => ("nvidiabuild", None),
        _ => return None,
    })
}

impl crate::Models {
    pub(crate) fn handle_of(&self, provider: &str) -> Option<Handle> {
        Some(match provider {
            "antigravity" => Handle::Antigravity(self.antigravity.clone()),
            "claude-account" => Handle::Claude(self.claude.clone()),
            "claudeaccchat" => Handle::ClaudeAccChat(self.claudeaccchat.clone()),
            "chatgpt-account" => Handle::ChatGpt(self.chatgpt.clone()),
            "zcode-account" => Handle::ZCode(self.zcode.clone()),
            "grok-account" => Handle::Grok(self.grok.clone()),
            "aistudio" => Handle::AiStudio(self.aistudio.clone()),
            "workbuddy-account" => Handle::WorkBuddy(self.workbuddy.clone()),
            "deepai-account" => Handle::DeepAi(self.deepai.clone()),
            "coarena" => Handle::CoArena(self.coarena.clone()),
            "agentrouter" => Handle::Keys(self.agentrouter.clone()),
            "clauden" => Handle::Keys(self.clauden.clone()),
            "gemini" => Handle::Keys(self.gemini.clone()),
            "nvidiabuild" => Handle::Keys(self.nvidia_build.clone()),
            _ => return None,
        })
    }

    /// How the person knows the account behind `key`: its email or the end of its key.
    pub fn account_name(&self, provider: &str, key: &str) -> Option<String> {
        let name = match self.handle_of(provider) {
            Some(handle) => handle.details().into_iter().find(|row| row.key == key)?.account.email,
            None => self.custom.get(provider).ok()?.keys.into_iter().find(|row| row.id == key)?.hint,
        };
        (!name.is_empty()).then_some(name)
    }

    /// Why each account of the provider refuses `model`; empty when one of them could take it.
    pub fn refusals(&self, model: &ModelRef) -> Vec<RefusedAccount> {
        let Some(handle) = self.handle_of(&model.provider_id) else {
            return Vec::new();
        };
        let refusal = |row: crate::types::AccountDetails| {
            let why = if row.account.enabled {
                // The refusal of this very model says more than the limit of the whole account
                match (Refusal::of_status(&row.account.status), handle.refusal(&row.key, model)) {
                    (Some(Refusal::Limit { .. }), Some(own @ Refusal::Limit { .. })) => own,
                    (status, own) => status.or(own)?,
                }
            } else {
                Refusal::Disabled
            };
            Some(RefusedAccount { name: row.account.email, why })
        };
        handle.details().into_iter().map(refusal).collect::<Option<_>>().unwrap_or_default()
    }
}

impl Router {
    pub(crate) fn handle_of(&self, provider: &str) -> Option<Handle> {
        self.models.handle_of(provider)
    }

    fn known(&self, provider: &str) -> Result<Handle, String> {
        self.handle_of(provider).ok_or_else(|| format!("Unknown provider: {provider}"))
    }

    pub fn prefer_free(&self, provider: &str) -> Result<bool, String> {
        match self.known(provider)? {
            Handle::Antigravity(p) => Ok(p.prefer_free()),
            Handle::ChatGpt(p) => Ok(p.prefer_free()),
            Handle::AiStudio(p) => Ok(p.prefer_free()),
            Handle::ClaudeAccChat(p) => Ok(p.prefer_free()),
            _ => Err(format!("{provider} has no Free priority")),
        }
    }

    pub fn set_prefer_free(&self, provider: &str, enabled: bool) -> Result<(), String> {
        let saved = match self.known(provider)? {
            Handle::Antigravity(p) => p.set_prefer_free(enabled),
            Handle::ChatGpt(p) => p.set_prefer_free(enabled),
            Handle::AiStudio(p) => p.set_prefer_free(enabled),
            Handle::ClaudeAccChat(p) => p.set_prefer_free(enabled),
            _ => return Err(format!("{provider} has no Free priority")),
        };
        saved.map_err(|error| error.to_string())
    }

    pub(crate) fn registry(&self) -> Registry {
        let handles = BUILTIN.iter().filter_map(|(id, _, auth)| Some((*id, *auth, self.handle_of(id)?))).collect();
        Registry { handles, switches: self.models.switches.clone(), pause: self.pause.clone() }
    }

    pub fn catalog(&self) -> Vec<ProviderEntry> {
        let builtin = BUILTIN.iter().map(|(id, name, auth)| {
            let accounts = self.handle_of(id).map(|handle| handle.accounts()).unwrap_or_default();
            ProviderEntry {
                id: (*id).into(),
                name: (*name).into(),
                auth: *auth,
                accounts: accounts.len(),
                enabled: self.models.switches.enabled(id),
                failed: all_failed(&accounts),
                loading: self.models.loading.borrow().contains(id),
            }
        });
        let custom = self.models.custom.catalog().into_iter().map(|provider| ProviderEntry {
            enabled: self.models.switches.enabled(&provider.id),
            failed: self.models.custom.failed(&provider.id),
            id: provider.id,
            name: provider.name,
            auth: ProviderAuth::Custom,
            accounts: 1,
            loading: false,
        });
        builtin.chain(custom).collect()
    }

    pub fn set_enabled(&self, provider: &str, enabled: bool) -> Result<(), String> {
        self.models.switches.set(provider, enabled).map_err(|e| e.to_string())?;
        if enabled {
            self.check_on_enable(provider)?;
        } else {
            self.stop_first_check(provider);
        }
        let _ = self.events.send(Event::ProvidersChanged);
        let _ = self.events.send(Event::ProviderUpdated { provider: provider.to_owned() });
        Ok(())
    }

    pub fn hidden_models(&self) -> Vec<ModelKey> {
        self.models.switches.hidden_models()
    }

    pub fn set_models_hidden(&self, models: Vec<ModelKey>, hidden: bool) -> Result<(), String> {
        self.models.switches.set_hidden(models, hidden).map_err(|e| e.to_string())?;
        let _ = self.events.send(Event::ProvidersChanged);
        Ok(())
    }

    /// A provider turned on with no account checked yet loads like on startup, until its check ends.
    fn check_on_enable(&self, provider: &str) -> Result<(), String> {
        let Some((id, handle)) = BUILTIN.iter().find(|(id, ..)| *id == provider).and_then(|(id, ..)| Some((*id, self.handle_of(id)?)))
        else {
            return self.check_all(provider);
        };
        let accounts = handle.accounts();
        if accounts.is_empty() || !accounts.iter().all(|a| matches!(a.status, AccountStatus::Unchecked | AccountStatus::Checking)) {
            return self.check_all(provider);
        }
        drop(self.first_check(id, handle));
        Ok(())
    }

    /// The first check after startup; each provider runs apart, so turning one off stops just its check.
    pub(crate) async fn check_first(&self, auth: ProviderAuth) {
        let checks: Vec<_> = BUILTIN
            .iter()
            .filter(|(id, _, kind)| *kind == auth && self.models.switches.enabled(id))
            .filter_map(|(id, ..)| Some(self.first_check(id, self.handle_of(id)?)))
            .collect();
        futures_util::future::join_all(checks).await;
    }

    /// The provider loads until this check ends or is stopped.
    fn first_check(&self, id: &'static str, handle: Handle) -> tokio::task::JoinHandle<()> {
        self.models.loading.send_modify(|ids| { ids.insert(id); });
        let (models, events, pause) = (self.models.clone(), self.events.clone(), self.pause.clone());
        let task = tokio::spawn(async move {
            pause.run(handle.check_all(), true).await;
            models.first_checks.lock().unwrap().remove(id);
            if models.loading.send_if_modified(|ids| ids.remove(id)) {
                let _ = events.send(Event::ProviderUpdated { provider: id.into() });
            }
        });
        self.models.first_checks.lock().unwrap().insert(id, task.abort_handle());
        task
    }

    /// Turning a provider off stops the check its turning on started.
    fn stop_first_check(&self, provider: &str) {
        let Some(task) = self.models.first_checks.lock().unwrap().remove(provider) else { return };
        task.abort();
        self.models.loading.send_if_modified(|ids| ids.remove(provider));
    }

    pub fn check_account(&self, provider: &str, email: &str, id: Option<&str>) -> Result<(), String> {
        let handle = self.known(provider)?;
        let (email, id, pause) = (email.to_owned(), id.map(str::to_owned), self.pause.clone());
        tokio::spawn(async move { pause.run(handle.check_account(&email, id.as_deref()), true).await });
        Ok(())
    }

    pub fn account_details(&self, provider: &str) -> Result<Vec<crate::types::AccountDetails>, String> {
        let mut details = self.known(provider)?.details();
        details.iter_mut().for_each(|row| self.settle(provider, &mut row.account));
        Ok(details)
    }

    pub fn accounts(&self, provider: &str) -> Result<Vec<Account>, String> {
        let mut accounts = self.known(provider)?.accounts();
        accounts.iter_mut().for_each(|account| self.settle(provider, account));
        Ok(accounts)
    }

    /// A check stopped by turning the provider off leaves its accounts unchecked, not checking forever.
    fn settle(&self, provider: &str, account: &mut Account) {
        if matches!(account.status, AccountStatus::Checking) && !self.models.switches.enabled(provider) {
            account.status = AccountStatus::Unchecked;
        }
    }

    pub fn usage(&self, provider: &str) -> Result<Vec<UsageBar>, String> {
        Ok(self.known(provider)?.usage())
    }

    pub async fn login(
        &self,
        provider: &str,
        language: Option<String>,
        timezone: Option<String>,
        colors: Option<PageColors>,
    ) -> Result<String, String> {
        self.known(provider)?.login(language, timezone, colors).await
    }

    pub fn cancel_login(&self, provider: &str) -> Result<(), String> {
        self.known(provider)?.cancel_login();
        Ok(())
    }

    pub async fn finish_login(&self, provider: &str, code: &str) -> Result<(), String> {
        match self.known(provider)? {
            Handle::Claude(claude) => claude.finish_login(code).await?,
            _ => return Err(format!("{provider} signs in without a code")),
        }
        Ok(())
    }

    pub fn add_keys(&self, provider: &str, keys: Vec<String>) -> Result<(), String> {
        let (Handle::CoArena(accounts) | Handle::Keys(accounts)) = self.known(provider)? else {
            return Err(format!("{provider} signs in with an account, not API keys"));
        };
        let added = accounts.add(keys)?;
        tokio::spawn(async move { accounts.check_added(added).await });
        Ok(())
    }

    pub fn remove(&self, provider: &str, email: Option<&str>, id: Option<&str>) -> Result<(), String> {
        self.known(provider)?.remove(email, id)?;
        Ok(())
    }

    pub fn set_account_enabled(
        &self,
        provider: &str,
        email: &str,
        id: Option<&str>,
        enabled: bool,
    ) -> Result<(), String> {
        self.known(provider)?.set_enabled(email, id, enabled);
        let _ = self.events.send(Event::ProviderUpdated { provider: provider.to_owned() });
        Ok(())
    }

    pub fn check_all(&self, provider: &str) -> Result<(), String> {
        // Custom providers are never checked
        if let Some(handle) = self.handle_of(provider) {
            let pause = self.pause.clone();
            tokio::spawn(async move { pause.run(handle.check_all(), true).await });
        }
        Ok(())
    }

    /// Repeats the built-in providers' own events as `ProviderUpdated` and `ProviderLoginFailed`.
    pub(crate) fn forward_provider_events(&self) {
        let mut events = self.events.subscribe();
        let sender = self.events.clone();
        tokio::spawn(async move {
            loop {
                let event = match events.recv().await {
                    Ok(event) => event,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => return,
                };
                let Some((provider, failure)) = event_provider(&event) else { continue };
                let _ = sender.send(match failure {
                    Some(message) => Event::ProviderLoginFailed { provider: provider.into(), message: message.into() },
                    None => Event::ProviderUpdated { provider: provider.into() },
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("nabu-switches-{}", std::process::id()));
        let switches = Switches::load(&dir);
        assert!(switches.enabled("grok-account"));
        switches.set("grok-account", false).unwrap();
        assert!(!Switches::load(&dir).enabled("grok-account"));
        switches.set("grok-account", true).unwrap();
        assert!(Switches::load(&dir).enabled("grok-account"));
        let model = ModelKey { provider_id: "grok-account".into(), model_id: "grok-5".into() };
        switches.set_hidden(vec![model.clone()], true).unwrap();
        assert_eq!(Switches::load(&dir).hidden_models(), vec![model.clone()]);
        switches.set_hidden(vec![model], false).unwrap();
        assert!(Switches::load(&dir).hidden_models().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn quotas_credits_and_money_become_the_same_bars() {
        let quota = |remaining| Quota { family: "5h".into(), remaining, reset: Some("2026-11-23T00:00:00Z".into()) };
        let [fresh] = shares(vec![quota(1.0)], false).try_into().unwrap();
        assert!(fresh.idle && fresh.used == 0.0 && fresh.label.as_deref() == Some("5h"));
        let [scheduled] = shares(vec![quota(1.0)], true).try_into().unwrap();
        assert!(!scheduled.idle);
        let [half] = shares(vec![quota(0.25)], false).try_into().unwrap();
        assert_eq!((half.used, half.total, half.unit), (0.75, 1.0, UsageUnit::Share));

        let [balance] = credits(Some(Credits { remaining: 30.0, total: 100.0, reset: None })).try_into().unwrap();
        assert_eq!((balance.used, balance.total, balance.unit), (70.0, 100.0, UsageUnit::Credits));
        assert!(credits(None).is_empty());
    }

    #[tokio::test]
    async fn paused_checks_are_missed_only_when_they_matter() {
        let pause = Pause::default();
        pause.set(true);
        pause.run(async {}, false).await;
        assert!(!pause.take_missed());
        pause.run(async { panic!("ran while traffic is off") }, true).await;
        assert!(pause.take_missed());
        pause.set(false);
        let cut = pause.clone();
        pause.run(async move { cut.set(true); std::future::pending::<()>().await }, true).await;
        assert!(pause.take_missed());
    }
}
