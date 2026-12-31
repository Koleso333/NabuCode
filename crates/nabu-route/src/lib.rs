mod accounts_file;
pub mod transfer;
mod aistudio;
mod antigravity;
mod api_keys;
mod callback;
mod chatgpt;
mod claude;
mod claudeaccchat;
mod custom_providers;
mod deepai;
mod grok;
mod models;
mod providers;
mod quota;
mod workbuddy;
mod zcode;

pub mod cdp;
mod events;
mod network;
pub use network::{Connection, Resolve};
pub use ncore::core::{codec, Format};
pub mod types;
mod execution;
#[cfg(test)]
mod refusal_tests;

use std::path::Path;
use std::sync::Arc;
use tokio::sync::watch;
use ncore::Core;
use ncore_tokio::{HyperTransport, Proxy};
use types::{Event, Provider};
use events::Events;
pub use callback::PageColors;
pub use models::{Models, Route};
pub use execution::*;
pub use ncore::{AgentHook, CancelToken, Error, LoopEvent, RunStop, Tools, Usage};
pub use ncore::{InboundRequest, PassthroughBody, PassthroughResponse};
pub use ncore::core::{ir, ErrorKind, ProviderError};
pub use ncore::rt::{BoxFuture, boxed};
pub use ncore::cancel::or_cancel;

pub struct Router {
    events: Events,
    pause: providers::Pause,
    providers_ready: watch::Sender<bool>,
    pub models: Arc<Models>,
}

impl Router {
    /// Load saved providers. Call start before awaiting providers for the first time.
    pub fn new(data_dir: &Path) -> Self {
        Self::with_events(data_dir, None, |_| {})
    }

    /// The host can add its own local model and receive events synchronously.
    pub fn with_events(data_dir: &Path, extra: Option<Provider>, notify: impl Fn(Event) + Send + Sync + 'static) -> Self {
        let net = Arc::new(HyperTransport::with_proxy(proxy_from_env()));
        Self::load(data_dir, net.clone(), net, extra, Events::new(notify))
    }

    /// Every provider and account goes through the connection `resolve` gives for it.
    pub fn with_network(data_dir: &Path, extra: Option<Provider>, resolve: Resolve, notify: impl Fn(Event) + Send + Sync + 'static) -> Self {
        let net = resolve("", "").net;
        let mut events = Events::new(notify);
        events.network = network::Network(Some(resolve));
        Self::load(data_dir, net.clone(), net, extra, events)
    }

    fn load(
        data_dir: &Path,
        net: Arc<HyperTransport>,
        model_transport: Arc<dyn ncore::Transport>,
        extra: Option<Provider>,
        events: Events,
    ) -> Self {
        let antigravity = antigravity::Accounts::load(
            data_dir.join("antigravity-accounts.json"),
            net.clone(),
            events.clone(),
        );
        let claude = claude::ClaudeAccounts::load(data_dir, net.clone(), events.clone());
        let claudeaccchat = claudeaccchat::Accounts::load(data_dir, model_transport.clone(), events.clone());
        let chatgpt = chatgpt::ChatGptAccounts::load(data_dir, net.clone(), events.clone());
        let zcode = zcode::ZCodeAccounts::load(data_dir, net.clone(), events.clone());
        let grok = grok::GrokAccounts::load(data_dir, net.clone(), events.clone());
        let aistudio = aistudio::Accounts::load(data_dir, net.clone(), events.clone());
        let workbuddy = workbuddy::WorkBuddyAccounts::load(data_dir, net.clone(), events.clone());
        let deepai = deepai::DeepAIAccounts::load(data_dir, net.clone(), events.clone());
        let keys = |provider| api_keys::ApiKeyAccounts::load(provider, data_dir, model_transport.clone(), events.clone());
        let agentrouter = keys(api_keys::KeyProvider::AgentRouter);
        let coarena = keys(api_keys::KeyProvider::CoArena);
        let clauden = keys(api_keys::KeyProvider::Clauden);
        let gemini = keys(api_keys::KeyProvider::Gemini);
        let nvidia_build = keys(api_keys::KeyProvider::NvidiaBuild);
        let mut custom = custom_providers::CustomProviders::load(data_dir);
        custom.network = events.network.clone();
        let switches = providers::Switches::load(data_dir);
        let models = Arc::new(Models {
            extra,
            network: events.network.clone(),
            core: Core::builder(model_transport).build(),
            antigravity,
            claude,
            claudeaccchat,
            chatgpt,
            zcode,
            grok,
            aistudio,
            workbuddy,
            deepai,
            switches,
            agentrouter,
            coarena,
            clauden,
            gemini,
            nvidia_build,
            custom,
            quota_asked: Default::default(),
            loading: Default::default(),
            first_checks: Default::default(),
        });
        let router = Self { events, pause: Default::default(), providers_ready: watch::channel(false).0, models };
        let registry = router.registry();
        let loading = [types::ProviderAuth::Account, types::ProviderAuth::Key].map(|auth| registry.enabled_ids(auth));
        router.models.loading.send_modify(|ids| ids.extend(loading.into_iter().flatten()));
        router
    }

