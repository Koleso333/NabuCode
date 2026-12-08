use serde_json::json;

use super::*;

const TOOL_CALL: &str = include_str!("../tests/fixtures/tool_call.txt");
const MAX_TOKENS: &str = include_str!("../tests/fixtures/max_tokens.txt");
const MINUTE_429: &str = include_str!("../tests/fixtures/minute_429.txt");

fn all_chunks(text: &str, piece: usize) -> Vec<Value> {
    let mut chunker = Chunker::default();
    text.as_bytes().chunks(piece).flat_map(|bytes| chunker.feed(bytes).unwrap()).filter_map(|c| chunk(&c, "m")).collect()
}

#[test]
fn chunks_come_out_the_same_however_the_stream_is_split() {
    let whole = all_chunks(TOOL_CALL, TOOL_CALL.len());
    assert_eq!(whole.len(), 3);
    assert_eq!(whole[2]["candidates"][0]["finishReason"], "STOP");
    assert_eq!(all_chunks(TOOL_CALL, 7), whole);
    assert_eq!(all_chunks(TOOL_CALL, 1), whole);
}

#[test]
fn tool_call_answer_becomes_gemini_parts() {
    let chunks = all_chunks(TOOL_CALL, 64);
    assert_eq!(chunks[0]["candidates"][0]["content"]["parts"][0]["text"], "Let me check the current time in Paris for you.");
    let call = &chunks[1]["candidates"][0]["content"]["parts"][0];
    assert_eq!(call["functionCall"]["name"], "get_time");
    assert_eq!(call["functionCall"]["args"], json!({"city": "Paris"}));
    assert_eq!(call["functionCall"]["id"], "call_6254652883006742112");
    assert!(call["thoughtSignature"].as_str().is_some_and(|s| s.len() > 100));
    assert_eq!(chunks[0]["usageMetadata"], json!({"promptTokenCount": 101, "candidatesTokenCount": 11, "totalTokenCount": 170, "thoughtsTokenCount": 58}));
    let reply = joined(&chunks);
    assert_eq!(reply["candidates"][0]["content"]["parts"].as_array().unwrap().len(), 3);
    let mut outcome = Outcome::default();
    chunks.iter().for_each(|c| outcome.see(c));
    assert!(!outcome.cut_off());
}

#[test]
fn thoughts_then_max_tokens_is_a_cut_off_answer() {
    let chunks = all_chunks(MAX_TOKENS, 512);
    assert_eq!(chunks.last().unwrap()["candidates"][0]["finishReason"], "MAX_TOKENS");
    let mut outcome = Outcome::default();
    chunks.iter().for_each(|c| outcome.see(c));
    assert!(outcome.cut_off());
}

#[test]
fn service_chunk_without_candidates_is_skipped() {
    assert!(chunk(&json!([null, null, null, ["1796622223756366", 72438663, 2399307215u64]]), "m").is_none());
}

#[test]
fn minute_limit_ends_a_minute_after_its_window_opened() {
    let error = site_error(MINUTE_429.as_bytes()).unwrap();
    assert_eq!(error.code, 8);
    assert_eq!(error.status_name(), "RESOURCE_EXHAUSTED");
    assert_eq!(error.minute_window_end(), Some(1_796_617_014_000));
    assert_eq!(error.gemini_body(429)["error"]["code"], 429);
}

#[test]
fn daily_and_plan_limits_read_their_wait_from_the_message() {
    let daily = SiteError { code: 8, message: "You exceeded your current quota. Please retry in 3h35m12.5s.".into(), details: Value::Null };
    assert_eq!(daily.retry_after_ms(), Some(12_912_500));
    assert_eq!(daily.minute_window_end(), None);
    let plan = SiteError {
        code: 8,
        message: "You've reached your usage limit for this model (resets in 2 hours, 21 minutes). Retry with an alternative Gemini model".into(),
        details: Value::Null,
    };
    assert_eq!(plan.retry_after_ms(), Some(8_460_000));
}

#[test]
fn verification_request_is_recognized() {
    let body = br#"[,[7,"Your account must be verified before it can continue using the Gemini API. Verify your account at https://aistudio.google.com/verify-account"]]"#;
    let error = site_error(body).unwrap();
    assert!(error.needs_verification());
    assert_eq!(error.status_name(), "PERMISSION_DENIED");
}

#[test]
fn quota_day_ends_at_pacific_midnight() {
    // 2026-12-07 13:00 UTC is 05:00 PST: the day ends at 08:00 UTC next day.
    assert_eq!(next_quota_day(1_796_648_400_000), 1_796_716_800_000);
    // 2026-07-01 06:30 UTC is 23:30 PDT on June 30: ends at 07:00 UTC the same day.
    assert_eq!(next_quota_day(1_782_887_400_000), 1_782_889_200_000);
}
