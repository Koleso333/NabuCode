use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use nabu_network::{Config, Gateway, MAIN, Mode, Profile, Upstream};
use nabu_protocol as ui;
use nabu_route::Connection;

pub const BLOCKED: &str = "All traffic is turned off in NabuCode";

/// Proxy routes of providers and accounts, from proxy.json; changes apply to new requests at once.
pub struct Proxies(RwLock<Routes>);

struct Routes {
    config: Config,
    global: Connection,
    /// When traffic went off and the routes it had then
    off_since: Option<(Instant, Config)>,
    profiles: BTreeMap<String, (Profile, Route)>,
}

#[derive(Clone)]
struct Route {
    gateway: Arc<Gateway>,
    connection: Connection,
}

impl Route {
    fn start(upstream: Upstream) -> Result<Self, String> {
        let gateway = Arc::new(Gateway::start(upstream).map_err(|error| error.to_string())?);
        let connection = Connection::new(Some(gateway.address.clone()))?;
        Ok(Self { gateway, connection })
    }
}

impl Proxies {
    pub fn load() -> Arc<Self> {
        // Tests never read or rewrite the real proxy.json
        let config = if cfg!(test) { Config::default() } else { nabu_network::load_config() };
        let global = Connection::new(Some(nabu_network::proxy_url().into())).expect("valid proxy gateway URL");
        let empty = Routes { config: Config::default(), global, off_since: None, profiles: BTreeMap::new() };
        let routes = match empty.rebuild(config.clone()) {
            Ok(routes) => {
                // An older file got its main profile: the window's own traffic follows it too
                if routes.config != config && nabu_network::save_config(&routes.config).is_ok() {
                    nabu_network::reload();
                }
                routes
            }
            Err(error) => {
                eprintln!("[server] proxy profiles: {error}");
                Routes { config, ..empty }
            }
        };
        Arc::new(Self(RwLock::new(routes)))
    }

    /// The whole app goes through the main gateway, which follows "*"; only own assignments get their own route.
    pub fn resolve(&self, provider: &str, key: &str) -> Connection {
        let routes = self.0.read().unwrap();
        let config = &routes.config;
        if config.blocked || config.mode() != Mode::Profiles || provider.is_empty() {
            return routes.global.clone();
        }
        let choice = config.assignments.get(&format!("{provider}/{key}")).filter(|_| !key.is_empty()).or_else(|| config.assignments.get(provider));
        choice.and_then(|id| routes.profiles.get(id)).map_or(&routes.global, |(_, route)| &route.connection).clone()
    }

    pub fn settings(&self) -> ui::ProxySettings {
        let config = &self.0.read().unwrap().config;
        ui::ProxySettings {
            mode: match config.mode() {
                Mode::Auto => ui::ProxyMode::Auto,
                Mode::Manual => ui::ProxyMode::Manual,
                Mode::Profiles => ui::ProxyMode::Profiles,
            },
            host: config.host.clone(),
            port: config.port,
            profiles: config.profiles.iter().map(|profile| ui::ProxyProfile {
                id: profile.id.clone(),
                name: profile.name.clone(),
                protocol: profile.protocol.clone(),
                host: profile.host.clone(),
                port: profile.port,
                username: profile.username.clone(),
                has_password: !profile.password.is_empty(),
                direct: profile.direct,
            }).collect(),
            assignments: config.assignments.clone(),
            blocked: config.blocked,
        }
    }

    pub fn blocked(&self) -> bool {
        self.0.read().unwrap().config.blocked
    }

    pub fn set_blocked(&self, blocked: bool) -> Result<ui::ProxySettings, String> {
        let settings = self.update(|config| {
            config.blocked = blocked;
            Ok(())
        })?;
        let mut routes = self.0.write().unwrap();
        routes.off_since = if blocked { routes.off_since.take().or_else(|| Some((Instant::now(), routes.config.clone()))) } else { None };
        Ok(settings)
    }

    /// Turning traffic back on rechecks providers after a long pause or once the routes changed meanwhile.
    pub fn recheck_due(&self) -> bool {
        let routes = self.0.read().unwrap();
        let open = |config: &Config| Config { blocked: false, ..config.clone() };
        routes.off_since.as_ref().is_some_and(|(since, config)| since.elapsed() >= Duration::from_secs(3 * 60) || open(config) != open(&routes.config))
    }

