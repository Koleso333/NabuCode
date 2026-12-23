//! A failed request as the person sees it: a reason, the provider's words and everything it sent.

use std::sync::LazyLock;

use nabu_protocol::{ErrorData, ErrorDetails, ErrorReason, MessageError, RefusedAccount};
use nabu_route::{Error, ErrorKind};
use regex::Regex;

/// Longer answers, e.g. whole HTML pages, are cut.
const BODY_LIMIT: usize = 16 * 1024;

const SECRET_FIELDS: &str = "access_?token|refresh_?token|id_?token|api_?key|authorization|(?:set-)?cookie|password|client_?secret|secret|session_?key";

static SECRETS: LazyLock<[Regex; 3]> = LazyLock::new(|| {
    [
        Regex::new(&format!(r#"(?i)("(?:{SECRET_FIELDS})"\s*:\s*")(?:[^"\\]|\\.)+"#)),
        Regex::new(r"(?i)(\bbearer\s+)[\w.~+/=-]{8,}"),
        Regex::new(r"()(?:\bsk-[\w-]{12,}|\bya29\.[\w-]+|\bAIza[\w-]{30,}|\beyJ[\w-]{8,}\.[\w-]+\.[\w-]*|\b1//[\w-]{20,})"),
    ]
    .map(|pattern| pattern.expect("valid pattern"))
});

pub(crate) fn redact(text: &str) -> String {
    SECRETS.iter().fold(text.to_owned(), |text, secret| secret.replace_all(&text, "$1[hidden]").into_owned())
}

/// The body for the person: no secrets, no SSE framing, not endless.
fn body_of(raw: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(raw);
    let data: Vec<&str> = text.lines().filter_map(|line| line.strip_prefix("data:")).map(str::trim_start).collect();
    let text = redact(if data.is_empty() { text.trim().to_owned() } else { data.join("\n") }.as_str());
    if text.len() <= BODY_LIMIT {
        return (!text.is_empty()).then_some(text);
    }
    let end = text.floor_char_boundary(BODY_LIMIT);
    Some(format!("{}\n… +{} B", &text[..end], text.len() - end))
}

fn reason_of(kind: ErrorKind) -> ErrorReason {
    match kind {
        ErrorKind::InvalidRequest => ErrorReason::Invalid,
        ErrorKind::Auth => ErrorReason::Auth,
        ErrorKind::Billing => ErrorReason::Billing,
        ErrorKind::PermissionDenied => ErrorReason::Permission,
        ErrorKind::NotFound => ErrorReason::NotFound,
        ErrorKind::RequestTooLarge => ErrorReason::TooLarge,
        ErrorKind::RateLimited => ErrorReason::Limit,
        ErrorKind::Overloaded => ErrorReason::Overloaded,
        ErrorKind::Server => ErrorReason::Server,
        ErrorKind::Timeout => ErrorReason::Timeout,
        ErrorKind::Blocked => ErrorReason::Blocked,
        ErrorKind::Conflict | ErrorKind::Other => ErrorReason::Other,
    }
}

pub(super) fn error_of(error: Error) -> MessageError {
    let mut details = ErrorDetails::default();
    let (name, message) = match error {
        Error::Cancelled => return plain("MessageAbortedError", "Aborted"),
        Error::Provider(e) => {
            details.reason = reason_of(e.kind);
            details.status = e.status;
            details.code = e.code;
            details.request_id = e.request_id;
            details.body = body_of(&e.raw);
            ("APIError", e.message)
        }
        Error::Transport(e) => {
            details.reason = if e.cut { ErrorReason::Cut } else { ErrorReason::Network };
            details.request_id = e.request_id;
            details.body = e.last.as_deref().and_then(body_of);
            ("UnknownError", e.message)
        }
        Error::Config(m) => return plain("UnknownError", &m),
        Error::Plugin { message, .. } => ("UnknownError", message),
        other => ("UnknownError", other.to_string()),
    };
    MessageError { name: name.into(), data: ErrorData { message: redact(&message), details: Some(details) } }
}

/// The request was not sent: none of the accounts could take it.
pub(super) fn no_account(message: &str, accounts: Vec<RefusedAccount>) -> MessageError {
    let details = ErrorDetails { reason: ErrorReason::NoAccount, accounts, ..ErrorDetails::default() };
    MessageError { name: "UnknownError".into(), data: ErrorData { message: redact(message), details: Some(details) } }
}

/// The provider ended the reply itself because of its filter.
pub(super) fn filtered() -> MessageError {
    let details = ErrorDetails { reason: ErrorReason::Blocked, ..ErrorDetails::default() };
    let message = "The provider's content filter stopped the reply".into();
    MessageError { name: "APIError".into(), data: ErrorData { message, details: Some(details) } }
}

pub(super) fn plain(name: &str, message: &str) -> MessageError {
    MessageError { name: name.into(), data: ErrorData { message: message.into(), details: None } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nabu_route::testing::{Format, TransportError};

    #[test]
    fn the_whole_answer_stays_but_secrets_do_not() {
        let raw = r#"{"error":{"type":"overloaded_error","message":"busy"},"access_token":"abc\"def","note":"Bearer abcdefghijkl and sk-ant-REDACTED"}"#;
        let mut error = nabu_route::ProviderError::parse(Format::AnthropicMessages, Some(529), raw.as_bytes().to_vec().into());
        error.request_id = Some("req_1".into());
        let data = error_of(Error::Provider(error)).data;
        let details = data.details.unwrap();
        assert_eq!((data.message.as_str(), details.reason, details.status), ("busy", ErrorReason::Overloaded, Some(529)));
        assert_eq!(details.request_id.as_deref(), Some("req_1"));
        let body = details.body.unwrap();
        assert!(body.contains("overloaded_error"));
        for secret in ["abc", "def", "sk-ant"] {
            assert!(!body.contains(secret), "{secret} in {body}");
        }
    }

    #[test]
    fn a_cut_stream_shows_the_last_thing_sent() {
        let mut error = TransportError::cut("stream ended before the response was complete");
        error.last = Some(b"data: {\"candidates\":[]}\r\n\r\n"[..].into());
        let details = error_of(Error::Transport(error)).data.details.unwrap();
        assert_eq!((details.reason, details.body.as_deref()), (ErrorReason::Cut, Some(r#"{"candidates":[]}"#)));
        let details = error_of(Error::Transport(TransportError::new("reset"))).data.details.unwrap();
        assert_eq!((details.reason, details.body), (ErrorReason::Network, None));
    }

    #[test]
    fn a_long_answer_is_cut_on_a_character() {
        let body = body_of("я".repeat(BODY_LIMIT).as_bytes()).unwrap();
        assert!(body.len() < BODY_LIMIT + 32 && body.ends_with(" B"));
    }
}
