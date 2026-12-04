use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub manual: bool,
    pub host: String,
    pub port: u16,
}

impl Config {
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
        Config {
            manual: true,
            host: host.into(),
            port,
        }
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
}