    pub fn set_mode(&self, mode: ui::ProxyMode, host: String, port: u16) -> Result<ui::ProxySettings, String> {
        self.update(|config| {
            config.mode = Some(match mode {
                ui::ProxyMode::Auto => Mode::Auto,
                ui::ProxyMode::Manual => Mode::Manual,
                ui::ProxyMode::Profiles => Mode::Profiles,
            });
            config.host = host;
            config.port = port;
            Ok(())
        })
    }

    pub fn save_profile(&self, input: ui::ProxyProfileInput) -> Result<ui::ProxySettings, String> {
        self.update(|config| {
            let saved = input.id.as_ref().and_then(|id| config.profiles.iter().position(|profile| &profile.id == id));
            let profile = edited(input, saved.map(|index| &config.profiles[index]))?;
            match saved {
                Some(index) => config.profiles[index] = profile,
                None => config.profiles.push(profile),
            }
            Ok(())
        })
    }

    pub fn delete_profile(&self, id: &str) -> Result<ui::ProxySettings, String> {
        if id == MAIN {
            return Err("The main profile can't be deleted".into());
        }
        self.update(|config| {
            config.profiles.retain(|profile| profile.id != id);
            Ok(())
        })
    }

    pub fn assign(&self, scope: String, id: String) -> Result<ui::ProxySettings, String> {
        if scope == "*" && id.is_empty() {
            return Err("Choose a profile for the whole app".into());
        }
        self.update(|config| {
            if id.is_empty() {
                config.assignments.remove(&scope);
            } else {
                config.assignments.insert(scope, id);
            }
            Ok(())
        })
    }

    /// Asks a public service for the IP seen through the profile.
    pub async fn test(&self, id: &str) -> Result<ui::ProxyTest, String> {
        if self.blocked() {
            return Err(BLOCKED.into());
        }
        let address = self.0.read().unwrap().profiles.get(id).map(|(_, route)| route.gateway.address.clone()).ok_or("Profile not found")?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .proxy(reqwest::Proxy::all(address).map_err(|error| error.to_string())?)
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|error| error.to_string())?;
        let started = Instant::now();
        let reply = client.get("https://api.ipify.org").send().await.and_then(|reply| reply.error_for_status()).map_err(|error| error.to_string())?;
        let ip = reply.text().await.map_err(|error| error.to_string())?;
        let ip = ip.trim().parse::<std::net::IpAddr>().map_err(|_| "The service returned no IP")?;
        Ok(ui::ProxyTest { ip: ip.to_string(), ms: started.elapsed().as_millis() as u64 })
    }

    fn update(&self, edit: impl FnOnce(&mut Config) -> Result<(), String>) -> Result<ui::ProxySettings, String> {
        {
            let mut routes = self.0.write().unwrap();
            let mut config = routes.config.clone();
            edit(&mut config)?;
            let next = routes.rebuild(config)?;
            nabu_network::save_config(&next.config)?;
            *routes = next;
        }
        nabu_network::reload();
        Ok(self.settings())
    }
}

impl Routes {
    /// Keeps the gateways of unchanged profiles, so their open connections live on.
    fn rebuild(&self, mut config: Config) -> Result<Self, String> {
        config.ensure_main(|| match nabu_network::auto() {
            Upstream::Proxy(url) => Some(url),
            _ => None,
        });
        if let Some(id) = config.assignments.values().find(|id| !config.profiles.iter().any(|profile| &profile.id == *id)) {
            let name = self.config.profiles.iter().find(|profile| &profile.id == id).map_or(id.as_str(), |profile| profile.name.as_str());
            return Err(format!("The profile «{name}» is in use. Change its assignments first."));
        }
        let mut profiles = BTreeMap::new();
        for profile in &config.profiles {
            let route = match self.profiles.get(&profile.id).filter(|(old, _)| old == profile) {
                Some((_, route)) => route.clone(),
                None => {
                    profile.check()?;
                    Route::start(profile.upstream())?
                }
            };
            profiles.insert(profile.id.clone(), (profile.clone(), route));
        }
        Ok(Self { config, global: self.global.clone(), off_since: self.off_since.clone(), profiles })
    }
}

/// Direct only stays until a proxy is set in the main profile and never comes back.
fn edited(input: ui::ProxyProfileInput, old: Option<&Profile>) -> Result<Profile, String> {
    if input.direct && !old.is_some_and(|old| old.direct) {
        return Err("This profile already has a proxy".into());
    }
    let profile = Profile {
        id: old.map_or_else(new_id, |old| old.id.clone()),
        name: input.name.trim().into(),
        protocol: input.protocol,
        host: input.host.trim().into(),
        port: input.port,
        username: input.username,
        password: input.password.or_else(|| old.map(|old| old.password.clone())).unwrap_or_default(),
        direct: input.direct,
    };
    profile.check()?;
    Ok(profile)
}

