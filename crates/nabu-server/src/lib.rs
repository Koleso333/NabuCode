mod route;
#[cfg(test)]
mod claude_chat_tests;
pub mod chrome_extension;
pub mod chrome_host;
mod files;
#[cfg(test)]
mod gemini_tests;
mod memory;
mod projects;
mod proxy;
mod prompt;
mod sessions;
mod skills;
pub mod terminal;
mod tools;
pub use tools::browser_panel;

use std::path::Path;
use std::sync::Arc;

use nabu_protocol::{Done, Event, ProtocolError, Reply, Request, ServerInfo};
use nabu_route::Router;
use route::Convert;
use tokio::sync::broadcast;

pub struct Server {
    events: broadcast::Sender<Event>,
    router: Router,
    proxies: Arc<proxy::Proxies>,
    sessions: Arc<sessions::Sessions>,
    projects: Arc<projects::Projects>,
    file_watchers: files::FileWatchers,
    pub terminals: Arc<terminal::Terminals>,
}

impl Server {
    pub fn new(data_dir: &Path) -> Self {
        let proxies = proxy::Proxies::load();
        let routes = proxies.clone();
        Self::init(data_dir, proxies, |events| {
            Router::with_network(data_dir, Some(sessions::test_model::provider().convert()), Arc::new(move |provider, key| routes.resolve(provider, key)), move |event| {
                let _ = events.send(event.convert());
            })
        })
    }

    #[cfg(test)]
    fn with_transport(
        data_dir: &Path,
        net: Arc<nabu_route::testing::HyperTransport>,
        transport: Arc<dyn nabu_route::testing::Transport>,
    ) -> Self {
        Self::init(data_dir, proxy::Proxies::load(), |events| {
            Router::with_transport(data_dir, net, transport, Some(sessions::test_model::provider().convert()), move |event| {
                let _ = events.send(event.convert());
            })
        })
    }

    fn init(data_dir: &Path, proxies: Arc<proxy::Proxies>, build: impl FnOnce(broadcast::Sender<Event>) -> Router) -> Self {
        let (events, _) = broadcast::channel(256);
        tools::browser_panel::send_events_to(events.clone());
        let router = build(events.clone());
        let sessions = sessions::Sessions::load(data_dir, router.models.clone(), events.clone());
        sessions.set_traffic_off(proxies.blocked());
        if proxies.blocked() {
            router.pause();
        }
        let projects = projects::Projects::load(data_dir, events.clone());
        tools::browser::set_home(data_dir);
        let terminals = terminal::Terminals::new(events.clone());
        let file_watchers = files::FileWatchers::new(events.clone());
        Self { events, router, proxies, sessions, projects, file_watchers, terminals }
    }

    pub async fn start(&self) {
        self.router.start().await;
    }

    /// The kept attachment a `/file` link points to.
    pub fn attachment(&self, session: &str, name: &str) -> Option<std::path::PathBuf> {
        self.sessions.attachment(session, name)
    }

