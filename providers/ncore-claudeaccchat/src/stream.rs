use crate::Credentials;
use crate::protocol::{INTEGRATION, LIMIT, err, frame};
use bytes::Bytes;
use futures_util::{StreamExt, stream};
use ncore::core::SseParser;
use ncore::rt::{BoxStream, Clock, Spawner};
use ncore::{HttpResponse, Transport, TransportError};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) enum Slot {
    Busy,
    Ready(Box<Session>),
    Broken {
        conversation: Option<String>,
        credentials: Credentials,
    },
}

pub(crate) struct Session {
    pub credentials: Credentials,
    pub model: String,
    pub system: Value,
    pub conversation: Option<String>,
    pub parent: Option<String>,
    pub prefix: Vec<Value>,
    pub expected: Value,
    pub pending: Option<Value>,
    pub tools: Vec<Value>,
    pub uploads: HashMap<String, String>,
    pub limits: Arc<Mutex<Option<Value>>>,
    pub touched: Instant,
    pub body: Option<BoxStream<'static, Result<Bytes, TransportError>>>,
    parser: SseParser,
    events: VecDeque<Value>,
    unfinished: usize,
}

impl Session {
    pub fn new(credentials: Credentials, model: String, system: Value) -> Self {
        Self {
            credentials,
            model,
            system,
            conversation: None,
            parent: None,
            prefix: vec![],
            expected: json!([]),
            pending: None,
            tools: vec![],
            uploads: HashMap::new(),
            limits: Arc::default(),
            touched: Instant::now(),
            body: None,
            parser: SseParser::new(),
            events: VecDeque::new(),
            unfinished: 0,
        }
    }

    pub fn start(&mut self, body: BoxStream<'static, Result<Bytes, TransportError>>) {
        self.body = Some(body);
        self.parser = SseParser::new();
        self.events.clear();
        self.unfinished = 0;
    }

    async fn next(&mut self) -> Result<Value, TransportError> {
        loop {
            if let Some(value) = self.events.pop_front() {
                return Ok(value);
            }
            let chunk = self
                .body
                .as_mut()
                .ok_or_else(|| err("no active Claude Chat stream"))?
                .next()
                .await
                .ok_or_else(|| err("Claude Chat stream ended without message_stop"))?
                .map_err(|e| err(format!("Claude Chat stream interrupted; automatic replay is unsafe: {e}")))?;
            for part in chunk.split_inclusive(|byte| *byte == b'\n') {
                self.unfinished = self.unfinished.saturating_add(part.len());
                if self.unfinished > LIMIT {
                    return Err(err("Claude Chat SSE event exceeds size limit"));
                }
                for event in self.parser.feed(part) {
                    self.unfinished = self.unfinished.saturating_sub(event.raw.len());
                    if !event.has_data() {
                        continue;
                    }
                    self.events.push_back(
                        serde_json::from_str(&event.data)
                            .map_err(|_| err("invalid Claude Chat SSE JSON"))?,
                    );
                    if self.events.len() > 4096 {
                        return Err(err("too many buffered Claude Chat SSE events"));
                    }
                }
            }
        }
    }
}

pub(crate) struct ToolWatch {
    pub net: Arc<dyn Transport>,
    pub clock: Arc<dyn Clock>,
    pub spawner: Arc<dyn Spawner>,
    pub timeout: Duration,
}

pub(crate) struct Lease {
    slots: Arc<Mutex<HashMap<String, Slot>>>,
    key: String,
    pub state: Option<Session>,
    tool_watch: Option<ToolWatch>,
}

