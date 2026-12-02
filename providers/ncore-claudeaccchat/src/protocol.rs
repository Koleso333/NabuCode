use crate::Credentials;
use bytes::Bytes;
use futures_util::StreamExt;
use ncore::{HttpRequest, HttpResponse, Transport, TransportError};
use serde_json::{Value, json};

pub const BASE: &str = "https://claude.ai";
pub const INTEGRATION: &str = "nabu_claudeaccchat";
pub const LIMIT: usize = 4 * 1024 * 1024;

pub fn err(message: impl Into<String>) -> TransportError {
    TransportError::new(message)
}

pub fn normalize(value: &Value) -> Value {
    match value {
        Value::Object(object) => Value::Object(
            object
                .iter()
                .filter(|(k, _)| k.as_str() != "cache_control")
                .map(|(k, v)| (k.clone(), normalize(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(normalize).collect()),
        _ => value.clone(),
    }
}

pub fn content(value: &Value) -> Value {
    let normalized = normalize(value);
    if let Some(text) = normalized.as_str() {
        return json!([{"type":"text","text":text}]);
    }
    let Some(items) = normalized.as_array() else {
        return normalized;
    };
    json!(
        items
            .iter()
            .filter(|block| {
                !(block["type"] == "text" && block["text"] == ""
                    || block["type"] == "thinking"
                        && block["thinking"] == ""
                        && block["signature"].as_str().unwrap_or("").is_empty())
            })
            .map(|block| {
                let mut block = block.clone();
                if block["type"] == "thinking" && block["signature"] == "" {
                    block.as_object_mut().unwrap().remove("signature");
                }
                block
            })
            .collect::<Vec<_>>()
    )
}

pub fn user_text(message: &Value) -> Result<String, TransportError> {
    if message["role"] != "user" {
        return Err(err("expected one new user message"));
    }
    if let Some(text) = message["content"].as_str() {
        return Ok(text.into());
    }
    let blocks = message["content"]
        .as_array()
        .ok_or_else(|| err("invalid user content"))?;
    let mut text = String::new();
    for block in blocks {
        if block["type"] != "text" {
            return Err(err(
                "ClaudeAccChat currently supports text user content only",
            ));
        }
        text.push_str(
            block["text"]
                .as_str()
                .ok_or_else(|| err("invalid text content"))?,
        );
    }
    Ok(text)
}

pub fn system_text(system: &Value) -> Result<String, TransportError> {
    if let Some(text) = system.as_str() {
        return Ok(text.into());
    }
    let blocks = system
        .as_array()
        .ok_or_else(|| err("invalid system instructions"))?;
    let mut texts = vec![];
    for block in blocks {
        if block["type"] != "text" {
            return Err(err("only text system instructions are supported"));
        }
        texts.push(
            block["text"]
                .as_str()
                .ok_or_else(|| err("invalid system text"))?,
        );
    }
    Ok(texts.join("\n\n"))
}

pub fn tools(request: &Value) -> Result<Vec<Value>, TransportError> {
    if request["tool_choice"]["type"] == "none" {
        return Ok(vec![]);
    }
    if !request["tool_choice"].is_null() && request["tool_choice"]["type"] != "auto" {
        return Err(err("ClaudeAccChat supports auto/none tool choice only"));
    }
    let mut names = std::collections::HashSet::new();
    let mut out = vec![];
    if let Some(tools) = request["tools"].as_array() {
        for tool in tools {
            let name = tool["name"]
                .as_str()
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 128
                        && s.chars()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                })
                .ok_or_else(|| err("invalid tool name"))?;
            if !names.insert(name) {
                return Err(err("duplicate tool name"));
            }
            if !tool["input_schema"].is_object() {
                return Err(err("only function tools with input_schema are supported"));
            }
            out.push(json!({"name":name,"description":tool["description"].as_str().unwrap_or(name),"input_schema":normalize(&tool["input_schema"]),"integration_name":INTEGRATION,"is_mcp_app":false}));
        }
    }
    Ok(out)
}

pub fn request(creds: &Credentials, method: &str, path: &str, body: Option<Value>) -> HttpRequest {
    HttpRequest { method: method.into(), url: format!("{BASE}{path}"), headers: vec![
        ("cookie".into(), creds.cookie.clone()), ("content-type".into(), "application/json".into()),
        ("user-agent".into(), "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Claude/6.28899.6 Chrome/154.0.0.0 Electron/45.3.3 Safari/537.36".into()),
        ("accept".into(), "*/*".into()), ("accept-language".into(), "en-US,en;q=0.9".into()),
        ("anthropic-client-platform".into(), "desktop_app".into()),
        ("anthropic-client-app".into(), "com.anthropic.claudefordesktop".into()),
        ("anthropic-client-version".into(), "6.28899.6".into()),
        ("origin".into(), BASE.into()), ("referer".into(), format!("{BASE}/new")),
    ], body: body.map(|v| Bytes::from(v.to_string())).unwrap_or_default() }
}

pub async fn read(mut response: HttpResponse) -> Result<Bytes, TransportError> {
    let mut out = Vec::new();
    while let Some(part) = response.body.next().await {
        let part = part?;
        if out.len() + part.len() > LIMIT {
            return Err(err("Claude Chat response exceeds size limit"));
        }
        out.extend_from_slice(&part);
    }
    Ok(out.into())
}

pub async fn checked(
    net: &dyn Transport,
    req: HttpRequest,
) -> Result<HttpResponse, TransportError> {
    let response = net
        .send(req)
        .await
        .map_err(|_| err("Claude Chat transport failed"))?;
    if !(200..300).contains(&response.status) {
        let status = response.status;
        let html = response
            .header("content-type")
            .is_some_and(|v| v.contains("text/html"));
        let body = read(response).await.unwrap_or_default();
        let value: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let code = value["error"]["details"]["error_code"]
            .as_str()
            .unwrap_or("");
        if code == "account_session_invalid" || status == 401 {
            return Err(err(
                "Claude Chat session expired or was revoked; import cookies again",
            ));
        }
        if status == 403 && html {
            return Err(err(
                "Claude Chat requires a browser security check; the session was not marked expired",
            ));
        }
        return Err(err(format!(
            "Claude Chat returned HTTP {}; request was not automatically retried",
            status
        )));
    }
    Ok(response)
}

pub fn frame(value: Value) -> Bytes {
    Bytes::from(format!(
        "event: {}\ndata: {value}\n\n",
        value["type"].as_str().unwrap_or("message")
    ))
}

pub fn generation_error(status: Option<u16>, value: &Value) -> Value {
    let kind = value["error"]["type"]
        .as_str()
        .or_else(|| value["type"].as_str())
        .unwrap_or("");
    let kind = match kind {
        "rate_limit_error" | "usage_limit" | "usage_limit_error" => "rate_limit_error",
        "overloaded_error" => "overloaded_error",
        "authentication_error" => "authentication_error",
        "invalid_request_error" => "invalid_request_error",
        "permission_error" => "permission_error",
        "not_found_error" => "not_found_error",
        _ if status == Some(429) => "rate_limit_error",
        _ if status == Some(401) => "authentication_error",
        _ if status == Some(403) => "permission_error",
        _ if status == Some(404) => "not_found_error",
        _ if status.is_some_and(|s| (400..500).contains(&s)) => "invalid_request_error",
        _ => "api_error",
    };
    let upstream = value["error"]["message"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('<'));
    let message = if kind == "rate_limit_error" {
        "Claude Chat account reached its usage limit".to_owned()
    } else if let Some(text) = upstream {
        text.chars().take(500).collect()
    } else {
        "Claude Chat rejected generation".to_owned()
    };
    let mut error = json!({"type": kind, "message": message});
    if value["error"]["details"].is_object() {
        error["details"] = value["error"]["details"].clone();
    }
    json!({"type": "error", "error": error})
}

pub async fn checked_generation(
    net: &dyn Transport,
    req: HttpRequest,
) -> Result<HttpResponse, ncore::Error> {
    let response = net
        .send(req)
        .await
        .map_err(|_| crate::failure("Claude Chat transport failed"))?;
    if (200..300).contains(&response.status) {
        return Ok(response);
    }
    let status = response.status;
    let html = response
        .header("content-type")
        .is_some_and(|v| v.contains("text/html"));
    let bytes = read(response).await.map_err(crate::failure)?;
    let raw: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let error = if status == 403 && html {
        generation_error(
            Some(status),
            &json!({"error":{"type":"permission_error","message":"Claude Chat requires a browser security check; the session was not marked expired"}}),
        )
    } else if status == 401
        && raw["error"]["message"]
            .as_str()
            .is_none_or(|s| s.trim().is_empty())
    {
        generation_error(
            Some(status),
            &json!({"error":{"type":"authentication_error","message":"Claude Chat session expired or was revoked; import cookies again"}}),
        )
    } else {
        generation_error(Some(status), &raw)
    };
    Err(ncore::Error::Provider(ncore::core::ProviderError::parse(
        ncore::Format::AnthropicMessages,
        Some(status),
        Bytes::from(error.to_string()),
    )))
}
