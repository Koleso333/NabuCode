use std::collections::HashMap;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::consts::{
    Family, GEMINI_SKIP_SIGNATURE, MIN_SIGNATURE_LEN, family, is_thinking, masked_system_text,
};
use crate::schema;

/// Model and method taken from a Gemini path like `/v1beta/models/m:streamGenerateContent?alt=sse`.
pub fn parse_gemini_url(url: &str) -> Option<(String, String)> {
    let path = url.split('?').next()?;
    let tail = &path[path.find("/models/")? + "/models/".len()..];
    let (model, method) = tail.split_once(':')?;
    Some((model.to_owned(), method.to_owned()))
}

fn obj(v: &mut Value) -> &mut Map<String, Value> {
    if !v.is_object() {
        *v = Value::Object(Map::new());
    }
    v.as_object_mut().expect("object")
}

fn sanitize_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect()
}

/// Account-independent rewrite of a Gemini request for Cloud Code.
pub fn prepare(body: &mut Value, model: &str, gemini_cap: Option<u64>) {
    let fam = family(model);
    let root = obj(body);
    fix_contents(root, fam);
    fix_tools(root);
    fix_generation(root, model, fam, gemini_cap);
    inject_system(root);
}

fn sig_ok(part: &Map<String, Value>) -> bool {
    part.get("thoughtSignature")
        .and_then(Value::as_str)
        .is_some_and(|s| s.len() >= MIN_SIGNATURE_LEN)
}

fn empty_text(p: &Map<String, Value>, fam: Family) -> bool {
    p.get("text").and_then(Value::as_str) == Some("")
        && p.get("thought").and_then(Value::as_bool) != Some(true)
        && (fam == Family::Claude || !p.contains_key("thoughtSignature"))
}

// Drops empty texts and unsigned thoughts, signs Gemini function calls, fills empty turns.
fn fix_contents(root: &mut Map<String, Value>, fam: Family) {
    let Some(Value::Array(contents)) = root.get_mut("contents") else {
        return;
    };
    for c in contents.iter_mut() {
        let Value::Object(c) = c else { continue };
        let is_model = c.get("role").and_then(Value::as_str) == Some("model");
        let parts = c.entry("parts").or_insert_with(|| json!([]));
        if let Value::Array(parts) = parts {
            parts.retain(|p| p.as_object().is_none_or(|p| !empty_text(p, fam)));
            if is_model {
                parts.retain(|p| {
                    let Value::Object(p) = p else { return true };
                    p.get("thought").and_then(Value::as_bool) != Some(true) || sig_ok(p)
                });
                // Claude has no use for Gemini's skip placeholder and rejects it.
                if fam == Family::Claude {
                    for p in parts.iter_mut() {
                        if let Value::Object(p) = p
                            && p.get("thoughtSignature").and_then(Value::as_str) == Some(GEMINI_SKIP_SIGNATURE)
                        {
                            p.remove("thoughtSignature");
                        }
                    }
                }
                if fam == Family::Gemini {
                    for p in parts.iter_mut() {
                        if let Value::Object(p) = p
                            && p.contains_key("functionCall")
                            && !p.contains_key("thoughtSignature")
                        {
                            p.insert("thoughtSignature".into(), json!(GEMINI_SKIP_SIGNATURE));
                        }
                    }
                }
            }
            if parts.is_empty() {
                parts.push(json!({"text": "."}));
            }
        }
    }
}

fn fix_tools(root: &mut Map<String, Value>) {
    let mut any = false;
    if let Some(Value::Array(tools)) = root.get_mut("tools") {
        for tool in tools.iter_mut() {
            let Some(Value::Array(decls)) = tool.get_mut("functionDeclarations") else {
                continue;
            };
            for (i, d) in decls.iter_mut().enumerate() {
                let d = obj(d);
                let raw = d
                    .remove("parametersJsonSchema")
                    .or_else(|| d.remove("parameters"))
                    .unwrap_or_else(|| json!({"type": "object"}));
                d.insert("parameters".into(), schema::clean(&raw));
                let name = d
                    .get("name")
                    .and_then(Value::as_str)
                    .map(sanitize_name)
                    .unwrap_or_else(|| format!("tool-{i}"));
                d.insert("name".into(), json!(name));
                d.entry("description").or_insert_with(|| json!(""));
                any = true;
            }
        }
    }
    if any && !root.contains_key("toolConfig") {
        root.insert(
            "toolConfig".into(),
            json!({"functionCallingConfig": {"mode": "VALIDATED"}}),
        );
    }
}

