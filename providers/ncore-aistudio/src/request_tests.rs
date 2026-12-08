use serde_json::json;

use super::*;
use crate::values::decode_object;

#[test]
fn proof_text_joins_texts_and_inline_data_and_leaves_calls_empty() {
    let req = json!({"contents": [
        {"role": "user", "parts": [{"text": "look"}, {"inlineData": {"mimeType": "image/png", "data": "QUJD"}}]},
        {"role": "model", "parts": [{"text": "plan", "thought": true}, {"functionCall": {"name": "ls", "args": {}}, "thoughtSignature": "sig"}]},
        {"role": "user", "parts": [{"functionResponse": {"name": "ls", "response": {"files": []}}}]},
    ]});
    let prepared = translate("gemini-4-hydrogen", &req, 65_536, "UTC").unwrap();
    assert_eq!(prepared.hash_text, "look QUJD plan  ");
}

#[test]
fn body_follows_the_page_layout() {
    let req = json!({
        "contents": [{"role": "user", "parts": [{"text": "hi"}]}],
        "systemInstruction": {"parts": [{"text": "be brief"}, {"text": "and kind"}]},
        "generationConfig": {"temperature": 0.5, "thinkingConfig": {"includeThoughts": true, "thinkingLevel": "LOW"}},
    });
    let body = translate("gemini-3.8-flash", &req, 1234, "Europe/Moscow").unwrap().with_proof("PROOF".into());
    assert_eq!(body[0], "models/gemini-3.8-flash");
    assert_eq!(body[1][0], json!([[[null, "hi"]], "user"]));
    assert_eq!(body[2][0], json!([null, null, 7, 5]));
    assert_eq!(body[3][3], 1234);
    assert_eq!(body[3][4], 0.5);
    assert_eq!(body[3][16], json!([1, null, null, 1]));
    assert_eq!(body[4], "PROOF");
    assert_eq!(body[5], json!([[[null, "be brief\nand kind"]], "user"]));
    assert_eq!(body[6], json!(null));
    assert_eq!(body[13], json!([[null, null, "Europe/Moscow"]]));
}

#[test]
fn request_limit_wins_and_adaptive_budget_is_dropped() {
    let req = json!({"contents": [], "generationConfig": {"maxOutputTokens": 99, "thinkingConfig": {"thinkingBudget": -1}}});
    let body = translate("m", &req, 65_536, "UTC").unwrap().body;
    assert_eq!(body[3][3], 99);
    assert_eq!(body[3][16], json!([0, null, null, null]));
}

#[test]
fn calls_results_thoughts_and_signatures_keep_their_slots() {
    let req = json!({"contents": [
        {"role": "model", "parts": [
            {"text": "plan", "thought": true, "thoughtSignature": "s1"},
            {"functionCall": {"name": "read", "args": {"path": "a", "lines": [1, 2]}, "id": "c1"}},
        ]},
        {"role": "user", "parts": [{"functionResponse": {"name": "read", "response": "plain", "id": "c1"}}]},
    ]});
    let body = translate("m", &req, 1, "UTC").unwrap().body;
    let thought = &body[1][0][0][0];
    assert_eq!(thought[1], "plan");
    assert_eq!(thought[12], 1);
    assert_eq!(thought[14], "s1");
    let call = &body[1][0][0][1][10];
    assert_eq!(call[0], "read");
    assert_eq!(decode_object(&call[1]), json!({"lines": [1, 2], "path": "a"}));
    assert_eq!(call[2], "c1");
    let result = &body[1][1][0][0][11];
    assert_eq!(decode_object(&result[1]), json!({"result": "plain"}));
}

#[test]
fn tool_schemas_flatten_unions_into_nullable_fields() {
    let req = json!({"contents": [], "tools": [{"functionDeclarations": [{
        "name": "list",
        "description": "Lists files",
        "parametersJsonSchema": {"type": "object", "required": ["path"], "properties": {
            "path": {"type": "string"},
            "depth": {"anyOf": [{"type": "integer"}, {"type": "null"}], "description": "How deep"},
            "force": {"type": ["boolean", "null"]},
            "mode": {"enum": ["a", "b"]},
            "tags": {"type": "array", "items": {"type": "string"}},
        }},
    }]}]});
    let body = translate("m", &req, 1, "UTC").unwrap().body;
    let decl = &body[6][0][1][0];
    assert_eq!(decl[0], "list");
    assert_eq!(decl[1], "Lists files");
    let schema = &decl[2];
    assert_eq!(schema[0], 6);
    assert_eq!(schema[7], json!(["path"]));
    let prop = |name: &str| schema[6].as_array().unwrap().iter().find(|p| p[0] == name).unwrap()[1].clone();
    assert_eq!(prop("path"), json!([1]));
    assert_eq!(prop("depth"), json!([3, null, "How deep", true]));
    assert_eq!(prop("force"), json!([4, null, null, true]));
    assert_eq!(prop("mode"), json!([1, null, null, null, ["a", "b"]]));
    assert_eq!(prop("tags"), json!([5, null, null, null, null, [1]]));
}

#[test]
fn file_references_are_refused() {
    let req = json!({"contents": [{"role": "user", "parts": [{"fileData": {"fileUri": "gs://x"}}]}]});
    assert!(translate("m", &req, 1, "UTC").is_err());
}
