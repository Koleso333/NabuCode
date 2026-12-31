use crate::{Route, Router, types::{Model, Quota}};
use ncore::{CancelToken, InboundRequest, PassthroughOptions, PassthroughResponse};
use std::time::{Duration, SystemTime};

const ID: &str = "claude-account";

fn monitor_error(error: &str) -> String {
    let status = error.split_once("(HTTP ").and_then(|(_, s)| s.split_once(')'))
        .and_then(|(code, _)| code.parse::<u16>().ok());
    match status {
        Some(code) => format!("Сервис квот Claude вернул HTTP {code}"),
        None => "Ошибка получения данных от сервиса квот Claude".into(),
    }
}

impl Router {
    pub fn claude_models(&self) -> Vec<Model> {
        if !self.models.switches.enabled(ID) { return vec![] }
        let Some(mut provider) = self.models.claude.provider() else { return vec![] };
        let hidden = self.hidden_models();
        provider.models.retain(|m| !hidden.iter().any(|k| k.provider_id == ID && k.model_id == m.id));
        provider.models
    }

    pub fn claude_message_usage(&self, key: &str, since: SystemTime) -> Option<Vec<Quota>> {
        let state = self.models.claude.state.lock().unwrap();
        let limits = state.entries.iter().find(|e| e.key == key)?.plugin.message_limits()?;
        if limits.observed_at < since { return None }
        let windows = [("5h", limits.five_hour), ("week", limits.seven_day)].into_iter().filter_map(|(family, window)| {
            let reset = window.resets_at.and_then(|n| chrono::DateTime::from_timestamp(n.try_into().ok()?, 0));
            Some(Quota {
                family:family.into(), remaining:(1. - window.used_percent? / 100.).clamp(0., 1.),
                reset:reset.map(|t| t.to_rfc3339()),
            })
        }).collect();
        Some(windows)
    }

    pub async fn claude_usage(&self, key: &str, max_age: Duration) -> Result<Vec<Quota>, String> {
        let accounts = &self.models.claude;
        let plugin = accounts.state.lock().unwrap().entries.iter()
            .find(|e| e.key == key).map(|e| e.plugin.clone()).ok_or("Аккаунт Claude не найден")?;
        let usage = plugin.usage_with_max_age(&*accounts.transport(key), max_age).await.map_err(|e| monitor_error(&e.to_string()))?;
        if usage.stale { return Err(monitor_error(usage.refresh_error.as_deref().unwrap_or_default())) }
        let windows = super::check::windows(&usage.value);
        if let Some(entry) = accounts.state.lock().unwrap().entries.iter_mut().find(|e| e.key == key) {
            entry.quota.clone_from(&windows);
        }
        Ok(windows)
    }

    /// Preserve native Messages tool blocks, cache markers and stream events.
    pub async fn claude_response(&self, route: &Route, mut request: InboundRequest) -> Result<PassthroughResponse, String> {
        if request.method != "POST" || !matches!(request.path_and_query.as_str(), "/v1/messages" | "/v1/messages/count_tokens") {
            return Err("Неизвестный метод Claude".into());
        }
        request.headers.retain(|(name, _)| matches!(name.as_str(), "anthropic-version" | "anthropic-beta"));
        request.headers.push(("content-type".into(), "application/json".into()));
        request.headers.extend(route.options.headers.clone());
        self.models.core_of(route).passthrough(&route.endpoint, request, PassthroughOptions::default(), &CancelToken::new())
            .await.map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ir, types::ModelRef, PassthroughBody};
    use crate::{BoxFuture, boxed, events::Events};
    use futures_util::StreamExt;
    use ncore::{HttpRequest, HttpResponse, Transport, TransportError, rt::header};
    use ncore_tokio::HyperTransport;
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Mock(Mutex<Vec<HttpRequest>>);

    #[test]
    fn quota_errors_keep_only_the_status() {
        assert_eq!(monitor_error("/api/oauth/usage failed (HTTP 429) private body"), "Сервис квот Claude вернул HTTP 429");
        assert!(!monitor_error("private body").contains("private"));
    }