impl Lease {
    pub fn new(
        slots: Arc<Mutex<HashMap<String, Slot>>>,
        key: String,
        state: Session,
        tool_watch: Option<ToolWatch>,
    ) -> Self {
        Self {
            slots,
            key,
            state: Some(state),
            tool_watch,
        }
    }
    fn commit(&mut self, expected: Vec<Value>) {
        let mut state = self.state.take().unwrap();
        state.expected = crate::protocol::content(&json!(expected));
        state.touched = Instant::now();
        let watch = if state.pending.is_some() {
            state
                .conversation
                .clone()
                .zip(self.tool_watch.take())
                .filter(|(_, w)| w.timeout > Duration::ZERO)
        } else {
            None
        };
        self.slots
            .lock()
            .unwrap()
            .insert(self.key.clone(), Slot::Ready(Box::new(state)));
        if let Some((conversation, watch)) = watch {
            let slots = self.slots.clone();
            let key = self.key.clone();
            watch.spawner.spawn(Box::pin(async move {
                watch.clock.sleep(watch.timeout).await;
                let target = {
                    let mut slots = slots.lock().unwrap();
                    match slots.get_mut(&key) {
                        Some(Slot::Ready(session))
                            if session.pending.is_some()
                                && session.conversation.as_deref() == Some(conversation.as_str())
                                && session.touched.elapsed() >= watch.timeout =>
                        {
                            session.body = None;
                            let conv = session.conversation.take();
                            let creds = session.credentials.clone();
                            conv.map(|c| (c, creds))
                        }
                        _ => None,
                    }
                };
                if let Some((conv, creds)) = target {
                    let _ = crate::delete_conversation(watch.net.as_ref(), &creds, &conv).await;
                }
            }));
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(state) = self.state.take() {
            self.slots.lock().unwrap().insert(
                self.key.clone(),
                Slot::Broken {
                    conversation: state.conversation,
                    credentials: state.credentials,
                },
            );
        }
    }
}

pub(crate) struct Closing {
    slots: Arc<Mutex<HashMap<String, Slot>>>,
    key: String,
    pub conversation: Option<String>,
    pub credentials: Credentials,
    done: bool,
}

impl Closing {
    pub fn new(
        slots: Arc<Mutex<HashMap<String, Slot>>>,
        key: &str,
        conversation: Option<String>,
        credentials: Credentials,
    ) -> Self {
        Self {
            slots,
            key: key.into(),
            conversation,
            credentials,
            done: false,
        }
    }
    pub fn commit(&mut self) {
        self.slots.lock().unwrap().remove(&self.key);
        self.done = true;
    }
}

impl Drop for Closing {
    fn drop(&mut self) {
        if !self.done {
            self.slots.lock().unwrap().insert(
                self.key.clone(),
                Slot::Broken {
                    conversation: self.conversation.clone(),
                    credentials: self.credentials.clone(),
                },
            );
        }
    }
}

struct Step {
    lease: Lease,
    output: VecDeque<Bytes>,
    indexes: HashMap<u64, usize>,
    contents: Vec<Value>,
    partial: HashMap<usize, String>,
    done: bool,
    failed: bool,
    limit_reached: bool,
    stop: String,
}

impl Step {
    fn finish(&mut self, reason: &str) {
        self.output.push_back(Bytes::from(format!("{}{}", String::from_utf8_lossy(&frame(json!({"type":"message_delta","delta":{"stop_reason":reason,"stop_sequence":null},"usage":{}}))), String::from_utf8_lossy(&frame(json!({"type":"message_stop"}))))));
        self.done = true;
    }

    /// claude.ai can end a message without closing a text or thinking block; an unclosed tool call cannot be run.
    fn close_open_blocks(&mut self) -> Result<(), TransportError> {
        let mut open: Vec<usize> = self.indexes.drain().map(|(_, index)| index).collect();
        open.sort_unstable();
        if open.iter().any(|index| self.partial.contains_key(index)) {
            return Err(err("Claude Chat ended the message inside an unfinished tool call"));
        }
        for index in open {
            self.output
                .push_back(frame(json!({"type":"content_block_stop","index":index})));
        }
        Ok(())
    }

