//! ListModels answer → chat models with their limits and thinking levels.

use serde_json::Value;

/// Model families and modes a chat cannot use.
const SKIP: [&str; 17] = [
    "image", "tts", "audio", "live", "robotics", "transcribe", "omni", "banana", "computer", "lyria", "veo", "imagen",
    "embedding", "agent", "deep-research", "antigravity", "-latest",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub context: u64,
    pub output: u64,
    /// Thinking levels the site accepts, low to high; empty when the model does not think.
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
}

/// Site level number → NabuCode effort; extra-high is declared but never accepted.
fn effort(level: u64) -> Option<&'static str> {
    match level {
        4 => Some("minimal"),
        1 => Some("low"),
        2 => Some("medium"),
        3 => Some("high"),
        _ => None,
    }
}

const ORDER: [&str; 4] = ["minimal", "low", "medium", "high"];

pub(crate) fn parse(list: &Value) -> Vec<Model> {
    list.get(0)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(model)
        .collect()
}

fn model(m: &Value) -> Option<Model> {
    let id = m[0].as_str()?.strip_prefix("models/")?;
    let generates = m[7].as_array().is_some_and(|methods| methods.iter().any(|x| x == "generateContent"));
    if !generates || !(id.starts_with("gemini-") || id.starts_with("gemma-")) || SKIP.iter().any(|s| id.contains(s)) {
        return None;
    }
    let thinking = m.as_array()?.iter().find_map(thinking_levels);
    let (mut efforts, default_effort) = thinking.unwrap_or_default();
    efforts.sort_by_key(|e| ORDER.iter().position(|o| o == e));
    Some(Model {
        id: id.to_owned(),
        name: m[3].as_str().unwrap_or(id).to_owned(),
        context: m[5].as_u64().unwrap_or(0),
        output: m[6].as_u64().unwrap_or(0),
        efforts,
        default_effort,
    })
}

/// `[null, null, null, 0|1, null, default, [levels]]` somewhere in the model row.
fn thinking_levels(slot: &Value) -> Option<(Vec<String>, Option<String>)> {
    let s = slot.as_array().filter(|s| s.len() == 7)?;
    let levels = s[6].as_array()?;
    if !s[3].is_number() || !s[5].is_number() || levels.iter().any(|l| !l.is_number()) {
        return None;
    }
    let efforts = levels.iter().filter_map(Value::as_u64).filter_map(effort).map(str::to_owned).collect();
    Some((efforts, s[5].as_u64().and_then(effort).map(str::to_owned)))
}
