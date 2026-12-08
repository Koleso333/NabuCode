//! Gemini API request JSON → AI Studio GenerateContent body.

use serde_json::{Map, Value, json};

use crate::values::{encode_object, schema};

/// Safety settings the site sends: harassment, hate, sexual, dangerous — all at "off".
const SAFETY: &str = "[[null,null,7,5],[null,null,8,5],[null,null,9,5],[null,null,10,5]]";
const PROOF_SLOT: usize = 4;

/// Body ready for the proof, and the text the proof is computed over.
pub(crate) struct Prepared {
    pub body: Value,
    pub hash_text: String,
}

impl Prepared {
    pub fn with_proof(mut self, proof: String) -> Value {
        self.body[PROOF_SLOT] = json!(proof);
        self.body
    }
}

/// `level` names NabuCore sends, as the site's numbers.
fn level(name: &str) -> Option<u8> {
    match name.to_ascii_lowercase().as_str() {
        "low" => Some(1),
        "medium" => Some(2),
        "high" => Some(3),
        "minimal" => Some(4),
        _ => None,
    }
}

pub(crate) fn translate(model: &str, req: &Value, output_limit: u64, timezone: &str) -> Result<Prepared, String> {
    let mut contents = Vec::new();
    let mut hashed = Vec::new();
    for content in req["contents"].as_array().into_iter().flatten() {
        let role = if content["role"] == "model" { "model" } else { "user" };
        let mut parts = Vec::new();
        for p in content["parts"].as_array().into_iter().flatten() {
            hashed.push(hash_piece(p));
            parts.push(part(p)?);
        }
        contents.push(json!([parts, role]));
    }
    let system = req["systemInstruction"]["parts"]
        .as_array()
        .map(|parts| parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"))
        .filter(|text| !text.is_empty())
        .map_or(Value::Null, |text| json!([[[null, text]], "user"]));
    let body = json!([
        format!("models/{model}"),
        contents,
        serde_json::from_str::<Value>(SAFETY).expect("safety settings"),
        generation(&req["generationConfig"], output_limit),
        null,
        system,
        tools(&req["tools"]),
        null,
        null,
        null,
        null,
        null,
        null,
        [[null, null, timezone]],
    ]);
    Ok(Prepared { body, hash_text: hashed.join(" ") })
}

/// What a part adds to the proof text: its text, its inline data, or nothing.
fn hash_piece(p: &Value) -> &str {
    p["text"].as_str().or(p["inlineData"]["data"].as_str()).unwrap_or("")
}

fn part(p: &Value) -> Result<Value, String> {
    if !p["fileData"].is_null() {
        return Err("AI Studio accepts files only inline".into());
    }
    let mut out = vec![Value::Null; 15];
    if let Some(text) = p["text"].as_str() {
        out[1] = json!(text);
    }
    if let Some(data) = p.get("inlineData") {
        out[2] = json!([data["mimeType"], data["data"]]);
    }
    if let Some(call) = p.get("functionCall") {
        out[10] = json!([call["name"], object(&call["args"]), call["id"]]);
    }
    if let Some(result) = p.get("functionResponse") {
        out[11] = json!([result["name"], object(&result["response"]), result["id"]]);
    }
    if p["thought"] == true {
        out[12] = json!(1);
    }
    if let Some(signature) = p["thoughtSignature"].as_str() {
        out[14] = json!(signature);
    }
    while out.last().is_some_and(Value::is_null) {
        out.pop();
    }
    Ok(Value::Array(out))
}

/// Tool arguments and results must be objects on the site; anything else is wrapped.
fn object(value: &Value) -> Value {
    match value {
        Value::Object(map) => encode_object(map),
        Value::Null => encode_object(&Map::new()),
        other => encode_object(&Map::from_iter([("result".to_owned(), other.clone())])),
    }
}

fn tools(tools: &Value) -> Value {
    let declarations: Vec<Value> = tools
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|tool| tool["functionDeclarations"].as_array().cloned().unwrap_or_default())
        .map(|d| {
            let params = [&d["parametersJsonSchema"], &d["parameters"]]
                .into_iter()
                .find(|s| s.is_object())
                .cloned()
                .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
            json!([d["name"], d["description"].as_str().unwrap_or(""), schema(&params)])
        })
        .collect();
    if declarations.is_empty() { Value::Null } else { json!([[null, declarations]]) }
}

/// `[.., 3 maxOutputTokens, 4 temperature, 5 topP, 6 topK, .., 13 = 1, .., 16 thinking]`.
fn generation(config: &Value, output_limit: u64) -> Value {
    let mut g = vec![Value::Null; 14];
    g[3] = json!(config["maxOutputTokens"].as_u64().unwrap_or(output_limit));
    g[4] = config.get("temperature").cloned().unwrap_or(json!(1));
    g[5] = config.get("topP").cloned().unwrap_or(json!(0.95));
    g[6] = config.get("topK").cloned().unwrap_or(json!(64));
    g[13] = json!(1);
    let thinking = &config["thinkingConfig"];
    if thinking.is_object() {
        let include = if thinking["includeThoughts"] == true { 1 } else { 0 };
        let budget = thinking["thinkingBudget"].as_i64().filter(|b| *b >= 0);
        let level = thinking["thinkingLevel"].as_str().and_then(level);
        g.resize(17, Value::Null);
        g[16] = json!([include, budget, null, level]);
    }
    Value::Array(g)
}

#[cfg(test)]
#[path = "request_tests.rs"]
mod tests;
