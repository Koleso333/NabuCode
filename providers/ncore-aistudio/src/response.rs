//! AI Studio answers → Gemini API JSON: streamed chunks, finish reasons, usage and errors.

use serde_json::{Map, Value, json};

use crate::values::decode_object;

const FINISH: [&str; 12] = [
    "FINISH_REASON_UNSPECIFIED",
    "STOP",
    "MAX_TOKENS",
    "SAFETY",
    "RECITATION",
    "OTHER",
    "BLOCKLIST",
    "PROHIBITED_CONTENT",
    "SPII",
    "MALFORMED_FUNCTION_CALL",
    "IMAGE_SAFETY",
    "UNEXPECTED_TOOL_CALL",
];

/// Why the site refused the prompt, by its number.
const BLOCKED: [&str; 6] = ["BLOCK_REASON_UNSPECIFIED", "SAFETY", "OTHER", "BLOCKLIST", "PROHIBITED_CONTENT", "IMAGE_SAFETY"];

/// Text between chunks kept for errors.
const TAIL_LIMIT: usize = 4096;

/// Cuts complete chunks out of the streamed `[[chunk, chunk, ...]]` text as soon as each one closes.
#[derive(Default)]
pub(crate) struct Chunker {
    buf: Vec<u8>,
    pos: usize,
    depth: usize,
    start: Option<usize>,
    in_string: bool,
    escaped: bool,
    /// The last whole chunk and what came after it, as the site sent them.
    last: Vec<u8>,
    /// Bytes in `last` past the chunk.
    outside: usize,
}

impl Chunker {
    /// The end of the stream so far, with the chunk it broke off in.
    pub fn last(&self) -> Vec<u8> {
        [&self.last[..], &self.buf[..self.buf.len().min(TAIL_LIMIT)]].concat()
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<Value>, String> {
        self.buf.extend_from_slice(bytes);
        let mut done = Vec::new();
        while self.pos < self.buf.len() {
            let c = self.buf[self.pos];
            if self.in_string {
                match (self.escaped, c) {
                    (true, _) => self.escaped = false,
                    (false, b'\\') => self.escaped = true,
                    (false, b'"') => self.in_string = false,
                    _ => {}
                }
            } else if c == b'"' {
                self.in_string = true;
            } else if c == b'[' {
                self.depth += 1;
                if self.depth == 3 {
                    self.start = Some(self.pos);
                }
            } else if c == b']' {
                if self.depth == 3
                    && let Some(start) = self.start.take()
                {
                    let chunk = serde_json::from_slice(&self.buf[start..=self.pos]).map_err(|e| format!("AI Studio chunk: {e}"))?;
                    done.push(chunk);
                    self.last = self.buf[start..self.pos].to_vec();
                    self.outside = 0;
                }
                self.depth = self.depth.saturating_sub(1);
            }
            if self.start.is_none() && self.outside < TAIL_LIMIT {
                self.outside += 1;
                self.last.push(c);
            }
            self.pos += 1;
        }
        // Everything before an open chunk is consumed; keep the buffer small on long answers.
        let keep = self.start.unwrap_or(self.pos);
        self.buf.drain(..keep);
        self.pos -= keep;
        if let Some(start) = &mut self.start {
            *start -= keep;
        }
        Ok(done)
    }
}

/// `[candidates, prompt feedback, usage, ...]` → Gemini response chunk; `None` for service chunks without candidates.
pub(crate) fn chunk(raw: &Value, model: &str) -> Option<Value> {
    if let Some(reason) = raw[1][0].as_u64().filter(|reason| *reason > 0 && !raw[0].is_array()) {
        let reason = BLOCKED.get(reason as usize).copied().unwrap_or("OTHER");
        return Some(json!({"promptFeedback": {"blockReason": reason}, "modelVersion": model, "siteAnswer": raw}));
    }
    let candidates = raw.get(0)?.as_array()?;
    let candidates: Vec<Value> = candidates
        .iter()
        .enumerate()
        .map(|(index, c)| {
            let parts: Vec<Value> = c[0][0].as_array().into_iter().flatten().map(part).filter(|p| !p.as_object().is_some_and(Map::is_empty)).collect();
            let mut out = json!({"content": {"role": "model", "parts": parts}, "index": index});
            if let Some(finish) = c[1].as_u64() {
                out["finishReason"] = json!(FINISH.get(finish as usize).copied().unwrap_or("OTHER"));
            }
            out
        })
        .collect();
    let mut out = json!({"candidates": candidates, "modelVersion": model});
    if let Some(usage) = raw.get(2).filter(|u| u.is_array()) {
        out["usageMetadata"] = usage_metadata(usage);
    }
    Some(out)
}

fn part(p: &Value) -> Value {
    let mut out = Map::new();
    if let Some(call) = p[10].as_array().filter(|c| c.first().is_some_and(Value::is_string)) {
        let mut call_json = json!({"name": call[0], "args": decode_object(&call[1])});
        if let Some(id) = call.get(2).and_then(Value::as_str) {
            call_json["id"] = json!(id);
        }
        out.insert("functionCall".into(), call_json);
    } else if let Some(text) = p[1].as_str() {
        out.insert("text".into(), json!(text));
    }
    if p[12] == 1 {
        out.insert("thought".into(), json!(true));
    }
    if let Some(signature) = p[14].as_str() {
        out.insert("thoughtSignature".into(), json!(signature));
    }
    if let Some(data) = p[2].as_array() {
        out.insert("inlineData".into(), json!({"mimeType": data.first(), "data": data.get(1)}));
    }
    Value::Object(out)
}

/// `[prompt, output, total, null, [[1, prompt]], ..., 9 thoughts]`.
fn usage_metadata(usage: &Value) -> Value {
    let mut out = json!({
        "promptTokenCount": usage[0].as_u64().unwrap_or(0),
        "candidatesTokenCount": usage[1].as_u64().unwrap_or(0),
        "totalTokenCount": usage[2].as_u64().unwrap_or(0),
    });
    if let Some(thoughts) = usage[9].as_u64() {
        out["thoughtsTokenCount"] = json!(thoughts);
    }
    out
}

/// Tracks whether the answer gave anything usable before it ended.
#[derive(Default)]
pub(crate) struct Outcome {
    answered: bool,
    finish: Option<String>,
}

pub(crate) const CUT_OFF: &str =
    "AI Studio stopped at the output limit before the model finished its answer (MAX_TOKENS); a tool call cut there is lost";

impl Outcome {
    pub fn see(&mut self, chunk: &Value) {
        for part in chunk["candidates"][0]["content"]["parts"].as_array().into_iter().flatten() {
            let text = part["thought"] != true && part["text"].as_str().is_some_and(|t| !t.is_empty());
            self.answered |= text || part.get("functionCall").is_some();
        }
        if let Some(reason) = chunk["promptFeedback"]["blockReason"].as_str() {
            self.finish = Some(reason.to_owned());
        }
        if let Some(finish) = chunk["candidates"][0]["finishReason"].as_str() {
            self.finish = Some(finish.to_owned());
        }
    }

