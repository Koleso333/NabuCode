use super::{SavedAccount, Store};
use cookie::Cookie;
use ncore::rt::{BoxFuture, boxed};
use ncore::{HttpRequest, HttpResponse, Transport, TransportError};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct StoredCookie {
    pub name: String,
    pub value: String,
    pub path: String,
    pub domain: String,
    pub expires: Option<i64>,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

pub(super) fn header(cookies: &[StoredCookie], path: &str) -> String {
    let mut matching: Vec<_> = cookies
        .iter()
        .filter(|c| {
            c.expires.is_none_or(|at| at > now())
                && (path == c.path
                    || path.starts_with(&c.path)
                        && (c.path.ends_with('/')
                            || path.as_bytes().get(c.path.len()) == Some(&b'/')))
        })
        .collect();
    matching.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
    matching
        .iter()
        .map(|c| format!("{}={}", c.name, c.value))
        .collect::<Vec<_>>()
        .join("; ")
}

pub(super) fn import(raw: &str) -> Result<Vec<StoredCookie>, String> {
    if raw.len() > 65536 {
        return Err("Cookie input is too large".into());
    }
    let raw = raw.trim();
    let raw = raw.strip_prefix("Cookie:").unwrap_or(raw).trim();
    let raw = if raw.starts_with("sk-ant-") {
        format!("sessionKey={raw}")
    } else {
        raw.to_owned()
    };
    let mut cookies = Vec::new();
    for part in raw.split(';') {
        let parsed = Cookie::parse(part.trim().to_owned()).map_err(|_| "Invalid Cookie header")?;
        if parsed.name().is_empty()
            || parsed
                .name()
                .chars()
                .any(|c| !c.is_ascii_alphanumeric() && !"_-".contains(c))
            || parsed.value().chars().any(|c| c.is_control())
        {
            return Err("Invalid cookie name or value".into());
        }
        cookies.push(StoredCookie {
            name: parsed.name().into(),
            value: parsed.value().into(),
            path: "/".into(),
            domain: "claude.ai".into(),
            expires: None,
        });
    }
    if !cookies
        .iter()
        .any(|c| matches!(c.name.as_str(), "sessionKey" | "sessionKeyV3") && !c.value.is_empty())
    {
        return Err("Provide sessionKey/sessionKeyV3 or a complete Cookie header".into());
    }
    Ok(cookies)
}

pub(super) fn apply(saved: &mut SavedAccount, value: &str) -> bool {
    let Ok(cookie) = Cookie::parse(value.to_owned()) else {
        return false;
    };
    let domain = cookie
        .domain()
        .unwrap_or("claude.ai")
        .trim_start_matches('.');
    if domain != "claude.ai" {
        return false;
    }
    let path = cookie.path().unwrap_or("/");
    let expires = cookie
        .max_age()
        .map(|age| now().saturating_add(age.whole_seconds()))
        .or_else(|| cookie.expires_datetime().map(|at| at.unix_timestamp()));
    saved
        .cookies
        .retain(|c| !(c.name == cookie.name() && c.domain == domain && c.path == path));
    if expires.is_none_or(|at| at > now()) {
        saved.cookies.push(StoredCookie {
            name: cookie.name().into(),
            value: cookie.value().into(),
            domain: domain.into(),
            path: path.into(),
            expires,
        });
    }
    true
}

pub(super) struct CookieTransport {
    pub net: Arc<dyn Transport>,
    pub store: Arc<Store>,
}

impl Transport for CookieTransport {
    fn send(
        &self,
        mut request: HttpRequest,
    ) -> BoxFuture<'_, Result<HttpResponse, TransportError>> {
        boxed(async move {
            let url = reqwest::Url::parse(&request.url)
                .map_err(|_| TransportError::new("Invalid Claude Chat URL"))?;
            if url.scheme() != "https" || url.host_str() != Some("claude.ai") {
                return Err(TransportError::new(
                    "Claude Chat cookies cannot be sent to another origin",
                ));
            }
            let cookie = header(&self.store.current.lock().unwrap().cookies, url.path());
            request
                .headers
                .retain(|(name, _)| !name.eq_ignore_ascii_case("cookie"));
            request.headers.push(("cookie".into(), cookie));
            let response = self.net.send(request).await?;
            let mut saved = self.store.current.lock().unwrap();
            let mut changed = false;
            for (_, value) in response
                .headers
                .iter()
                .filter(|(name, _)| name.eq_ignore_ascii_case("set-cookie"))
            {
                changed |= apply(&mut saved, value);
            }
            if changed && self.store.file.credentials(&self.store.key).is_some() {
                let mut replaced = false;
                self.store
                    .file
                    .try_update(&self.store.key, |current| {
                        if current.credentials.generation == saved.generation {
                            current.credentials = saved.clone();
                            replaced = true;
                        }
                    })
                    .map_err(|_| {
                        TransportError::new("Could not save updated Claude Chat cookies")
                    })?;
                if !replaced {
                    return Err(TransportError::new(
                        "Claude Chat session was replaced during the request",
                    ));
                }
            }
            Ok(response)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cookies_expire_rotate_and_obey_paths() {
        let mut saved = SavedAccount {
            quota: Vec::new(),
            limited_until: None,
            generation: "test".into(),
            cookies: import("sessionKey=test; lastActiveOrg=org").unwrap(),
            organization: "org".into(),
        };
        assert!(apply(
            &mut saved,
            "sessionKey=test; Path=/; Max-Age=3600; Secure; HttpOnly"
        ));
        assert!(
            saved
                .cookies
                .iter()
                .find(|c| c.name == "sessionKey")
                .unwrap()
                .expires
                .unwrap()
                > now()
        );
        assert!(!apply(&mut saved, "stolen=x; Domain=example.com"));
        apply(&mut saved, "scoped=x; Path=/api/chat; Max-Age=600");
        assert!(!header(&saved.cookies, "/api/chats").contains("scoped="));
        assert!(header(&saved.cookies, "/api/chat/next").contains("scoped=x"));
        apply(&mut saved, "sessionKey=; Path=/; Max-Age=0");
        assert!(!header(&saved.cookies, "/").contains("sessionKey="));
        assert!(import("sessionKey=x\r\nInjected: x").is_err());
    }
}