    fn process(&mut self, mut event: Value) -> Result<(), TransportError> {
        let upstream = event["index"].as_u64().unwrap_or(0);
        match event["type"].as_str().unwrap_or("") {
            "message_limit" => {
                // Only a report: exceeded_limit here can come with a complete answer (overage or another window)
                let limit = &event["message_limit"];
                *self.lease.state.as_ref().unwrap().limits.lock().unwrap() = Some(limit.clone());
            }
            "error" => {
                self.output
                    .push_back(frame(crate::protocol::generation_error(None, &event)));
                self.done = true;
                self.failed = true;
            }
            "content_block_start" => {
                let block = &event["content_block"];
                let kind = block["type"].as_str().unwrap_or("");
                let mut visible = match kind {
                    "text" => json!({"type":"text","text":block["text"].as_str().unwrap_or("")}),
                    "thinking" => {
                        json!({"type":"thinking","thinking":block["thinking"].as_str().unwrap_or(""),"signature":block["signature"].as_str().unwrap_or("")})
                    }
                    "redacted_thinking" => json!({"type":"redacted_thinking","data":block["data"]}),
                    "tool_use" if block["integration_name"] == INTEGRATION => {
                        let raw = block["name"]
                            .as_str()
                            .ok_or_else(|| err("missing native tool name"))?;
                        let name = raw
                            .strip_prefix(&format!("{INTEGRATION}:"))
                            .ok_or_else(|| err("invalid native tool namespace"))?;
                        let state = self.lease.state.as_ref().unwrap();
                        if !state.tools.iter().any(|tool| tool["name"] == name) {
                            return Err(err("Claude Chat called an undeclared tool"));
                        }
                        let id = block["id"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .ok_or_else(|| err("missing native tool call id"))?;
                        json!({"type":"tool_use","id":id,"name":name,"input":block["input"].as_object().map(|_| block["input"].clone()).unwrap_or(json!({}))})
                    }
                    _ => return Ok(()),
                };
                let index = self.contents.len();
                self.contents.push(visible.clone());
                self.indexes.insert(upstream, index);
                if kind == "tool_use" {
                    self.partial.insert(index, String::new());
                }
                if visible["type"] == "thinking" && visible["signature"] == "" {
                    visible.as_object_mut().unwrap().remove("signature");
                }
                self.output.push_back(frame(
                    json!({"type":"content_block_start","index":index,"content_block":visible}),
                ));
            }
            "content_block_delta" => {
                let Some(index) = self.indexes.get(&upstream).copied() else {
                    return Ok(());
                };
                let delta = &event["delta"];
                let field = match delta["type"].as_str() {
                    Some("text_delta") => "text",
                    Some("thinking_delta") => "thinking",
                    Some("signature_delta") => "signature",
                    Some("input_json_delta") => {
                        let target = self
                            .partial
                            .get_mut(&index)
                            .ok_or_else(|| err("unexpected tool arguments"))?;
                        target.push_str(
                            delta["partial_json"]
                                .as_str()
                                .ok_or_else(|| err("invalid tool argument delta"))?,
                        );
                        if target.len() > LIMIT {
                            return Err(err("tool arguments exceed size limit"));
                        }
                        event["index"] = json!(index);
                        self.output.push_back(frame(event));
                        return Ok(());
                    }
                    _ => return Ok(()),
                };
                let target = self.contents[index][field]
                    .as_str()
                    .unwrap_or("")
                    .to_owned()
                    + delta[field].as_str().unwrap_or("");
                if target.len() > LIMIT {
                    return Err(err("content block exceeds size limit"));
                }
                self.contents[index][field] = json!(target);
                event["index"] = json!(index);
                self.output.push_back(frame(event));
            }
            "content_block_stop" => {
                let Some(index) = self.indexes.remove(&upstream) else {
                    return Ok(());
                };
                self.output
                    .push_back(frame(json!({"type":"content_block_stop","index":index})));
                if let Some(args) = self.partial.remove(&index) {
                    if !args.is_empty() {
                        self.contents[index]["input"] = serde_json::from_str(&args)
                            .map_err(|_| err("invalid native tool arguments"))?;
                    }
                    self.lease.state.as_mut().unwrap().pending = Some(self.contents[index].clone());
                    self.finish("tool_use");
                }
            }
            "message_delta" => {
                if let Some(reason) = event["delta"]["stop_reason"].as_str() {
                    self.stop = reason.into();
                }
                if event["delta"]["stop_sequence"].as_str() == Some("usage_limit") {
                    self.limit_reached = true;
                }
            }
            "message_stop" => {
                self.close_open_blocks()?;
                self.lease.state.as_mut().unwrap().body = None;
                if self.limit_reached {
                    let limit = self.lease.state.as_ref().unwrap().limits.lock().unwrap().clone();
                    self.output.push_back(frame(crate::protocol::generation_error(
                        Some(429),
                        &json!({"error":{"type":"rate_limit_error"},"message_limit":limit}),
                    )));
                    self.done = true;
                    self.failed = true;
                    return Ok(());
                }
                let reason = self.stop.clone();
                self.finish(&reason);
            }
            _ => {}
        }
        Ok(())
    }
}

pub(crate) fn response(lease: Lease) -> HttpResponse {
    let model = lease.state.as_ref().unwrap().model.clone();
    let mut output = VecDeque::new();
    output.push_back(frame(json!({"type":"message_start","message":{"id":format!("msg_{}",uuid::Uuid::new_v4()),"type":"message","role":"assistant","model":model,"content":[],"stop_reason":null,"stop_sequence":null,"usage":{}}})));
    let state = Step {
        lease,
        output,
        indexes: HashMap::new(),
        contents: vec![],
        partial: HashMap::new(),
        done: false,
        failed: false,
        limit_reached: false,
        stop: "end_turn".into(),
    };
    let body = stream::unfold(Some(state), |state| async move {
        let mut state = state?;
        loop {
            if let Some(bytes) = state.output.pop_front() {
                if state.done && state.output.is_empty() {
                    if !state.failed {
                        state.lease.commit(state.contents.clone());
                    }
                    return Some((Ok(bytes), None));
                }
                return Some((Ok(bytes), Some(state)));
            }
            let next = state.lease.state.as_mut().unwrap().next().await;
            if let Err(error) = next.and_then(|event| state.process(event)) {
                return Some((Err(error), None));
            }
        }
    });
    HttpResponse {
        status: 200,
        headers: vec![
            ("content-type".into(), "text/event-stream".into()),
            (
                "x-claudeaccchat-context".into(),
                "stateful-append-only".into(),
            ),
        ],
        body: Box::pin(body),
    }
}

pub(crate) fn collect(events: &[Value]) -> Result<Value, TransportError> {
    let mut message = events
        .iter()
        .find(|v| v["type"] == "message_start")
        .map(|v| v["message"].clone())
        .ok_or_else(|| err("missing adapted message"))?;
    let mut content = Vec::<Value>::new();
    for event in events {
        let index = event["index"].as_u64().unwrap_or(0) as usize;
        match event["type"].as_str() {
            Some("content_block_start") => content.push(event["content_block"].clone()),
            Some("content_block_delta") => {
                let block = content
                    .get_mut(index)
                    .ok_or_else(|| err("invalid adapted content index"))?;
                let delta = &event["delta"];
                let key = match delta["type"].as_str() {
                    Some("text_delta") => "text",
                    Some("thinking_delta") => "thinking",
                    Some("signature_delta") => "signature",
                    Some("input_json_delta") => "partial_json",
                    _ => continue,
                };
                block[key] = json!(
                    block[key].as_str().unwrap_or("").to_owned()
                        + delta[if key == "partial_json" {
                            "partial_json"
                        } else {
                            key
                        }]
                        .as_str()
                        .unwrap_or("")
                );
            }
            Some("content_block_stop") => {
                if let Some(block) = content.get_mut(index)
                    && let Some(raw) = block.as_object_mut().unwrap().remove("partial_json")
                {
                    block["input"] = serde_json::from_str(raw.as_str().unwrap_or("{}"))
                        .map_err(|_| err("invalid adapted tool arguments"))?;
                }
            }
            Some("message_delta") => {
                message["stop_reason"] = event["delta"]["stop_reason"].clone();
            }
            _ => {}
        }
    }
    message["content"] = json!(content);
    Ok(message)
}

/// Reads up to the first event after `message_start` and returns the response with those bytes put back.
pub(crate) async fn first_event(mut response: HttpResponse) -> (HttpResponse, Option<Value>) {
    let mut parser = SseParser::new();
    let mut seen = Vec::new();
    let mut first = None;
    'read: while let Some(chunk) = response.body.next().await {
        let Ok(bytes) = &chunk else {
            seen.push(chunk);
            break;
        };
        let events = parser.feed(bytes);
        seen.push(chunk);
        for event in events {
            if let Ok(value) = serde_json::from_str::<Value>(&event.data)
                && value["type"] != "message_start"
            {
                first = Some(value);
                break 'read;
            }
        }
    }
    response.body = Box::pin(stream::iter(seen).chain(response.body));
    (response, first)
}