// Cloud Code wants maxOutputTokens strictly above the thinking budget.
fn fix_generation(root: &mut Map<String, Value>, model: &str, fam: Family, cap: Option<u64>) {
    let gc = obj(root.entry("generationConfig").or_insert_with(|| json!({})));
    let max = |gc: &Map<String, Value>| {
        gc.get("maxOutputTokens")
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    if is_thinking(model) {
        let tc = obj(gc.entry("thinkingConfig").or_insert_with(|| json!({})));
        tc.entry("includeThoughts").or_insert(json!(true));
        if fam == Family::Claude
            && !tc.contains_key("thinkingBudget")
            && let Some(level) = tc.remove("thinkingLevel")
        {
            let budget = match level.as_str().unwrap_or("").to_ascii_uppercase().as_str() {
                "MINIMAL" | "LOW" => 1024,
                "MEDIUM" => 8192,
                _ => 24576,
            };
            tc.insert("thinkingBudget".into(), json!(budget));
        }
        if !tc.contains_key("thinkingLevel") && !tc.contains_key("thinkingBudget") {
            tc.insert(
                "thinkingBudget".into(),
                json!(if fam == Family::Gemini { 8192 } else { 24576 }),
            );
        }
        let budget = tc.get("thinkingBudget").and_then(Value::as_i64);
        if let Some(budget) = budget.filter(|b| *b >= 0) {
            let budget = if fam == Family::Gemini {
                cap.map_or(budget as u64, |cap| {
                    (budget as u64).min(cap.saturating_sub(1))
                })
            } else {
                budget as u64
            };
            gc.get_mut("thinkingConfig").expect("thinking config")["thinkingBudget"] =
                json!(budget);
            if max(gc) <= budget {
                let room = if fam == Family::Claude { 8192 } else { 1 };
                gc.insert("maxOutputTokens".into(), json!(budget.saturating_add(room)));
            }
        }
        if fam == Family::Claude && model.eq_ignore_ascii_case("claude-opus-4-6-thinking") {
            gc.insert("maxOutputTokens".into(), json!(max(gc).max(57344)));
        }
    }
    if fam == Family::Gemini
        && let Some(cap) = cap
        && max(gc) > cap
    {
        gc.insert("maxOutputTokens".into(), json!(cap));
    }
}

fn inject_system(root: &mut Map<String, Value>) {
    let mut parts = vec![json!({"text": masked_system_text()})];
    if let Some(Value::Array(existing)) = root.get("systemInstruction").and_then(|s| s.get("parts"))
    {
        parts.extend(
            existing
                .iter()
                .filter(|p| {
                    p.get("text")
                        .and_then(Value::as_str)
                        .is_some_and(|t| !t.is_empty())
                })
                .cloned(),
        );
    }
    root.insert(
        "systemInstruction".into(),
        json!({"role": "user", "parts": parts}),
    );
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Session id in the CLI's form, a signed int64: one per conversation on one account keeps the cache warm.
pub fn session_id(email: &str, conversation: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in format!("{email}{conversation}").bytes() {
        hash = (hash ^ byte as u64).wrapping_mul(0x100000001b3);
    }
    (hash as i64).to_string()
}

/// Key of a conversation: the same for every request that continues it.
pub fn conversation(body: &Value) -> String {
    hex(&Sha256::digest(first_user_text(body).as_bytes()))[..32].to_owned()
}

fn first_user_text(body: &Value) -> String {
    body.get("contents")
        .and_then(Value::as_array)
        .and_then(|cs| {
            cs.iter()
                .find(|c| c.get("role").and_then(Value::as_str).unwrap_or("user") == "user")
        })
        .and_then(|c| c.get("parts"))
        .and_then(Value::as_array)
        .map(|ps| {
            ps.iter()
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect::<String>()
        })
        .unwrap_or_default()
}

pub fn uuid4() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("system randomness");
    uuid_of(b)
}

fn uuid_of(mut b: [u8; 16]) -> String {
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex(&b);
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// Uuid that stays the same for every request of a conversation.
fn stable_uuid(kind: &str, conversation: &str) -> String {
    let digest = Sha256::digest(format!("{kind}:{conversation}").as_bytes());
    uuid_of(digest[..16].try_into().expect("16 bytes"))
}

/// `gemini-4-neon` with level XHIGH → `gemini-4-neon-xhigh`; without a known level medium.
pub fn leveled_model(model: &str, body: &Value, levels: &HashMap<String, Vec<String>>) -> String {
    let Some(known) = levels.get(model) else {
        return model.to_owned();
    };
    let asked = body["generationConfig"]["thinkingConfig"]["thinkingLevel"]
        .as_str()
        .map(str::to_ascii_lowercase);
    let level = asked
        .filter(|l| known.contains(l))
        .or_else(|| known.iter().find(|l| *l == "medium").cloned())
        .or_else(|| known.last().cloned());
    match level {
        Some(level) => format!("{model}-{level}"),
        None => model.to_owned(),
    }
}

/// Wraps a prepared Gemini request into the Cloud Code envelope, fields in the CLI's order.
pub fn envelope(mut google: Value, model: &str, project: &str, session: &str, conversation: &str) -> Value {
    let trajectory = stable_uuid("trajectory", conversation);
    let step = google["contents"].as_array().map_or(1, |c| c.len().max(1));
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let agent = stable_uuid("agent", conversation);
    let request = obj(&mut google);
    request.insert("sessionId".into(), json!(session));
    request.insert(
        "labels".into(),
        json!({"last_step_index": (step - 1).to_string(), "trajectory_id": trajectory}),
    );
    json!({
        "project": project,
        "requestId": format!("agent/{agent}/{millis}/{trajectory}/{step}"),
        "request": google,
        "model": model,
        "userAgent": "antigravity",
        "requestType": "agent",
    })
}

/// Joins the SSE answer into the reply `generateContent` would give, still wrapped in `response`.
pub fn join_stream(raw: &[u8]) -> Value {
    let mut parts: Vec<Value> = Vec::new();
    let mut reply = Map::new();
    let mut finish = None;
    for line in String::from_utf8_lossy(raw).lines() {
        let Some(data) = line.strip_prefix("data:") else { continue };
        let Ok(mut event) = serde_json::from_str::<Value>(data.trim()) else { continue };
        let event = if event.get("response").is_some() { event["response"].take() } else { event };
        let candidate = &event["candidates"][0];
        if let Some(reason) = candidate.get("finishReason") {
            finish = Some(reason.clone());
        }
        for part in candidate["content"]["parts"].as_array().into_iter().flatten() {
            add_part(&mut parts, part.clone());
        }
        for key in ["usageMetadata", "modelVersion", "responseId"] {
            if let Some(value) = event.get(key) {
                reply.insert(key.into(), value.clone());
            }
        }
    }
    let mut candidate = json!({"content": {"role": "model", "parts": parts}});
    if let Some(reason) = finish {
        candidate["finishReason"] = reason;
    }
    let mut joined = Map::from_iter([("candidates".to_owned(), json!([candidate]))]);
    joined.extend(reply);
    json!({"response": joined})
}

// Text pieces of one kind join into a single part; the signature that ends them stays on it.
fn add_part(parts: &mut Vec<Value>, part: Value) {
    let is_text = |p: &Value| p.get("text").is_some() && p.get("functionCall").is_none();
    if let Some(last) = parts.last_mut()
        && is_text(last)
        && is_text(&part)
        && last.get("thought") == part.get("thought")
        && last.get("thoughtSignature").is_none()
    {
        let text = format!("{}{}", last["text"].as_str().unwrap_or(""), part["text"].as_str().unwrap_or(""));
        last["text"] = json!(text);
        if let Some(signature) = part.get("thoughtSignature") {
            last["thoughtSignature"] = signature.clone();
        }
        return;
    }
    parts.push(part);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_goes_into_the_model_id() {
        let levels = HashMap::from([(
            "gemini-4-neon".to_owned(),
            vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()],
        )]);
        let with = |level: &str| json!({"generationConfig": {"thinkingConfig": {"thinkingLevel": level}}});
        assert_eq!(leveled_model("gemini-4-neon", &with("XHIGH"), &levels), "gemini-4-neon-xhigh");
        assert_eq!(leveled_model("gemini-4-neon", &json!({}), &levels), "gemini-4-neon-medium");
        assert_eq!(leveled_model("gemini-4-neon", &with("MINIMAL"), &levels), "gemini-4-neon-medium");
        assert_eq!(leveled_model("gemini-3-flash", &with("LOW"), &levels), "gemini-3-flash");
    }

    #[test]
    fn parses_url() {
        assert_eq!(
            parse_gemini_url("https://x/v1beta/models/gemini-3:streamGenerateContent?alt=sse"),
            Some(("gemini-3".into(), "streamGenerateContent".into()))
        );
        assert_eq!(parse_gemini_url("https://x/v1/messages"), None);
    }

    #[test]
    fn prepares_gemini_thinking_request() {
        let mut b = json!({
            "systemInstruction": {"parts": [{"text": "be brief"}]},
            "contents": [
                {"role": "user", "parts": [{"text": "hi"}]},
                {"role": "model", "parts": [
                    {"text": "hmm", "thought": true},
                    {"functionCall": {"name": "f", "args": {}}}
                ]}
            ],
            "tools": [{"functionDeclarations": [{"name": "my.tool", "parametersJsonSchema": {"type": "object", "properties": {"a": {"type": "string"}}}}]}],
            "generationConfig": {"maxOutputTokens": 64000}
        });
        prepare(&mut b, "gemini-3.1-pro-low", Some(16384));
        let parts = &b["contents"][1]["parts"];
        assert_eq!(parts.as_array().unwrap().len(), 1);
        assert_eq!(parts[0]["thoughtSignature"], GEMINI_SKIP_SIGNATURE);
        let d = &b["tools"][0]["functionDeclarations"][0];
        assert_eq!(d["name"], "my_tool");
        assert_eq!(d["parameters"]["properties"]["a"]["type"], "STRING");
        assert!(d.get("parametersJsonSchema").is_none());
        assert_eq!(
            b["generationConfig"],
            json!({"maxOutputTokens": 16384, "thinkingConfig": {"includeThoughts": true, "thinkingBudget": 8192}})
        );
        let sys = &b["systemInstruction"];
        assert_eq!(sys["role"], "user");
        assert_eq!(sys["parts"][1]["text"], "be brief");
        assert_eq!(b["toolConfig"]["functionCallingConfig"]["mode"], "VALIDATED");
    }

    #[test]
    fn claude_gets_budget_room_and_validated_tools() {
        let mut b = json!({
            "contents": [{"role": "user", "parts": [{"text": "hi"}]}],
            "tools": [{"functionDeclarations": [{"name": "f"}]}],
            "generationConfig": {"maxOutputTokens": 1000}
        });
        prepare(&mut b, "claude-sonnet-4-5-thinking", Some(16384));
        assert_eq!(b["generationConfig"]["maxOutputTokens"], 24576 + 8192);
        assert_eq!(
            b["toolConfig"]["functionCallingConfig"]["mode"],
            "VALIDATED"
        );
    }

    #[test]
    fn empty_texts_dropped_for_claude() {
        let mut b = json!({"contents": [
            {"role": "user", "parts": [{"text": "hi"}]},
            {"role": "model", "parts": [{"text": ""}, {"functionCall": {"name": "f", "args": {}}}, {"text": ""}]}
        ]});
        prepare(&mut b, "claude-sonnet-4-6", None);
        assert_eq!(
            b["contents"][1]["parts"],
            json!([{"functionCall": {"name": "f", "args": {}}}])
        );
        let mut g = json!({"contents": [{"role": "model", "parts": [{"text": "", "thoughtSignature": "s"}]}]});
        prepare(&mut g, "gemini-3-flash", None);
        assert_eq!(g["contents"][0]["parts"][0]["thoughtSignature"], "s");
    }

    #[test]
    fn session_id_is_stable() {
        let s = session_id("x@y", "chat");
        assert!(s.parse::<i64>().is_ok());
        assert_eq!(s, session_id("x@y", "chat"));
        assert_ne!(s, session_id("z@y", "chat"));
        assert_ne!(s, session_id("x@y", "other"));
        assert_eq!(uuid4().len(), 36);
    }

    #[test]
    fn stream_joins_into_one_reply() {
        let raw = br#"data: {"response": {"candidates": [{"content": {"parts": [{"text": "hm", "thought": true}]}}]}}

data: {"response": {"candidates": [{"content": {"parts": [{"text": "!", "thought": true, "thoughtSignature": "sig"}, {"text": "o"}]}}]}}

data: {"response": {"candidates": [{"content": {"parts": [{"text": "k"}]}, "finishReason": "STOP"}], "usageMetadata": {"totalTokenCount": 3}, "modelVersion": "g"}}
"#;
        assert_eq!(
            join_stream(raw),
            json!({"response": {
                "candidates": [{"content": {"role": "model", "parts": [
                    {"text": "hm!", "thought": true, "thoughtSignature": "sig"},
                    {"text": "ok"}
                ]}, "finishReason": "STOP"}],
                "usageMetadata": {"totalTokenCount": 3},
                "modelVersion": "g"
            }})
        );
    }

    #[test]
    fn envelope_follows_the_cli() {
        let body = json!({"contents": [{"role": "user", "parts": [{"text": "a"}]}, {"role": "model", "parts": []}, {"role": "user", "parts": []}]});
        let env = envelope(body.clone(), "m", "p", "-5", "chat");
        let keys: Vec<&String> = env.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["project", "requestId", "request", "model", "userAgent", "requestType"]);
        let trajectory = env["request"]["labels"]["trajectory_id"].as_str().unwrap();
        let id: Vec<&str> = env["requestId"].as_str().unwrap().split('/').collect();
        assert_eq!((id[0], id[3], id[4]), ("agent", trajectory, "3"));
        assert_eq!(env["request"]["labels"]["last_step_index"], "2");
        assert_eq!(env["request"]["sessionId"], "-5");
        assert_eq!(envelope(body, "m", "p", "-5", "chat")["request"]["labels"]["trajectory_id"], trajectory);
    }
}