    pub fn finished(&self) -> bool {
        self.finish.is_some()
    }

    /// Thoughts only, then MAX_TOKENS: the reply or tool call was cut and the site dropped it.
    pub fn cut_off(&self) -> bool {
        !self.answered && self.finish.as_deref() == Some("MAX_TOKENS")
    }
}

/// Joins a whole streamed answer into one Gemini reply.
pub(crate) fn joined(chunks: &[Value]) -> Value {
    let mut parts = Vec::new();
    let mut last = &Value::Null;
    for chunk in chunks {
        parts.extend(chunk["candidates"][0]["content"]["parts"].as_array().cloned().unwrap_or_default());
        last = chunk;
    }
    let mut out = json!({
        "candidates": [{"content": {"role": "model", "parts": parts}, "finishReason": last["candidates"][0]["finishReason"].as_str().unwrap_or("STOP"), "index": 0}],
        "modelVersion": last["modelVersion"],
    });
    if !last["usageMetadata"].is_null() {
        out["usageMetadata"] = last["usageMetadata"].clone();
    }
    out
}

/// The site's error `[,[code, message, details]]` with its own numeric code.
pub(crate) struct SiteError {
    pub code: u64,
    pub message: String,
    pub details: Value,
}

pub(crate) fn site_error(body: &[u8]) -> Option<SiteError> {
    let text = std::str::from_utf8(body).ok()?.trim_start();
    let text = text.strip_prefix("[,").map(|rest| format!("[null,{rest}")).unwrap_or_else(|| text.to_owned());
    let value: Value = serde_json::from_str(&text).ok()?;
    let error = value.get(1)?.as_array()?;
    Some(SiteError {
        code: error.first()?.as_u64()?,
        message: error.get(1).and_then(Value::as_str).unwrap_or("AI Studio error").to_owned(),
        details: error.get(2).cloned().unwrap_or(Value::Null),
    })
}

impl SiteError {
    pub fn status_name(&self) -> &'static str {
        match self.code {
            3 => "INVALID_ARGUMENT",
            5 => "NOT_FOUND",
            7 => "PERMISSION_DENIED",
            8 => "RESOURCE_EXHAUSTED",
            13 => "INTERNAL",
            14 => "UNAVAILABLE",
            16 => "UNAUTHENTICATED",
            _ => "UNKNOWN",
        }
    }

