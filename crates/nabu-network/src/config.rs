use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::relay::Upstream;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Auto,
    Manual,
    Profiles,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Older versions read only this flag; files without `mode` take it from here
    pub manual: bool,
    pub mode: Option<Mode>,
    pub host: String,
    pub port: u16,
    pub profiles: Vec<Profile>,
    /// "*", a provider or "provider/account key" to a profile id; the most specific wins
    pub assignments: BTreeMap<String, String>,
    /// Cuts off all external traffic except NabuCode's own updates
    pub blocked: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// "http", "https" or "socks5"
    pub protocol: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    /// Only the main profile, until a proxy is set in it: traffic goes direct
    pub direct: bool,
}

/// The profile everything without its own goes through; it can be renamed but not deleted.
pub const MAIN: &str = "main";

impl Profile {
    /// The main profile with the proxy NabuCode found, or direct without one.
    pub fn main(found: Option<&Url>) -> Self {
        let empty = Self { id: MAIN.into(), name: "Main".into(), direct: true, ..Self::default() };
        let Some(url) = found.filter(|url| url.host_str().is_some() && url.port_or_known_default().is_some()) else { return empty };
        let decode = |value: &str| percent_encoding::percent_decode_str(value).decode_utf8_lossy().into_owned();
        Self {
            protocol: if url.scheme() == "socks5h" { "socks5".into() } else { url.scheme().into() },
            host: url.host_str().unwrap_or_default().trim_matches(['[', ']']).into(),
            port: url.port_or_known_default().unwrap_or_default(),
            username: decode(url.username()),
            password: url.password().map(decode).unwrap_or_default(),
            direct: false,
            ..empty
        }
    }

    pub fn check(&self) -> Result<(), String> {
        if self.direct && self.id != MAIN {
            return Err("Only the main profile goes direct".into());
        }
        if self.direct && self.name.trim().is_empty() {
            return Err("Check the name".into());
        }
        if !self.direct {
            self.url()?;
        }
        Ok(())
    }

    pub fn upstream(&self) -> Upstream {
        if self.direct { Upstream::Direct } else { self.url().map_or(Upstream::Missing, Upstream::Proxy) }
    }

    pub fn url(&self) -> Result<Url, String> {
        if self.name.trim().is_empty() || self.port == 0 || !matches!(self.protocol.as_str(), "http" | "https" | "socks5") {
            return Err("Check the name, protocol and port".into());
        }
        let host = self.host.trim().trim_matches(['[', ']']);
        if host.is_empty() || host.contains(['/', '@', '?', '#', '\\', ' ']) {
            return Err("Enter the host without protocol or port".into());
        }
        let host = if host.contains(':') { format!("[{host}]") } else { host.into() };
        let mut url = Url::parse(&format!("{}://{host}:{}", self.protocol, self.port)).map_err(|_| "Invalid address")?;
        url.set_username(&self.username).map_err(|_| "Invalid username")?;
        if !self.password.is_empty() {
            url.set_password(Some(&self.password)).map_err(|_| "Invalid password")?;
        }
        Ok(url)
    }
}

impl Config {
    pub fn mode(&self) -> Mode {
        self.mode.unwrap_or(if self.manual { Mode::Manual } else { Mode::Auto })
    }

    /// None when the manual address is empty or invalid.
    pub(crate) fn url(&self) -> Option<String> {
        let host = self.host.trim();
        let host = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host.to_owned()
        };
        let url = format!("http://{host}:{}", self.port);
        (self.port != 0 && crate::discovery::valid(&url)).then_some(url)
    }

    /// Profiles mode always has the main profile and every assignment names a profile; older "auto" and "direct" ones go.
    pub fn ensure_main(&mut self, found: impl FnOnce() -> Option<Url>) {
        self.assignments.retain(|_, id| id != "auto" && id != "direct");
        if self.mode() != Mode::Profiles {
            return;
        }
        if !self.profiles.iter().any(|profile| profile.id == MAIN) {
            self.profiles.insert(0, Profile::main(found().as_ref()));
        }
        self.assignments.entry("*".into()).or_insert_with(|| MAIN.into());
    }

    /// Where traffic of the whole app goes in this mode.
    pub fn upstream(&self) -> Upstream {
        if self.blocked { Upstream::Blocked } else { self.open_upstream() }
    }

    /// The route as if traffic were on; only updates of NabuCode itself take it.
    pub(crate) fn open_upstream(&self) -> Upstream {
        match self.mode() {
            Mode::Auto => crate::auto(),
            Mode::Manual => Upstream::parse(self.url().as_deref()),
            Mode::Profiles => self.route(self.assignments.get("*").map_or(MAIN, String::as_str)),
        }
    }

    /// The profile of an assignment; a missing one refuses traffic rather than leaking it.
    pub fn route(&self, id: &str) -> Upstream {
        self.profiles.iter().find(|profile| profile.id == id).map_or(Upstream::Missing, Profile::upstream)
    }
}

