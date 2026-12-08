//! Headers the AI Studio page sends with every MakerSuiteService call.

use sha1::{Digest, Sha1};

use crate::Session;

pub(crate) const ORIGIN: &str = "https://aistudio.google.com";
/// The site's own public web key.
const API_KEY: &str = "AIzaSyDdP816MREB3SkjZO04QXbjsigfcI0GWOs";
/// Client flags the page sends; captured from a real session.
const EXT_BIN: &str = "CAESAUwwATgEQABQBGICVVNwAXgBkAEAmAEB";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `SAPISIDHASH <ts>_<sha1("<ts> <cookie> <origin>")>` for each of the three API cookies.
pub(crate) fn authorization(session: &Session, now_secs: u64) -> Result<String, String> {
    let pairs = [
        ("SAPISIDHASH", "SAPISID"),
        ("SAPISID1PHASH", "__Secure-1PAPISID"),
        ("SAPISID3PHASH", "__Secure-3PAPISID"),
    ];
    let mut out = Vec::new();
    for (label, cookie) in pairs {
        let value = session.cookie(cookie).ok_or("Google session has no API cookie; sign in again")?;
        let digest = Sha1::digest(format!("{now_secs} {value} {ORIGIN}").as_bytes());
        out.push(format!("{label} {now_secs}_{}", hex(&digest)));
    }
    Ok(out.join(" "))
}

pub(crate) fn headers(session: &Session, visit_id: &str, pro: bool, now_secs: u64) -> Result<Vec<(String, String)>, String> {
    let cookie = session.cookies.iter().map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>().join("; ");
    let mut headers: Vec<(String, String)> = [
        ("content-type", "application/json+protobuf"),
        ("x-user-agent", "grpc-web-javascript/0.1"),
        ("x-goog-api-key", API_KEY),
        ("x-goog-authuser", "0"),
        ("x-goog-ext-519733851-bin", EXT_BIN),
        ("accept-language", "en-US,en;q=0.9"),
        ("origin", ORIGIN),
        ("referer", "https://aistudio.google.com/"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    headers.push(("user-agent".into(), session.user_agent.clone()));
    headers.push(("x-aistudio-visit-id".into(), visit_id.to_owned()));
    headers.push(("authorization".into(), authorization(session, now_secs)?));
    headers.push(("cookie".into(), cookie));
    if pro {
        headers.push(("x-aistudio-g1-tier".into(), "TIER1".into()));
    }
    Ok(headers)
}