    /// Background work after startup: checks the stored accounts of the providers that are on.
    pub async fn start(&self) {
        use types::ProviderAuth;
        self.forward_provider_events();
        tokio::spawn(self.models.aistudio.clone().unload_idle());
        // Key providers can hold dozens of slow keys, so their models arrive later through events.
        let registry = self.registry();
        let accounts = async {
            self.check_first(ProviderAuth::Account).await;
            self.providers_ready.send_replace(true);
        };
        tokio::join!(accounts, self.check_first(ProviderAuth::Key));
        let custom = async {
            if self.models.custom.refresh_auto(&self.models.core, &self.models.known()).await {
                let _ = self.events.send(Event::ProvidersChanged);
            }
        };
        self.pause.run(custom, true).await;
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(5 * 60)).await;
                registry.check(&[ProviderAuth::Account, ProviderAuth::Key], true).await;
            }
        });
    }

    /// Checks every account and key of the providers that are on again, as on startup, in the background.
    pub fn recheck(&self) {
        use types::ProviderAuth;
        let registry = self.registry();
        tokio::spawn(async move { registry.check(&[ProviderAuth::Account, ProviderAuth::Key], false).await });
    }

    /// While traffic is off no check runs and accounts keep their last status.
    pub fn pause(&self) {
        self.pause.set(true);
    }

    /// Traffic is back: checks run again, now too when asked or when some were missed meanwhile.
    pub fn resume(&self, recheck: bool) {
        self.pause.set(false);
        if self.pause.take_missed() | recheck {
            self.recheck();
        }
    }


    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    pub async fn providers(&self) -> Vec<Provider> {
        let _ = self.providers_ready.subscribe().wait_for(|ready| *ready).await;
        self.models.providers()
    }

    pub fn custom_provider(&self, id: &str) -> Result<types::CustomProvider, String> {
        self.models.custom.get(id)
    }

    pub fn save_custom(&self, input: types::SaveCustomProvider) -> Result<(), String> {
        self.models.custom.save(input)?;
        let _ = self.events.send(Event::ProvidersChanged);
        Ok(())
    }

    pub async fn probe_custom(&self, input: types::ProbeCustomProvider) -> Result<types::CustomProbe, String> {
        self.models.custom.probe(&self.models.core, &self.models.known(), input).await
    }

    pub fn check_custom_keys(&self, id: String) -> Result<(), String> {
        self.models.custom.get(&id)?;
        let models = self.models.clone();
        let events = self.events.clone();
        let pause = self.pause.clone();
        tokio::spawn(async move {
            let notify = || {
                let _ = events.send(Event::ProviderUpdated { provider: id.clone() });
            };
            pause.run(async { let _ = models.custom.check_keys(&models.core, &id, notify).await; }, false).await;
        });
        Ok(())
    }

    pub fn remove_custom(&self, id: &str) -> Result<(), String> {
        self.models.custom.remove(id)?;
        let _ = self.events.send(Event::ProvidersChanged);
        Ok(())
    }

    pub async fn import_cookies(&self, provider: &str, cookie: &str) -> Result<(), String> {
        if provider != claudeaccchat::ID {
            return Err("This provider does not support cookie import".into());
        }
        self.models.claudeaccchat.import(cookie).await?;
        Ok(())
    }

    pub fn verification(&self, provider: &str, email: &str) -> Result<String, String> {
        if provider != aistudio::ID {
            return Err("This provider has no verification".into());
        }
        self.models.aistudio.verification_qr(email)
    }

    pub async fn import_auth(&self, path: &Path) -> Result<(), String> {
        self.models.chatgpt.import_auth(path).await?;
        Ok(())
    }

    pub fn refresh_antigravity(&self) {
        let accounts = self.models.antigravity.clone();
        let pause = self.pause.clone();
        tokio::spawn(async move { pause.run(accounts.check_all(), true).await });
    }

    pub fn coarena_quota(&self) -> types::CoArenaQuota {
        let quota = self.models.coarena.coarena_quota();
        let accounts = self.models.coarena.clone();
        let pause = self.pause.clone();
        tokio::spawn(async move { pause.run(accounts.refresh_coarena(), false).await });
        quota
    }

    pub fn antigravity_quota(&self) -> Vec<types::Quota> {
        self.models.antigravity.quota()
    }

    pub fn claude_quota(&self) -> Vec<types::Quota> {
        self.models.claude.quota()
    }

    pub fn chatgpt_quota(&self) -> Vec<types::Quota> {
        self.models.chatgpt.quota()
    }

    pub fn grok_quota(&self) -> Vec<types::Quota> {
        self.models.grok.quota()
    }

    pub fn zcode_quota(&self) -> Vec<types::Quota> {
        self.models.zcode.quota()
    }

    pub fn workbuddy_credits(&self) -> Option<types::Credits> {
        self.models.workbuddy.credits()
    }

    pub fn deepai_credits(&self) -> Option<types::Credits> {
        self.models.deepai.credits()
    }

    pub fn coarena_direct_checks(&self) -> bool {
        self.models.coarena.direct_checks()
    }

    pub fn set_coarena_direct_checks(&self, enabled: bool) -> Result<(), String> {
        self.models.coarena.set_direct_checks(enabled).map_err(|error| error.to_string())
    }

    pub fn coarena_experimental_context(&self) -> bool {
        self.models.coarena.experimental_context()
    }

    pub fn set_coarena_experimental_context(&self, enabled: bool) -> Result<(), String> {
        self.models.coarena.set_experimental_context(enabled).map_err(|error| error.to_string())
    }

    pub fn claudeaccchat_free_limit(&self) -> bool {
        self.models.claudeaccchat.free_limit()
    }

    pub fn set_claudeaccchat_free_limit(&self, enabled: bool) -> Result<(), String> {
        self.models.claudeaccchat.set_free_limit(enabled).map_err(|error| error.to_string())
    }
}

