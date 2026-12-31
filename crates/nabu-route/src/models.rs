use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::types::{Model, ModelRef, Provider};
use ncore::core::{ErrorKind, ProviderError, ir};
use ncore::{Core, Endpoint, GenerateOptions};

use crate::antigravity::Accounts;
use crate::chatgpt::ChatGptAccounts;
use crate::claude::ClaudeAccounts;

/// Where requests for each provider go.
pub struct Models {
    pub(crate) network: crate::network::Network,
    pub(crate) extra: Option<Provider>,
    pub(crate) core: Core,
    pub(crate) antigravity: Arc<Accounts>,
    pub(crate) claude: Arc<ClaudeAccounts>,
    pub(crate) claudeaccchat: Arc<crate::claudeaccchat::Accounts>,
    pub(crate) chatgpt: Arc<ChatGptAccounts>,
    pub(crate) zcode: Arc<crate::zcode::ZCodeAccounts>,
    pub(crate) grok: Arc<crate::grok::GrokAccounts>,
    pub(crate) aistudio: Arc<crate::aistudio::Accounts>,
    pub(crate) workbuddy: Arc<crate::workbuddy::WorkBuddyAccounts>,
    pub(crate) deepai: Arc<crate::deepai::DeepAIAccounts>,
    pub(crate) agentrouter: Arc<crate::api_keys::ApiKeyAccounts>,
    pub(crate) coarena: Arc<crate::api_keys::ApiKeyAccounts>,
    pub(crate) clauden: Arc<crate::api_keys::ApiKeyAccounts>,
    pub(crate) gemini: Arc<crate::api_keys::ApiKeyAccounts>,
    pub(crate) nvidia_build: Arc<crate::api_keys::ApiKeyAccounts>,
    pub(crate) custom: crate::custom_providers::CustomProviders,
    pub(crate) switches: Arc<crate::providers::Switches>,
    /// When each provider's quota was last asked for.
    pub(crate) quota_asked: Mutex<HashMap<String, Instant>>,
    /// Providers whose first check after startup has not finished.
    pub(crate) loading: tokio::sync::watch::Sender<HashSet<&'static str>>,
    /// Checks started by turning a provider on; turning it off stops them.
    pub(crate) first_checks: Mutex<HashMap<&'static str, tokio::task::AbortHandle>>,
}

/// How one request is sent.
pub struct Route {
    pub(crate) endpoint: Endpoint,
    pub(crate) options: GenerateOptions,
    /// The account chosen among several, when the provider has a choice.
    pub account: Option<String>,
    /// Goes through the proxy assigned to the provider and account.
    pub(crate) core: Option<Core>,
}

impl Models {
    /// The endpoint for `model` in `session`; also applies what its provider needs to `request`.
    pub fn route(
        &self,
        session: &str,
        model: &ModelRef,
        request: &mut ir::Request,
    ) -> Result<Route, String> {
        self.route_sized(session, model, request, 0)
    }

    /// `route` for a chat of `size` tokens, which may decide the account.
    pub fn check_enabled(&self, model: &ModelRef) -> Result<(), String> {
        if self.switches.enabled(&model.provider_id) {
            Ok(())
        } else {
            Err(format!("Provider {} is disabled", model.provider_id))
        }
    }

    /// Waits while the provider's first check has not reached `model` yet: a request before that finds no account.
    pub async fn wait_checked(&self, model: &ModelRef) {
        let mut loading = self.loading.subscribe();
        while loading.borrow_and_update().contains(model.provider_id.as_str()) && self.limits(model).is_none() {
            // An account checked before the others is noticed by the timer
            let _ = tokio::time::timeout(Duration::from_millis(250), loading.changed()).await;
        }
    }