fn new_id() -> String {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("p{stamp:x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proxies(config: Config) -> Proxies {
        let global = Connection::new(Some("http://127.0.0.1:1".into())).unwrap();
        let empty = Routes { config: Config::default(), global, off_since: None, profiles: BTreeMap::new() };
        Proxies(RwLock::new(empty.rebuild(config).unwrap()))
    }

    fn profile(id: &str) -> Profile {
        Profile { id: id.into(), name: id.into(), protocol: "socks5".into(), host: "127.0.0.1".into(), port: 1080, ..Profile::default() }
    }

    // With the main profile in place, tests never start the search for a local proxy
    fn profiles_mode(profiles: &[&str]) -> Config {
        let profiles = std::iter::once(Profile::main(None)).chain(profiles.iter().map(|id| profile(id))).collect();
        Config { mode: Some(Mode::Profiles), profiles, ..Config::default() }
    }

    fn proxy_of(proxies: &Proxies, provider: &str, key: &str) -> Option<String> {
        proxies.resolve(provider, key).proxy().map(str::to_owned)
    }

    fn input(direct: bool) -> ui::ProxyProfileInput {
        ui::ProxyProfileInput {
            id: Some(MAIN.into()), name: "Main".into(), protocol: "http".into(), host: "127.0.0.1".into(), port: 8080,
            username: String::new(), password: None, direct,
        }
    }

    #[test]
    fn account_route_beats_provider_route() {
        let mut config = profiles_mode(&["a", "b"]);
        config.assignments.insert("claude".into(), "a".into());
        config.assignments.insert("claude/k1".into(), "b".into());
        config.assignments.insert("grok".into(), "b".into());
        let proxies = proxies(config);
        let routes = proxies.0.read().unwrap();
        let address = |id: &str| Some(routes.profiles[id].1.gateway.address.clone());
        assert_eq!(proxy_of(&proxies, "claude", "k1"), address("b"));
        assert_eq!(proxy_of(&proxies, "claude", "k2"), address("a"));
        assert_eq!(proxy_of(&proxies, "grok", ""), address("b"));
        assert_eq!(proxy_of(&proxies, "zcode", "k1").as_deref(), Some("http://127.0.0.1:1"));
    }

    #[test]
    fn whole_app_defaults_to_main() {
        let proxies = proxies(profiles_mode(&[]));
        assert_eq!(proxies.settings().assignments["*"], MAIN);
    }

    #[test]
    fn other_modes_use_the_main_gateway() {
        let mut config = Config { mode: Some(Mode::Auto), profiles: vec![profile("a")], ..Config::default() };
        config.assignments.insert("claude".into(), "a".into());
        assert_eq!(proxy_of(&proxies(config), "claude", "k1").as_deref(), Some("http://127.0.0.1:1"));
    }

    #[test]
    fn assigned_profile_cannot_be_deleted() {
        let mut config = profiles_mode(&["a"]);
        config.assignments.insert("claude".into(), "a".into());
        let routes = proxies(config.clone()).0.into_inner().unwrap();
        config.profiles.retain(|profile| profile.id != "a");
        assert!(routes.rebuild(config).is_err());
    }

    #[test]
    fn recheck_after_a_long_pause_or_changed_routes() {
        let proxies = proxies(profiles_mode(&["a"]));
        let pause = |config: &Config, ago: u64| proxies.0.write().unwrap().off_since = Some((Instant::now() - Duration::from_secs(ago), config.clone()));
        let config = proxies.0.read().unwrap().config.clone();
        assert!(!proxies.recheck_due());
        pause(&config, 10);
        assert!(!proxies.recheck_due());
        pause(&config, 3 * 60);
        assert!(proxies.recheck_due());
        let mut other = config.clone();
        other.assignments.insert("claude".into(), "a".into());
        pause(&other, 10);
        assert!(proxies.recheck_due());
    }

    #[test]
    fn main_goes_direct_only_until_a_proxy_is_set() {
        let direct = Profile::main(None);
        assert!(edited(input(true), Some(&direct)).unwrap().direct);
        let set = edited(input(false), Some(&direct)).unwrap();
        assert_eq!(set.upstream(), Upstream::Proxy("http://127.0.0.1:8080".parse().unwrap()));
        assert!(edited(input(true), Some(&set)).is_err());
        assert!(edited(ui::ProxyProfileInput { id: None, ..input(true) }, None).is_err());
    }
}
