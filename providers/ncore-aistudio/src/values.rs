//! AI Studio's positional encoding of JSON values and tool schemas.

use serde_json::{Map, Value, json};

/// JSON value → `[null]`-padded slot array: number at 1, string 2, bool 3, object 4, list 5.
pub(crate) fn encode(value: &Value) -> Value {
    match value {
        Value::Null => json!([0]),
        Value::Number(n) => json!([null, n]),
        Value::String(s) => json!([null, null, s]),
        Value::Bool(b) => json!([null, null, null, b]),
        Value::Object(map) => json!([null, null, null, null, encode_object(map)]),
        Value::Array(items) => json!([null, null, null, null, null, [items.iter().map(encode).collect::<Vec<_>>()]]),
    }
}

/// Object → `[[[key, value], ...]]` with keys sorted like the site does.
pub(crate) fn encode_object(map: &Map<String, Value>) -> Value {
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort();
    json!([keys.into_iter().map(|key| json!([key, encode(&map[key])])).collect::<Vec<_>>()])
}

pub(crate) fn decode(slot: &Value) -> Value {
    let Some(slot) = slot.as_array() else {
        return Value::Null;
    };
    let at = |i: usize| slot.get(i).filter(|v| !v.is_null());
    if let Some(list) = at(5).and_then(Value::as_array) {
        let items = list.first().and_then(Value::as_array).map(|items| items.iter().map(decode).collect()).unwrap_or_default();
        return Value::Array(items);
    }
    if let Some(object) = at(4) {
        return decode_object(object);
    }
    if let Some(b) = at(3) {
        return Value::Bool(b.as_bool().unwrap_or(b.as_i64() == Some(1)));
    }
    if let Some(s) = at(2).filter(|v| v.is_string()) {
        return s.clone();
    }
    if let Some(n) = at(1).filter(|v| v.is_number()) {
        return n.clone();
    }
    Value::Null
}

pub(crate) fn decode_object(object: &Value) -> Value {
    let pairs = object.get(0).and_then(Value::as_array).cloned().unwrap_or_default();
    let map = pairs
        .iter()
        .filter_map(|pair| Some((pair.get(0)?.as_str()?.to_owned(), decode(pair.get(1)?))))
        .collect();
    Value::Object(map)
}

/// JSON Schema → `[type, format, description, nullable, enum, items, properties, required]`.
/// The site knows one type per field, so unions keep their first non-null variant.
pub(crate) fn schema(source: &Value) -> Value {
    let mut nullable = source["nullable"].as_bool() == Some(true);
    let mut s = source.clone();
    if let Some(variants) = source["anyOf"].as_array().or(source["oneOf"].as_array()) {
        nullable |= variants.iter().any(|v| v["type"] == "null");
        s = variants.iter().find(|v| v["type"] != "null").cloned().unwrap_or_else(|| json!({}));
        if s["description"].is_null() && !source["description"].is_null() {
            s["description"] = source["description"].clone();
        }
    }
    let kind = match &s["type"] {
        Value::String(kind) => Some(kind.clone()),
        Value::Array(kinds) => {
            nullable |= kinds.iter().any(|k| k == "null");
            kinds.iter().filter_map(Value::as_str).find(|k| *k != "null").map(str::to_owned)
        }
        _ => None,
    };
    let kind = kind.unwrap_or_else(|| {
        if s["properties"].is_object() { "object" } else if s["items"].is_object() { "array" } else { "string" }.into()
    });
    let code = match kind.as_str() {
        "number" => 2,
        "integer" => 3,
        "boolean" => 4,
        "array" => 5,
        "object" => 6,
        _ => 1,
    };
    let values = s["enum"].as_array().map(|values| {
        values.iter().map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string())).collect::<Vec<_>>()
    });
    let properties = s["properties"].as_object().map(|props| props.iter().map(|(k, v)| json!([k, schema(v)])).collect::<Vec<_>>());
    let required = s["required"].as_array().filter(|r| !r.is_empty()).cloned();
    let mut out = vec![
        json!(code),
        Value::Null,
        s["description"].as_str().map_or(Value::Null, |d| json!(d)),
        if nullable { json!(true) } else { Value::Null },
        values.map_or(Value::Null, |v| json!(v)),
        if s["items"].is_object() { schema(&s["items"]) } else { Value::Null },
        properties.map_or(Value::Null, |p| json!(p)),
        required.map_or(Value::Null, Value::Array),
    ];
    while out.last().is_some_and(Value::is_null) {
        out.pop();
    }
    Value::Array(out)
}