#[cfg(test)]
mod thinking_regressions {
    use super::*;

    #[test]
    fn claude_calls_lose_the_gemini_skip_signature() {
        let sig = "s".repeat(MIN_SIGNATURE_LEN);
        let mut b = json!({"contents": [
            {"role": "user", "parts": [{"text": "hi"}]},
            {"role": "model", "parts": [
                {"text": "hmm", "thought": true, "thoughtSignature": sig},
                {"functionCall": {"name": "f", "args": {}}, "thoughtSignature": GEMINI_SKIP_SIGNATURE}
            ]}
        ]});
        prepare(&mut b, "claude-opus-4-6-thinking", None);
        let parts = &b["contents"][1]["parts"];
        assert_eq!(parts[0]["thoughtSignature"], sig);
        assert!(parts[1].get("thoughtSignature").is_none());
    }

    #[test]
    fn opus_keeps_explicit_thinking_settings_and_output_room() {
        for budget in [0, 1024, 8192, -1] {
            let mut body = json!({"generationConfig":{"maxOutputTokens":4096,"stopSequences":["END"],"thinkingConfig":{"thinkingBudget":budget,"includeThoughts":false}}});
            prepare(&mut body, "claude-opus-4-6-thinking", Some(16384));
            assert_eq!(
                body["generationConfig"]["thinkingConfig"]["thinkingBudget"],
                budget
            );
            assert_eq!(
                body["generationConfig"]["thinkingConfig"]["includeThoughts"],
                false
            );
            assert_eq!(body["generationConfig"]["maxOutputTokens"], 57344);
            assert_eq!(body["generationConfig"]["stopSequences"], json!(["END"]));
        }
    }

    #[test]
    fn level_only_requests_include_thoughts_without_budget_injection() {
        let mut body = json!({"generationConfig":{"thinkingConfig":{"thinkingLevel":"HIGH"}}});
        prepare(&mut body, "gemini-3-flash", Some(16384));
        assert_eq!(
            body["generationConfig"]["thinkingConfig"],
            json!({"thinkingLevel":"HIGH","includeThoughts":true})
        );
    }
}

#[cfg(test)]
mod effort_regressions {
    use super::*;

    #[test]
    fn claude_effort_uses_a_budget_while_gemini_keeps_its_level() {
        for (level, budget) in [("LOW", 1024), ("MEDIUM", 8192), ("HIGH", 24576)] {
            let mut body = json!({"generationConfig":{"thinkingConfig":{"thinkingLevel":level}}});
            prepare(&mut body, "claude-opus-4-6-thinking", None);
            assert_eq!(
                body["generationConfig"]["thinkingConfig"]["thinkingBudget"],
                budget
            );
            assert!(
                body["generationConfig"]["thinkingConfig"]
                    .get("thinkingLevel")
                    .is_none()
            );
            assert_eq!(body["generationConfig"]["maxOutputTokens"], 57344);
        }
    }
}