    pub fn upload(&self, session: &str, part: &str, mime: &str, filename: Option<String>) -> Result<(std::path::PathBuf, String), String> {
        self.sessions.upload(session, part, mime, filename)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    pub async fn handle(&self, request: Request) -> Result<Reply, ProtocolError> {
        let done = Ok(Reply::Done(Done {}));
        let route = &self.router;
        match request {
            Request::ServerInfo => Ok(Reply::ServerInfo(self.info())),
            Request::Providers => Ok(Reply::Providers(route.providers().await.convert())),
            Request::CustomProvider { id } => Ok(Reply::CustomProvider(route.custom_provider(&id).map_err(failed)?.convert())),
            Request::SaveCustomProvider(provider) => complete(route.save_custom(provider.convert())),
            Request::ProbeCustomProvider(probe) => Ok(Reply::CustomProbe(route.probe_custom(probe.convert()).await.map_err(failed)?.convert())),
            Request::CheckCustomKeys { id } => complete(route.check_custom_keys(id)),
            Request::RemoveCustomProvider { id } => complete(route.remove_custom(&id)),
            Request::ProviderCatalog => Ok(Reply::Catalog(route.catalog().convert())),
            Request::SetProviderEnabled { provider, enabled } => complete(route.set_enabled(&provider, enabled)),
            Request::ProviderAccounts { provider } => self.accounts(&provider),
            Request::ProviderUsage { provider } => Ok(Reply::Usage(route.usage(&provider).map_err(failed)?.convert())),
            Request::ProviderRefreshQuota { provider, id } => {
                if provider != "chatgpt-account" {
                    return Err(failed(format!("{provider} has no quota refresh")));
                }
                route.refresh_chatgpt_quota(id.as_deref()).await.map_err(failed)?;
                done
            }
            Request::ProxySettings => Ok(Reply::ProxySettings(self.proxies.settings())),
            Request::ProxySetMode { mode, host, port } => self.proxy_reply(move |proxies| proxies.set_mode(mode, host, port)).await,
            Request::ProxySaveProfile(input) => self.proxy_reply(move |proxies| proxies.save_profile(input)).await,
            Request::ProxyDeleteProfile { id } => self.proxy_reply(move |proxies| proxies.delete_profile(&id)).await,
            Request::ProxyAssign { scope, id } => self.proxy_reply(move |proxies| proxies.assign(scope, id)).await,
            Request::ProxyTest { id } => Ok(Reply::ProxyTest(self.proxies.test(&id).await.map_err(failed)?)),
            Request::ProxySetBlocked { blocked } => {
                let recheck = self.proxies.recheck_due();
                let reply = self.proxy_reply(move |proxies| proxies.set_blocked(blocked)).await?;
                self.sessions.set_traffic_off(blocked);
                if blocked { route.pause() } else { route.resume(recheck) }
                Ok(reply)
            }
            Request::ProviderLogin { provider, language, timezone, colors } => self.login(&provider, language, timezone, colors).await,
            Request::ProviderLoginCancel { provider } => complete(route.cancel_login(&provider)),
            Request::ProviderLoginFinish { provider, code } => complete(route.finish_login(&provider, &code).await),
            Request::ProviderAddKeys { provider, keys } => complete(route.add_keys(&provider, keys)),
            Request::ProviderImportCookies { provider, cookie } => complete(route.import_cookies(&provider, &cookie).await),
            Request::ProviderRemove { provider, email, id } => complete(route.remove(&provider, Some(&email), id.as_deref())),
            Request::ProviderSetAccountEnabled { provider, email, id, enabled } => {
                complete(route.set_account_enabled(&provider, &email, id.as_deref(), enabled))
            }
            Request::ProviderRemoveAll { provider } => complete(route.remove(&provider, None, None)),
            Request::ProviderCheckAll { provider } => complete(route.check_all(&provider)),
            Request::ProviderCheckAccount { provider, email, id } => complete(route.check_account(&provider, &email, id.as_deref())),
            Request::ProviderPreferFree { provider } => Ok(Reply::PreferFree(route.prefer_free(&provider).map_err(failed)?)),
            Request::SetProviderPreferFree { provider, enabled } => complete(route.set_prefer_free(&provider, enabled)),
            Request::ProviderVerification { provider, email } => {
                let qr = route.verification(&provider, &email).map_err(failed)?;
                Ok(Reply::VerificationQr(nabu_protocol::VerificationQr { qr }))
            }
            Request::HiddenModels => Ok(Reply::HiddenModels(route.hidden_models().convert())),
            Request::SetModelsHidden { models, hidden } => complete(route.set_models_hidden(models.convert(), hidden)),
            // The old per-provider requests, kept for the old GUI
            Request::AntigravityAccounts => self.accounts("antigravity"),
            Request::AntigravityQuota => Ok(Reply::Quota(route.antigravity_quota().convert())),
            Request::AntigravityPreferFree => Ok(Reply::AntigravityPreferFree(route.prefer_free("antigravity").map_err(failed)?)),
            Request::SetAntigravityPreferFree { enabled } => {
                route.set_prefer_free("antigravity", enabled).map_err(failed)?;
                done
            }
            Request::AntigravityLogin => self.login("antigravity", None, None, None).await,
            Request::AntigravityRemove { email } => complete(route.remove("antigravity", Some(&email), None)),
            Request::AntigravityRemoveAll => complete(route.remove("antigravity", None, None)),
            Request::AntigravityRefresh => {
                route.refresh_antigravity();
                done
            }
            Request::AntigravityCheckAll => complete(route.check_all("antigravity")),
            Request::ClaudeAccounts => self.accounts("claude-account"),
            Request::ClaudeQuota => Ok(Reply::Quota(route.claude_quota().convert())),
            Request::ClaudeLogin => self.login("claude-account", None, None, None).await,
            Request::ClaudeLoginFinish { code } => complete(route.finish_login("claude-account", &code).await),
            Request::ClaudeRemove { email } => complete(route.remove("claude-account", Some(&email), None)),
            Request::ClaudeRemoveAll => complete(route.remove("claude-account", None, None)),
            Request::ClaudeCheckAll => complete(route.check_all("claude-account")),
            Request::ChatGptAccounts => self.accounts("chatgpt-account"),
            Request::ChatGptQuota => Ok(Reply::Quota(route.chatgpt_quota().convert())),
            Request::ChatGptLogin => self.login("chatgpt-account", None, None, None).await,
            Request::ChatGptImportAuth { path } => {
                route.import_auth(Path::new(&path)).await.map_err(failed)?;
                done
            }
            Request::ChatGptRemove { email } => complete(route.remove("chatgpt-account", Some(&email), None)),
            Request::ChatGptRemoveAll => complete(route.remove("chatgpt-account", None, None)),
            Request::ChatGptCheckAll => complete(route.check_all("chatgpt-account")),
            Request::ChatGptPreferFree => Ok(Reply::ChatGptPreferFree(route.prefer_free("chatgpt-account").map_err(failed)?)),
            Request::SetChatGptPreferFree { enabled } => {
                route.set_prefer_free("chatgpt-account", enabled).map_err(failed)?;
                done
            }
            Request::GrokAccounts => self.accounts("grok-account"),
            Request::GrokQuota => Ok(Reply::Quota(route.grok_quota().convert())),
            Request::GrokLogin => self.login("grok-account", None, None, None).await,
            Request::GrokRemove { email } => complete(route.remove("grok-account", Some(&email), None)),
            Request::GrokRemoveAll => complete(route.remove("grok-account", None, None)),
            Request::GrokCheckAll => complete(route.check_all("grok-account")),
            Request::ZCodeAccounts => self.accounts("zcode-account"),
            Request::ZCodeQuota => Ok(Reply::Quota(route.zcode_quota().convert())),
            Request::ZCodeLogin { language, timezone } => self.login("zcode-account", Some(language), Some(timezone), None).await,
            Request::ZCodeRemove { email } => complete(route.remove("zcode-account", Some(&email), None)),
            Request::ZCodeRemoveAll => complete(route.remove("zcode-account", None, None)),
            Request::ZCodeCheckAll => complete(route.check_all("zcode-account")),
            Request::WorkBuddyAccounts => self.accounts("workbuddy-account"),
            Request::WorkBuddyCredits => Ok(Reply::Credits(route.workbuddy_credits().convert())),
            Request::WorkBuddyLogin => self.login("workbuddy-account", None, None, None).await,
            Request::WorkBuddyRemove { email } => complete(route.remove("workbuddy-account", Some(&email), None)),
            Request::WorkBuddyRemoveAll => complete(route.remove("workbuddy-account", None, None)),
            Request::WorkBuddyCheckAll => complete(route.check_all("workbuddy-account")),
            Request::DeepAiAccounts => self.accounts("deepai-account"),
            Request::DeepAiCredits => Ok(Reply::Credits(route.deepai_credits().convert())),
            Request::DeepAiLogin => self.login("deepai-account", None, None, None).await,
            Request::DeepAiRemove { email, id } => complete(route.remove("deepai-account", Some(&email), id.as_deref())),
            Request::DeepAiRemoveAll => complete(route.remove("deepai-account", None, None)),
            Request::DeepAiCheckAll => complete(route.check_all("deepai-account")),
            Request::AgentRouterAccounts => self.accounts("agentrouter"),
            Request::AgentRouterAdd { keys } => complete(route.add_keys("agentrouter", keys)),
            Request::AgentRouterRemove { email } => complete(route.remove("agentrouter", Some(&email), None)),
            Request::AgentRouterRemoveAll => complete(route.remove("agentrouter", None, None)),
            Request::AgentRouterCheckAll => complete(route.check_all("agentrouter")),
            Request::ClaudenAccounts => self.accounts("clauden"),
            Request::ClaudenAdd { keys } => complete(route.add_keys("clauden", keys)),
            Request::ClaudenRemove { email } => complete(route.remove("clauden", Some(&email), None)),
            Request::ClaudenRemoveAll => complete(route.remove("clauden", None, None)),
            Request::ClaudenCheckAll => complete(route.check_all("clauden")),
            Request::GeminiAccounts => self.accounts("gemini"),
            Request::GeminiAdd { keys } => complete(route.add_keys("gemini", keys)),
            Request::GeminiRemove { email } => complete(route.remove("gemini", Some(&email), None)),
            Request::GeminiRemoveAll => complete(route.remove("gemini", None, None)),
            Request::GeminiCheckAll => complete(route.check_all("gemini")),
            Request::NvidiaBuildAccounts => self.accounts("nvidiabuild"),
            Request::NvidiaBuildAdd { keys } => complete(route.add_keys("nvidiabuild", keys)),
            Request::NvidiaBuildRemove { email } => complete(route.remove("nvidiabuild", Some(&email), None)),
            Request::NvidiaBuildRemoveAll => complete(route.remove("nvidiabuild", None, None)),
            Request::NvidiaBuildCheckAll => complete(route.check_all("nvidiabuild")),
            Request::CoArenaAccounts => self.accounts("coarena"),
            Request::CoArenaDirectChecks => Ok(Reply::CoArenaDirectChecks(route.coarena_direct_checks())),
            Request::SetCoArenaDirectChecks { enabled } => {
                route.set_coarena_direct_checks(enabled).map_err(failed)?;
                done
            }
            Request::CoArenaExperimentalContext => Ok(Reply::CoArenaExperimentalContext(route.coarena_experimental_context())),
            Request::SetCoArenaExperimentalContext { enabled } => {
                route.set_coarena_experimental_context(enabled).map_err(failed)?;
                done
            }
            Request::ClaudeChatFreeLimit => Ok(Reply::ClaudeChatFreeLimit(route.claudeaccchat_free_limit())),
            Request::SetClaudeChatFreeLimit { enabled } => {
                route.set_claudeaccchat_free_limit(enabled).map_err(failed)?;
                done
            }
            Request::CoArenaQuota => {
                Ok(Reply::CoArenaQuota(route.coarena_quota().convert()))
            }
            Request::CoArenaAdd { keys } => complete(route.add_keys("coarena", keys)),
            Request::CoArenaRemove { email } => complete(route.remove("coarena", Some(&email), None)),
            Request::CoArenaRemoveAll => complete(route.remove("coarena", None, None)),
            Request::CoArenaCheckAll => complete(route.check_all("coarena")),
            Request::SessionList { directory } => {
                Ok(Reply::Sessions(self.sessions.list(&directory)))
            }
            Request::SessionRecent { limit } => Ok(Reply::Sessions(self.sessions.recent(limit))),
            Request::SessionCreate { directory, temporary, tools, chrome } => {
                self.sessions.create(directory, temporary, tools, chrome).map(Reply::Session).map_err(failed)
            }
            Request::SessionGet { session_id } => self
                .sessions
                .get(&session_id)
                .map(Reply::Session)
                .map_err(failed),
            Request::SessionStatuses { directory } => {
                Ok(Reply::Statuses(self.sessions.statuses(&directory)))
            }
            Request::SessionMessages { session_id } => self
                .sessions
                .messages(&session_id)
                .map(Reply::Messages)
                .map_err(failed),
            Request::SessionPage { session_id, before, limit } => self
                .sessions
                .page(&session_id, before.as_deref(), limit)
                .map(Reply::Page)
                .map_err(failed),
            Request::SessionPrompt(_) | Request::SessionInterrupt { .. } if self.proxies.blocked() => Err(failed(proxy::BLOCKED.into())),
            Request::SessionPrompt(prompt) => self
                .sessions
                .send(prompt)
                .await
                .map(|_| Reply::Done(Done {}))
                .map_err(failed),
            Request::Skills { directory } => {
                Ok(Reply::Skills(self.sessions.found_skills(&directory).iter().map(skills::Skill::info).collect()))
            }
            Request::SkillSources => Ok(Reply::SkillSources(self.sessions.skill_sources())),
            Request::SetSkillSources { sources } => self
                .sessions
                .set_skill_sources(sources)
                .map(|_| Reply::Done(Done {}))
                .map_err(failed),
            Request::SetMemorySources { sources } => self
                .sessions
                .set_memory_sources(sources)
                .map(|_| Reply::Done(Done {}))
                .map_err(failed),
            Request::SetDisabledSkills { paths } => {
                self.sessions.set_disabled_skills(paths);
                Ok(Reply::Done(Done {}))
            }
            Request::Commands => Ok(Reply::Commands(sessions::commands())),
            Request::SetCompaction(settings) => self
                .sessions
                .set_compaction(settings)
                .map(|_| Reply::Done(Done {}))
                .map_err(failed),
            Request::SessionCompact {
                session_id,
                model,
                focus,
            } => self
                .sessions
                .compact(&session_id, model, &focus, None)
                .await
                .map(|_| Reply::Done(Done {}))
                .map_err(failed),
            Request::SessionQueue { session_id } => Ok(Reply::Queue(self.sessions.queue(&session_id))),
            Request::SessionAccepted { session_id, message_id } => Ok(Reply::Accepted(self.sessions.accepted(&session_id, &message_id))),
            Request::SessionDequeue { session_id, message_id } => self
                .sessions
                .dequeue(&session_id, &message_id)
                .map(|_| Reply::Done(Done {}))
                .map_err(failed),
            Request::SessionRollbackFiles { session_id, message_id } => {
                self.sessions.rollback_files(&session_id, &message_id).map(Reply::RolledFiles).map_err(failed)
            }
            Request::SessionRollback { session_id, message_id, files } => {
                self.sessions.rollback(&session_id, &message_id, files).await.map(Reply::RolledMessage).map_err(failed)
            }
            Request::SessionRestore { session_id } => self.sessions.restore(&session_id).map(Reply::KeptFiles).map_err(failed),
            Request::SessionAbort { session_id } => {
                self.sessions.abort(&session_id);
                done
            }
            Request::SessionInterrupt { session_id, message_id } => {
                self.sessions.interrupt(&session_id, &message_id);
                done
            }
            Request::SessionContext { session_id } => self.sessions.context_parts(&session_id).map(Reply::Context).map_err(failed),
            Request::SessionRename { session_id, title } => self
                .sessions
                .rename(&session_id, title)
                .map(|_| Reply::Done(Done {}))
                .map_err(failed),
            Request::SessionArchive { session_id } => self
                .sessions
                .archive(&session_id)
                .map(|_| Reply::Done(Done {}))
                .map_err(failed),
            Request::SessionUnarchive { session_id } => self
                .sessions
                .unarchive(&session_id)
                .map(|_| Reply::Done(Done {}))
                .map_err(failed),
            Request::SessionDelete { session_id } => self
                .sessions
                .delete(&session_id)
                .map(|_| Reply::Done(Done {}))
                .map_err(failed),
            Request::QuestionList { directory } => {
                Ok(Reply::Questions(self.sessions.questions(&directory)))
            }
            Request::QuestionReply {
                request_id,
                answers,
            } => self
                .sessions
                .reply_question(&request_id, Some(answers))
                .map(|_| Reply::Done(Done {}))
                .map_err(failed),
            Request::QuestionReject { request_id } => self
                .sessions
                .reply_question(&request_id, None)
                .map(|_| Reply::Done(Done {}))
                .map_err(failed),
            Request::TerminalShells => Ok(Reply::Shells(self.terminals.shells())),
            Request::TerminalCreate {
                directory,
                shell,
                highlight,
                cols,
                rows,
            } => self
                .terminals
                .create(&directory, shell.as_deref(), highlight, (cols, rows))
                .map(Reply::Terminal)
                .map_err(failed),
            Request::TerminalList { directory } => Ok(Reply::Terminals(self.terminals.list(&directory))),
            Request::TerminalResize { id, cols, rows } => self
                .terminals
                .resize(&id, (cols, rows))
                .map(|_| Reply::Done(Done {}))
                .map_err(failed),
            Request::TerminalClose { id } => {
                self.terminals.close(&id);
                done
            }
            Request::BrowserTabs { session_id } => Ok(Reply::BrowserTabs(tools::browser_panel::tabs_of(&self.sessions.chat_of(&session_id)))),
            Request::BrowserOpen { session_id, url } => tools::browser_panel::open(&self.sessions.chat_of(&session_id), &url)
                .await
                .map(Reply::BrowserTab)
                .map_err(failed),
            Request::BrowserGo { id, url, search } => tools::browser_panel::go(&id, &url, search.as_deref()).await.map(|_| Reply::Done(Done {})).map_err(failed),
            Request::BrowserStored => Ok(Reply::BrowserStored(tools::browser_panel::stored())),
            Request::ChromeExtension => Ok(Reply::ChromeExtension(nabu_protocol::ChromeExtension {
                connected: tools::browser_panel::chrome_connected(),
                version: chrome_extension::installed_version(),
                folder: chrome_extension::folder().map(|folder| folder.display().to_string()),
            })),
            Request::BrowserClear { sites } => match sites {
                true => tools::browser_panel::clear_site_data().await,
                false => tools::browser_panel::clear_cache().await,
            }
            .map(|_| Reply::Done(Done {}))
            .map_err(failed),
            Request::BrowserHistory { id, step } => tools::browser_panel::history(&id, step).await.map(|_| Reply::Done(Done {})).map_err(failed),
            Request::BrowserReload { id } => tools::browser_panel::reload(&id).await.map(|_| Reply::Done(Done {})).map_err(failed),
            Request::BrowserClose { id } => tools::browser_panel::close(&id).await.map(|_| Reply::Done(Done {})).map_err(failed),
            Request::ProjectList => Ok(Reply::Projects(self.projects.list())),
            Request::ProjectAdd { path, name } => self.projects.add(path, name).map(Reply::Projects).map_err(failed),
            Request::ProjectRename { path, name } => self.projects.rename(&path, name).map(Reply::Projects).map_err(failed),
            Request::ProjectRemove { path } => {
                let projects = self.projects.remove(&path).map_err(failed)?;
                self.file_watchers.remove(&path);
                Ok(Reply::Projects(projects))
            }
            Request::ProjectReorder { paths } => self.projects.reorder(&paths).map(Reply::Projects).map_err(failed),
            Request::GitBranches { directory } => blocking(move || projects::branches(&directory)).await.map(Reply::Branches),
            Request::GitSwitch { directory, branch } => {
                blocking(move || projects::switch(&directory, &branch)).await?;
                self.projects.announce();
                done
            }
            Request::FileList { directory, path } => blocking(move || files::list(&directory, &path)).await.map(Reply::Files),
            Request::GitChanges { directory } => blocking(move || files::changes(&directory)).await.map(Reply::Changes),
            Request::GitDiff { directory, path } => blocking(move || files::diff(&directory, &path)).await.map(Reply::Patch),
            Request::FilesWatch { directory } => self.file_watchers.watch(&directory).map(|_| Reply::Done(Done {})).map_err(failed),
        }
    }

    // Checks report progress through events, so the request returns at once.
    fn accounts(&self, provider: &str) -> Result<Reply, ProtocolError> {
        Ok(Reply::Accounts(self.router.account_details(provider).map_err(failed)?.convert()))
    }

    /// Saving writes proxy.json and may start gateways, so it runs off the async threads.
    async fn proxy_reply(&self, change: impl FnOnce(&proxy::Proxies) -> Result<nabu_protocol::ProxySettings, String> + Send + 'static) -> Result<Reply, ProtocolError> {
        let proxies = self.proxies.clone();
        blocking(move || change(&proxies)).await.map(Reply::ProxySettings)
    }

    async fn login(
        &self,
        provider: &str,
        language: Option<String>,
        timezone: Option<String>,
        colors: Option<nabu_protocol::LoginColors>,
    ) -> Result<Reply, ProtocolError> {
        let colors = colors.map(|c| nabu_route::PageColors { background: c.background, text: c.text });
        let url = self.router.login(provider, language, timezone, colors).await.map_err(failed)?;
        Ok(Reply::Login(nabu_protocol::LoginStarted { url }))
    }

    fn info(&self) -> ServerInfo {
        ServerInfo {
            name: "nabu".into(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            protocol: nabu_protocol::PROTOCOL_VERSION,
        }
    }
}

fn failed(message: String) -> ProtocolError {
    ProtocolError { message }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, ProtocolError> {
    tokio::task::spawn_blocking(work).await.map_err(|err| failed(err.to_string()))?.map_err(failed)
}

fn complete(result: Result<(), String>) -> Result<Reply, ProtocolError> {
    result.map(|_| Reply::Done(Done {})).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::task::Poll;

    #[tokio::test]
    async fn deepai_account_commands_use_the_registered_manager() {
        let mut suffix = [0; 8];
        getrandom::fill(&mut suffix).unwrap();
        let path =
            std::env::temp_dir().join(format!("nabu-deepai-rpc-{:x}", u64::from_ne_bytes(suffix)));
        let server = Server::new(&path);
        assert!(
            matches!(server.handle(Request::DeepAiAccounts).await, Ok(Reply::Accounts(accounts)) if accounts.is_empty())
        );
        assert!(matches!(
            server.handle(Request::DeepAiCredits).await,
            Ok(Reply::Credits(None))
        ));
        assert!(matches!(
            server
                .handle(Request::DeepAiRemove {
                    email: "missing".into(),
                    id: None
                })
                .await,
            Ok(Reply::Done(_))
        ));
        assert!(matches!(
            server.handle(Request::DeepAiRemoveAll).await,
            Ok(Reply::Done(_))
        ));
        let _ = std::fs::remove_dir_all(path);
    }

    #[tokio::test]
    async fn custom_provider_survives_the_gui_request_and_restart() {
        let path = std::env::temp_dir().join(format!("nabu-route-{}", nabu_route::testing::new_key()));
        let server = Server::new(&path);
        let mut events = server.subscribe();
        let request: nabu_protocol::ClientMessage = serde_json::from_value(serde_json::json!({
            "id": 1, "method": "saveCustomProvider", "params": {
                "id": "local", "name": "Local", "kind": "advanced", "protocol": "openAiChat",
                "baseUrl": "http://127.0.0.1:8080/v1", "smartRouting": false,
                "models": [{"id": "example", "input": 96000, "context": 128000, "images": true, "efforts": ["high"]}],
                "keys": [{"type": "value", "value": "test-key-not-for-display"}],
                "edit": false
            }
        })).unwrap();
        assert!(matches!(server.handle(request.request).await, Ok(Reply::Done(_))));
        assert!(matches!(events.try_recv(), Ok(Event::ProvidersChanged)));
        drop(server);

        let server = Server::new(&path);
        let query = Request::CustomProvider { id: "local".into() };
        let Reply::CustomProvider(saved) = server.handle(query).await.unwrap() else { panic!("missing provider") };
        assert!(!saved.config.smart_routing);
        assert!(saved.config.models[0].images);
        assert_eq!(saved.config.models[0].efforts, ["high"]);
        assert_eq!(saved.keys.len(), 1);
        assert!(!serde_json::to_string(&saved).unwrap().contains("test-key-not-for-display"));
        server.start().await;
        let Reply::Providers(list) = server.handle(Request::Providers).await.unwrap() else { panic!("missing models") };
        let provider = list.iter().find(|p| p.id == "local").unwrap();
        assert_eq!(provider.models[0].context, 96000);
        assert!(list.iter().any(|p| p.id == sessions::test_model::PROVIDER));
        std::fs::remove_dir_all(path).unwrap();
    }

    #[tokio::test]
    async fn providers_wait_for_startup() {
        let mut suffix = [0; 8];
        getrandom::fill(&mut suffix).unwrap();
        let path =
            std::env::temp_dir().join(format!("nabu-startup-{:x}", u64::from_ne_bytes(suffix)));
        let server = Server::new(&path);
        let mut request = std::pin::pin!(server.handle(Request::Providers));
        assert!(matches!(
            futures_util::poll!(request.as_mut()),
            Poll::Pending
        ));

        server.start().await;

        assert!(
            matches!(futures_util::poll!(request), Poll::Ready(Ok(Reply::Providers(items))) if items.iter().all(|item| item.id == sessions::test_model::PROVIDER))
        );
        assert!(matches!(
            futures_util::poll!(std::pin::pin!(server.handle(Request::Providers))),
            Poll::Ready(Ok(Reply::Providers(_)))
        ));
    }
}