/// Same folder rule as the server's: `NABUCODE_HOME`, else `~/.nabucode`.
fn file() -> Option<PathBuf> {
    let home = std::env::var_os("NABUCODE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .map(|home| PathBuf::from(home).join(".nabucode"))
        })?;
    Some(home.join("proxy.json"))
}

pub fn load() -> Config {
    file()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save(config: &Config) -> Result<(), String> {
    let mut config = config.clone();
    config.manual = config.mode() == Mode::Manual;
    let config = &config;
    let path = file().ok_or("home folder not found")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let text = serde_json::to_string_pretty(config).map_err(|error| error.to_string())?;
    std::fs::write(path, text).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(host: &str, port: u16) -> Config {
        Config { manual: true, host: host.into(), port, ..Config::default() }
    }

    #[test]
    fn builds_urls_for_hosts_and_ipv6() {
        assert_eq!(
            config("127.0.0.1", 16400).url().as_deref(),
            Some("http://127.0.0.1:16400")
        );
        assert_eq!(
            config(" ::1 ", 16400).url().as_deref(),
            Some("http://[::1]:16400")
        );
    }

    #[test]
    fn empty_host_or_port_gives_no_url() {
        assert!(config("", 16400).url().is_none());
        assert!(config("127.0.0.1", 0).url().is_none());
        assert!(config("bad host", 80).url().is_none());
    }

    #[test]
    fn old_files_keep_their_mode() {
        let manual: Config = serde_json::from_str(r#"{"manual":true,"host":"127.0.0.1","port":1}"#).unwrap();
        let auto: Config = serde_json::from_str(r#"{"manual":false}"#).unwrap();
        assert_eq!(manual.mode(), Mode::Manual);
        assert_eq!(auto.mode(), Mode::Auto);
    }

    #[test]
    fn main_takes_the_found_proxy() {
        let found = Url::parse("socks5h://me:p%40ss@127.0.0.1:10808").unwrap();
        let main = Profile::main(Some(&found));
        assert_eq!((main.protocol.as_str(), main.host.as_str(), main.port, main.password.as_str(), main.direct), ("socks5", "127.0.0.1", 10808, "p@ss", false));
        assert_eq!(Profile::main(None).upstream(), Upstream::Direct);
    }

    #[test]
    fn profiles_mode_gets_main_and_drops_old_choices() {
        let mut config = Config { mode: Some(Mode::Profiles), ..Config::default() };
        config.assignments.insert("*".into(), "auto".into());
        config.assignments.insert("claude".into(), "direct".into());
        config.ensure_main(|| None);
        assert_eq!(config.profiles[0].id, MAIN);
        assert_eq!(config.assignments, [("*".to_string(), MAIN.to_string())].into());
        assert_eq!(config.upstream(), Upstream::Direct);
    }

    #[test]
    fn only_main_goes_direct() {
        let other = Profile { id: "p1".into(), name: "p1".into(), direct: true, ..Profile::default() };
        assert!(other.check().is_err());
        assert!(Profile::main(None).check().is_ok());
    }

    #[test]
    fn blocked_traffic_keeps_the_route_for_updates() {
        let mut config = Config { mode: Some(Mode::Profiles), blocked: true, ..Config::default() };
        config.ensure_main(|| None);
        assert_eq!(config.upstream(), Upstream::Blocked);
        assert_eq!(config.open_upstream(), Upstream::Direct);
    }

    #[test]
    fn missing_profile_refuses_traffic() {
        assert_eq!(Config::default().route("gone"), Upstream::Missing);
    }
}