    pub fn route_sized(
        &self,
        session: &str,
        model: &ModelRef,
        request: &mut ir::Request,
        size: u64,
    ) -> Result<Route, String> {
        self.check_enabled(model)?;
        let mut route = self.provider_route(session, model, request, size)?;
        route.core = self.network.core(&model.provider_id, route.account.as_deref().unwrap_or_default());
        Ok(route)
    }

    fn provider_route(&self, session: &str, model: &ModelRef, request: &mut ir::Request, size: u64) -> Result<Route, String> {
        match model.provider_id.as_str() {
            "antigravity" => {
                let endpoint = self
                    .antigravity
                    .endpoint()
                    .ok_or("No working Antigravity account")?;
                Ok(Route {
                    core: None,
                    endpoint,
                    options: GenerateOptions::default(),
                    account: None,
                })
            }
            "claude-account" => self.claude.route(session, model, request),
            "claudeaccchat" => self.claudeaccchat.route(session, model, request, size),
            "chatgpt-account" => self.chatgpt.route(session, model, request),
            "zcode-account" => self.zcode.route(session, model, request),
            "grok-account" => self.grok.route(session, model),
            crate::aistudio::ID => self.aistudio.route(model),
            "workbuddy-account" => self.workbuddy.route(session, model, request),
            "deepai-account" => self.deepai.route(session, model, request),
            "agentrouter" => self.agentrouter.route(session, model, request),
            "coarena" => self.coarena.route(session, model, request),
            "clauden" => self.clauden.route(session, model, request),
            "gemini" => self.gemini.route(session, model, request),
            "nvidiabuild" => self.nvidia_build.route(session, model, request),
            _ => self.custom.route(session, model),
        }
    }

    /// Connected providers, in the order the UI lists them.
    pub fn providers(&self) -> Vec<Provider> {
        self.builtin().into_iter().chain(self.custom.catalog()).filter(|provider| self.switches.enabled(&provider.id)).collect()
    }

    /// Models of the built-in providers, switched on or not; they fill limits custom providers don't tell.
    pub fn known(&self) -> Vec<Model> {
        self.builtin().into_iter().flat_map(|provider| provider.models).collect()
    }

