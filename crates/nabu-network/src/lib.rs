mod config;
mod discovery;
mod relay;
pub use relay::{Gateway, Upstream, serve as serve_proxy};

pub use config::{Config, MAIN, Mode, Profile, load as load_config, save as save_config};

use std::sync::{LazyLock, OnceLock};

static AUTO: LazyLock<Option<String>> = LazyLock::new(discovery::resolve);
static GATEWAY: LazyLock<Gateway> = LazyLock::new(|| {
    Gateway::start(config::load().upstream()).expect("could not start the NabuCode proxy gateway")
});

static UPDATES: OnceLock<Gateway> = OnceLock::new();

/// The local proxy every part of the app goes through.
pub fn proxy_url() -> &'static str {
    &GATEWAY.address
}

/// The proxy of NabuCode's own updates: it keeps working while traffic is turned off.
pub fn updates_proxy_url() -> &'static str {
    &UPDATES.get_or_init(|| Gateway::start(config::load().open_upstream()).expect("could not start the NabuCode updates gateway")).address
}

/// The proxy found by the automatic mode; the server gets it from the app to skip the search.
pub fn upstream() -> Option<&'static str> {
    (config::load().mode() != Mode::Manual).then(|| AUTO.as_deref()).flatten()
}

/// What the automatic mode found; `Missing` when nothing.
pub fn auto() -> Upstream {
    Upstream::parse(AUTO.as_deref())
}

/// Takes a changed proxy.json; open connections keep their route.
pub fn reload() {
    let config = config::load();
    GATEWAY.set(config.upstream());
    if let Some(updates) = UPDATES.get() {
        updates.set(config.open_upstream());
    }
}

pub fn proxy_env() -> Vec<(&'static str, &'static str)> {
    let proxy = proxy_url();
    vec![
        ("HTTP_PROXY", proxy),
        ("HTTPS_PROXY", proxy),
        ("ALL_PROXY", proxy),
        ("http_proxy", proxy),
        ("https_proxy", proxy),
        ("all_proxy", proxy),
        ("NO_PROXY", "localhost,127.0.0.1,::1"),
        ("no_proxy", "localhost,127.0.0.1,::1"),
    ]
}

pub fn chromium_args() -> Vec<String> {
    vec![
        format!("--proxy-server={}", proxy_url()),
        "--disable-quic".into(),
        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp".into(),
        "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE 127.0.0.1, EXCLUDE [::1]".into(),
    ]
}

pub fn webview_args() -> String {
    let mut args = chromium_args();
    args.push("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection".into());
    args.into_iter()
        .map(|arg| {
            if arg.contains(' ') {
                format!("\"{arg}\"")
            } else {
                arg
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires curl and a running proxy with Internet access"]
    fn live_https_uses_detected_proxy() {
        assert!(super::upstream().is_some());
        for url in [
            "https://raw.githubusercontent.com/Koleso333/NabuCode/updates/stable.json",
            "https://fonts.googleapis.com/css2?family=Roboto",
        ] {
            let output = std::process::Command::new("curl")
                .args([
                    "--silent",
                    "--show-error",
                    "--fail",
                    "--max-time",
                    "20",
                    "--noproxy",
                    "",
                    "--proxy",
                    super::proxy_url(),
                    url,
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(!output.stdout.is_empty());
        }
    }
}
