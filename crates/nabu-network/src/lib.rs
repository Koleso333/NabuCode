mod config;
mod discovery;
mod relay;
pub use relay::serve as serve_proxy;

pub use config::{Config, load as load_config, save as save_config};

use std::sync::LazyLock;

static UPSTREAM: LazyLock<Option<String>> = LazyLock::new(discovery::resolve);
static GATEWAY: LazyLock<String> = LazyLock::new(|| {
    relay::start(UPSTREAM.clone()).expect("could not start the NabuCode proxy gateway")
});

pub fn proxy_url() -> &'static str {
    &GATEWAY
}

pub fn upstream() -> Option<&'static str> {
    UPSTREAM.as_deref()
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