    fn builtin(&self) -> Vec<Provider> {
        [
            self.claude.provider(),
            self.claudeaccchat.provider(),
            self.chatgpt.provider(),
            self.zcode.provider(),
            self.workbuddy.provider(),
            self.deepai.provider(),
            self.grok.provider(),
            self.aistudio.provider(),
            self.antigravity.provider(),
            self.agentrouter.provider(),
            self.coarena.provider(),
            self.clauden.provider(),
            self.gemini.provider(),
            self.nvidia_build.provider(),
            self.extra.clone(),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Stateless API calls only need account affinity during their own retries.
    pub fn forget_session(&self, provider: &str, session: &str) {
        match provider {
            "chatgpt-account" => self.chatgpt.forget_session(session),
            "claude-account" => self.claude.forget_session(session),
            "claudeaccchat" => self.claudeaccchat.forget_session(session),
            "zcode-account" => self.zcode.forget_session(session),
            "workbuddy-account" => self.workbuddy.forget_session(session),
            "deepai-account" => self.deepai.forget_session(session),
            "agentrouter" => self.agentrouter.forget_session(session),
            "nvidiabuild" => self.nvidia_build.forget_session(session),
            "gemini" => self.gemini.forget_session(session),
            "clauden" => self.clauden.forget_session(session),
            "coarena" => self.coarena.forget_session(session),
            _ => self.custom.forget_session(provider, session),
        }
    }

    pub async fn finish_route(&self, model: &ModelRef, route: &Route) {
        if model.provider_id == crate::claudeaccchat::ID { self.claudeaccchat.finish(route).await; }
    }

    pub fn limits(&self, model: &ModelRef) -> Option<(u64, u64)> {
        let provider = self
            .providers()
            .into_iter()
            .find(|p| p.id == model.provider_id)?;
        let model = provider
            .models
            .into_iter()
            .find(|m| m.id == model.model_id)?;
        Some((model.context, model.output))
    }

    /// `limits` as the session sees them: a provider's account may give it a smaller window.
    pub fn session_limits(&self, session: &str, model: &ModelRef) -> Option<(u64, u64)> {
        let (context, output) = self.limits(model)?;
        let own = (model.provider_id == crate::claudeaccchat::ID)
            .then(|| self.claudeaccchat.context(session, &model.model_id))
            .flatten();
        Some((own.unwrap_or(context), output))
    }

    /// Whether the turn should continue on another account than `account`.
    pub fn outranked(&self, session: &str, model: &ModelRef, size: u64, account: &str) -> bool {
        model.provider_id == crate::claudeaccchat::ID
            && self.claudeaccchat.outranked(session, &model.model_id, size, account)
    }

    /// Whether `model` reads images; one the providers no longer list is taken to.
    pub fn takes_images(&self, model: &ModelRef) -> bool {
        self.providers()
            .into_iter()
            .find(|p| p.id == model.provider_id)
            .and_then(|p| p.models.into_iter().find(|m| m.id == model.model_id))
            .is_none_or(|m| m.images)
    }

    /// Display name of `model`, or its id when the provider no longer lists it.
    pub fn name(&self, model: &ModelRef) -> String {
        self.providers()
            .into_iter()
            .find(|p| p.id == model.provider_id)
            .and_then(|p| p.models.into_iter().find(|m| m.id == model.model_id))
            .map_or_else(|| model.model_id.clone(), |m| m.name)
    }

    /// The route's account answered that it is out of quota.
    pub(crate) fn limited(&self, model: &ModelRef, account: &str, error: &mut ProviderError) -> bool {
        let message = &error.message;
        match model.provider_id.as_str() {
            "deepai-account" => return self.deepai.limited(account, &model.model_id, error),
            "agentrouter" => return self.agentrouter.limited(account, error),
            "gemini" => return self.gemini.gemini_refused(account, &model.model_id, error),
            "claudeaccchat" => return self.claudeaccchat.handle_error(account, error),
            crate::aistudio::ID => return self.aistudio.limited(account, &model.model_id, error),
            _ if error.kind != ErrorKind::RateLimited => return false,
            "claude-account" => self.claude.limited(account, message),
            "chatgpt-account" => self.chatgpt.limited(account, message),
            "coarena" => return self.coarena.limited(account, error),
            "clauden" => return self.clauden.limited(account, error),
            "nvidiabuild" => return self.nvidia_build.limited(account, error),
            "zcode-account" => return self.zcode.limited(account, &model.model_id, message),
            "grok-account" => return self.grok.limited(account, message),
            "workbuddy-account" => {
                return self.workbuddy.limited(account, &model.model_id, message);
            }
            _ => {}
        }
        true
    }

    /// Reads the provider's quota again in the background, unless it was asked for less than `gap` ago.
    pub fn refresh_quota(&self, provider: &str, gap: Duration) {
        {
            let mut asked = self.quota_asked.lock().unwrap();
            if asked.get(provider).is_some_and(|at| at.elapsed() < gap) {
                return;
            }
            asked.insert(provider.to_owned(), Instant::now());
        }
        match provider {
            "claude-account" => {
                let accounts = self.claude.clone();
                tokio::spawn(async move { accounts.refresh_quota().await });
            }
            "chatgpt-account" => {
                let accounts = self.chatgpt.clone();
                tokio::spawn(async move { accounts.refresh_quota().await });
            }
            "zcode-account" => {
                let accounts = self.zcode.clone();
                tokio::spawn(async move { accounts.refresh_quota().await });
            }
            "grok-account" => {
                let accounts = self.grok.clone();
                tokio::spawn(async move { accounts.refresh_quota().await });
            }
            "workbuddy-account" => {
                let accounts = self.workbuddy.clone();
                tokio::spawn(async move { accounts.refresh_credits().await });
            }
            "deepai-account" => {
                let accounts = self.deepai.clone();
                tokio::spawn(async move { accounts.refresh_credits().await });
            }
            "antigravity" => {
                let accounts = self.antigravity.clone();
                tokio::spawn(async move { accounts.refresh_quota().await });
            }
            _ => {}
        }
    }
}

/// Claude, GPT, Gemini, then other families; strongest lines and newer versions first.
pub fn strongest_first(a: &Model, b: &Model) -> std::cmp::Ordering {
    let a_rank = rank(a);
    let b_rank = rank(b);
    a_rank
        .0
        .cmp(&b_rank.0)
        .then_with(|| {
            if a_rank.0 == 3 {
                a.family.cmp(&b.family)
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .then_with(|| a_rank.cmp(&b_rank))
        .then_with(|| a.name.cmp(&b.name))
}

/// Sorts strongest first and marks every model but the newest of its tier as older.
pub fn sort_and_mark_older(models: &mut [Model]) {
    models.sort_by(strongest_first);
    mark_older(models);
}

pub(crate) fn model_line(model: &Model) -> String {
    model
        .name
        .rsplit(['-', ' '])
        .next()
        .unwrap_or("")
        .to_lowercase()
}

pub(crate) fn mark_older(models: &mut [Model]) {
    for i in 0..models.len() {
        let (newer, rest) = models.split_at_mut(i);
        let tier = |m: &Model| {
            let (family, lite, tier, _, gemini) = rank(m);
            let line = if m.family == "gpt" {
                model_line(m)
            } else {
                m.family.clone()
            };
            (family, lite, tier, gemini, line)
        };
        rest[0].older = newer.iter().any(|m| tier(m) == tier(&rest[0]));
    }
}

fn rank(model: &Model) -> (u8, bool, u8, std::cmp::Reverse<Vec<u32>>, u8) {
    let words: Vec<String> = model
        .name
        .split([' ', '-'])
        .map(str::to_lowercase)
        .collect();
    let has = |w: &str| words.iter().any(|x| x == w);
    let family = match model.family.as_str() {
        "claude" => 0,
        "gpt" => 1,
        "gemini" => 2,
        _ => 3,
    };
    let claude_tier = ["fable", "opus", "sonnet", "haiku"]
        .iter()
        .position(|t| has(t))
        .unwrap_or(4) as u8;
    let version: Vec<u32> = words
        .iter()
        .skip_while(|w| !w.starts_with(|c: char| c.is_ascii_digit()))
        .take_while(|w| w.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .flat_map(|v| v.split('.').filter_map(|n| n.parse().ok()))
        .collect();
    let gemini_lines = ["pro", "carbon", "neon", "hydrogen", "flash"];
    let gemini_tier = gemini_lines.iter().position(|t| has(t)).unwrap_or(gemini_lines.len()) as u8;
    let tier = match model.family.as_str() {
        "claude" => claude_tier,
        "gpt" => u8::from(model_line(model) != "astra"),
        _ => 0,
    };
    (
        family,
        has("lite"),
        tier,
        std::cmp::Reverse(version),
        gemini_tier,
    )
}

pub(crate) fn openai_model(info: &serde_json::Value) -> Option<Model> {
    let id = info["slug"].as_str().or_else(|| info["id"].as_str())?;
    let images = info["input_modalities"]
        .as_array()
        .is_none_or(|m| m.iter().any(|v| v == "image"));
    let shown = info["display_name"].as_str().or_else(|| info["name"].as_str());
    // Ready names are kept, except GPT ones that come as `GPT-6-Luna`.
    let name = match shown {
        Some(name) if !name.to_lowercase().starts_with("gpt-") => name.to_owned(),
        _ => pretty_name(shown.unwrap_or(id)),
    };
    Some(Model {
        id: id.to_owned(),
        name,
        family: "gpt".into(),
        efforts: info["supported_reasoning_levels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|level| level["effort"].as_str().map(str::to_owned))
            .collect(),
        context: info["context_window"].as_u64().unwrap_or(0),
        output: 0,
        images,
        fast: info["service_tiers"]
            .as_array()
            .is_some_and(|tiers| tiers.iter().any(|t| t["id"] == "priority")),
        older: false,
    })
}

/// Readable name from a raw id or provider name: `z-ai/glm-5.3-flash` → `GLM 5.3 Flash`.
pub(crate) fn pretty_name(raw: &str) -> String {
    let name = raw.rsplit('/').next().unwrap_or(raw);
    name.split(['-', '_', ' '])
        .filter(|word| !word.is_empty())
        .map(pretty_word)
        .collect::<Vec<_>>()
        .join(" ")
}

fn pretty_word(word: &str) -> String {
    let lower = word.to_lowercase();
    match lower.as_str() {
        "gpt" | "glm" | "oss" | "it" | "vl" | "xs" => lower.to_uppercase(),
        "deepseek" => "DeepSeek".into(),
        "minimax" => "MiniMax".into(),
        _ if is_size(&lower) => lower.to_uppercase(),
        _ if word.chars().any(char::is_uppercase) => word.into(),
        _ => {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
        }
    }
}

/// Parameter counts like `4b`, `120b`, `a55b`.
fn is_size(word: &str) -> bool {
    let digits = word.strip_prefix('a').unwrap_or(word);
    digits.strip_suffix(['b', 'm', 't']).is_some_and(|n| {
        n.starts_with(|c: char| c.is_ascii_digit()) && n.chars().all(|c| c.is_ascii_digit() || c == '.')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claude(name: &str) -> Model {
        Model {
            id: name.to_lowercase().replace([' ', '.'], "-"),
            name: name.into(),
            family: "claude".into(),
            efforts: Vec::new(),
            context: 0,
            output: 0,
            images: true,
            fast: false,
            older: false,
        }
    }

    #[test]
    fn only_the_newest_of_a_tier_is_current() {
        let mut models: Vec<Model> = [
            "Claude Opus 4.8",
            "Claude Haiku 4.5",
            "Claude Fable 5.1",
            "Claude Opus 5.5",
            "Claude Fable 5",
        ]
        .map(claude)
        .into();
        sort_and_mark_older(&mut models);
        let listed: Vec<_> = models.iter().map(|m| (m.name.as_str(), m.older)).collect();
        assert_eq!(
            listed,
            [
                ("Claude Fable 5.1", false),
                ("Claude Fable 5", true),
                ("Claude Opus 5.5", false),
                ("Claude Opus 4.8", true),
                ("Claude Haiku 4.5", false),
            ]
        );
    }

    #[test]
    fn raw_names_become_readable() {
        let names = [
            ("google/gemma-3-4b-it", "Gemma 3 4B IT"),
            ("z-ai/glm-5.3-flash", "GLM 5.3 Flash"),
            ("moonshotai/kimi-k3.1-pro", "Kimi K3.1 Pro"),
            ("poolside/laguna-xs-2.1", "Laguna XS 2.1"),
            ("minimaxai/minimax-m3.1-flash", "MiniMax M3.1 Flash"),
            ("nvidia/nemotron-3-ultra-550b-a55b", "Nemotron 3 Ultra 550B A55B"),
            ("Deepseek-V4.1-Flash", "DeepSeek V4.1 Flash"),
            ("GLM-5.4", "GLM 5.4"),
            ("Hy4 flash", "Hy4 Flash"),
            ("gpt-6.1-sol", "GPT 6.1 Sol"),
            ("GPT-6-Luna", "GPT 6 Luna"),
            ("gpt-oss-120b", "GPT OSS 120B"),
        ];
        for (raw, shown) in names {
            assert_eq!(pretty_name(raw), shown);
        }
    }
}