    pub fn gemini_body(&self, http: u16) -> Value {
        json!({"error": {"code": http, "message": self.message, "status": self.status_name()}})
    }

    pub fn needs_verification(&self) -> bool {
        self.message.contains("must be verified")
    }

    /// Per-minute limit: the window opened in `ErrorInfo` lasts a minute and is shared by all models.
    pub fn minute_window_end(&self) -> Option<u64> {
        let info = self.error_info()?;
        if info.get("quota_unit").is_some_and(|unit| unit.contains("/min/")) {
            return info.get("window_start_time")?.parse::<u64>().ok().map(|start| (start + 60) * 1000);
        }
        None
    }

    /// A per-day quota: by the limit's unit or name, or the message.
    pub fn daily(&self) -> bool {
        let info = self.error_info().unwrap_or_default();
        let named = ["quota_unit", "quota_limit", "quota_metric"].iter().filter_map(|k| info.get(*k)).map(|v| v.to_ascii_lowercase());
        let message = self.message.to_ascii_lowercase();
        named.chain([message.clone()]).any(|v| ["/day/", "perday", "per_day", "per day"].iter().any(|w| v.contains(w)))
            || message.contains("daily limit")
            || message.contains("try again tomorrow")
    }

    /// Every limit the message lists is "limit: 0": the account has no quota for the model at all.
    pub fn no_quota(&self) -> bool {
        let limits: Vec<&str> = self.message.split("limit: ").skip(1).map(|rest| rest.split(|c: char| !c.is_ascii_digit()).next().unwrap_or("")).collect();
        !limits.is_empty() && limits.iter().all(|limit| *limit == "0")
    }

    fn error_info(&self) -> Option<std::collections::HashMap<String, String>> {
        let detail = self.details.as_array()?.iter().find(|d| d[0] == "type.googleapis.com/google.rpc.ErrorInfo")?;
        let pairs = detail[1][2].as_array()?;
        Some(pairs.iter().filter_map(|p| Some((p[0].as_str()?.to_owned(), p[1].as_str()?.to_owned()))).collect())
    }

    /// Wait the message names: "retry in 3h35m12.5s" or "resets in 2 hours, 21 minutes".
    pub fn retry_after_ms(&self) -> Option<u64> {
        let text = self.message.to_ascii_lowercase();
        let tail = text.split_once("retry in ").or_else(|| text.split_once("resets in "))?.1;
        duration_ms(tail)
    }
}

/// Unix ms of the next midnight in Pacific time, when daily quotas start over.
pub(crate) fn next_quota_day(now: u64) -> u64 {
    use chrono::{Days, TimeZone};
    let pacific = chrono_tz::America::Los_Angeles;
    let today = pacific.timestamp_millis_opt(now as i64).unwrap().date_naive();
    let midnight = today.checked_add_days(Days::new(1)).and_then(|day| day.and_hms_opt(0, 0, 0)).unwrap();
    pacific.from_local_datetime(&midnight).earliest().map_or(now + 86_400_000, |t| t.timestamp_millis() as u64)
}

/// "3h35m12.5s", "2 hours, 21 minutes", "45s" → milliseconds.
fn duration_ms(text: &str) -> Option<u64> {
    let mut total = 0.0;
    let mut number = String::new();
    let mut found = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() || c == '.' && !number.is_empty() {
            number.push(c);
            continue;
        }
        if c == ' ' && !number.is_empty() {
            continue;
        }
        if number.is_empty() {
            if c.is_ascii_alphabetic() || c == ',' || c == ' ' {
                continue;
            }
            break;
        }
        let unit = match c {
            'h' => 3_600_000.0,
            'm' if chars.peek() == Some(&'s') => 1.0,
            'm' => 60_000.0,
            's' => 1000.0,
            _ => break,
        };
        while chars.peek().is_some_and(char::is_ascii_alphabetic) {
            chars.next();
        }
        total += number.parse::<f64>().ok()? * unit;
        number.clear();
        found = true;
    }
    found.then_some(total.ceil() as u64)
}

#[cfg(test)]
#[path = "response_tests.rs"]
mod tests;