    impl Transport for Mock {
        fn send(&self, req: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, TransportError>> {
            let body = if req.url.contains("/count_tokens") {
                r#"{"input_tokens":27}"#
            } else {
                "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":3}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
            };
            let headers = if req.url.contains("/count_tokens") { vec![] } else { vec![
                ("anthropic-ratelimit-unified-5h-utilization".into(), "0.33".into()),
                ("anthropic-ratelimit-unified-5h-reset".into(), "1900000000".into()),
                ("anthropic-ratelimit-unified-7d-utilization".into(), "0.76".into()),
            ] };
            self.0.lock().unwrap().push(req);
            boxed(async move {
                Ok(HttpResponse { status: 200, headers, body: Box::pin(futures_util::stream::once(async move { Ok(body.into()) })) })
            })
        }
    }

    #[tokio::test]
    async fn native_requests_preserve_blocks_and_use_the_same_session() {
        let dir = std::env::temp_dir().join(format!("nabu-claude-{}", crate::accounts_file::new_key()));
        std::fs::create_dir(&dir).unwrap();
        let transport = Arc::new(Mock::default());
        let router = Router::load(&dir, Arc::new(HyperTransport::new()), transport.clone(), None, Events::new(|_| {}));
        let accounts = &router.models.claude;
        let key = accounts.file.add(serde_json::from_value(json!({
            "accessToken":"fixture", "expiresAt":4102444800000u64, "accountUuid":"test"
        })).unwrap());
        let mut entry = super::super::entry(&accounts.file, key.clone(), None);
        entry.status = crate::types::AccountStatus::Work;
        entry.models.push(Model { id:"m".into(), name:"M".into(), family:"claude".into(), efforts:vec![],
            context:0, output:0, images:false, fast:false, older:false });
        accounts.state.lock().unwrap().entries.push(entry);
        assert_eq!(router.claude_models().len(), 1);
        let started = SystemTime::now();
        for path in ["/v1/messages", "/v1/messages/count_tokens"] {
            let mut body = json!({"model":"m","messages":[{"role":"user","content":"test"}],"tools":[{"name":"example"}]});
            if path == "/v1/messages" { body["stream"] = json!(true); }
            let request = InboundRequest {
                method:"POST".into(), path_and_query:path.into(), body:body.to_string().into(),
                headers:vec![("anthropic-beta".into(),"example".into()),("authorization".into(),"local-only".into())],
            };
            let model = ModelRef { provider_id: ID.into(), model_id:"m".into(), variant:None, fast:false };
            let route = router.models.route("one", &model, &mut ir::Request::default()).unwrap();
            let reply = router.claude_response(&route, request).await.unwrap();
            match reply.body {
                PassthroughBody::Full { bytes, .. } => assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap()["input_tokens"], 27),
                PassthroughBody::Stream(mut stream) => {
                    while let Some(chunk) = stream.next().await { chunk.unwrap(); }
                    assert_eq!(stream.observation().stop_reason.as_deref(), Some("end_turn"));
                    assert_eq!(stream.observation().usage.output_total, Some(3));
                }
            }
        }
        let windows = router.claude_message_usage(&key, started).unwrap();
        assert_eq!(windows.len(), 2);
        assert!((windows[0].remaining - 0.67).abs() < 1e-8);
        assert!(windows[0].reset.is_some());
        assert!((windows[1].remaining - 0.24).abs() < 1e-8);
        assert!(router.claude_message_usage(&key, SystemTime::now() + Duration::from_secs(1)).is_none());
        let seen = transport.0.lock().unwrap();
        assert_eq!(seen.len(), 2);
        for req in seen.iter() {
            assert_eq!(header(&req.headers, "authorization"), Some("Bearer fixture"));
            assert!(header(&req.headers, "anthropic-beta").unwrap().contains("example"));
            assert_eq!(serde_json::from_slice::<Value>(&req.body).unwrap()["tools"][0]["name"], "example");
        }
        let session = |i: usize| header(&seen[i].headers, ncore_claudesub::SESSION_HEADER).unwrap();
        assert_eq!(session(0), session(1));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