fn proxy_from_env() -> Option<Proxy> {
    Some(Proxy::parse(nabu_network::proxy_url()).expect("valid proxy gateway URL"))
}

#[cfg(feature = "test-support")]
pub mod testing {
    use super::*;
    pub use crate::claudeaccchat::{add_fixture, ID};
    pub fn new_key() -> String { crate::accounts_file::new_key() }
    pub const BLUE_PNG: &[u8] = include_bytes!("../../../providers/ncore-claudeaccchat/tests/fixtures/blue.png");
    pub use ncore::{HttpRequest, HttpResponse, Transport, TransportError, Format};
    pub use ncore::core::{codec, ErrorKind};
    pub use ncore::rt::header;
    pub use ncore_tokio::HyperTransport;
    pub use ncore_deepaiacc::DeepAIAcc;

    impl Router {
        pub fn with_transport(
            data_dir: &Path,
            net: Arc<HyperTransport>,
            transport: Arc<dyn Transport>,
            extra: Option<Provider>,
            notify: impl Fn(Event) + Send + Sync + 'static,
        ) -> Self {
            Self::load(data_dir, net, transport, extra, Events::new(notify))
        }

        pub async fn add_test_key(&self) {
            self.models.agentrouter.add(vec!["fake-key".into()]).unwrap();
            self.models.agentrouter.check_all().await;
        }

        pub fn chat_accounts(&self) -> &Arc<claudeaccchat::Accounts> {
            &self.models.claudeaccchat
        }

        pub async fn check_keys(&self, provider: &str) {
            self.handle_of(provider).unwrap().check_all().await;
        }

        pub fn gemini_provider(&self) -> Option<Provider> {
            self.models.gemini.provider()
        }
    }
}
