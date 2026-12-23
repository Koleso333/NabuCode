use super::*;
use futures_util::StreamExt;
use ncore::core::ProviderError;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::time::{Duration, Instant, sleep_until};

const ID: &str = "chatgpt-account";
const DELAYS: [u64; 5] = [60, 90, 180, 300, 1200];

fn eligible(plan: Option<&str>) -> bool {
    matches!(
        plan.unwrap_or_default().to_ascii_lowercase().as_str(),
        "plus" | "pro" | "prolite" | "pro_lite" | "team" | "business" | "enterprise" | "edu"
    )
}

/// What a refusal says; the response stays whole.
pub(crate) async fn refusal_words(response: ncore::HttpResponse) -> (ncore::HttpResponse, String) {
    let ncore::HttpResponse { status, headers, mut body } = response;
    let mut raw = Vec::new();
    while let Some(Ok(chunk)) = body.next().await {
        raw.extend_from_slice(&chunk);
    }
    let words = ProviderError::parse(ncore::core::Format::OpenAiResponses, Some(status), raw.clone().into()).message;
    let body = Box::pin(futures_util::stream::once(async move { Ok(raw.into()) }));
    (ncore::HttpResponse { status, headers, body }, words)
}

fn usage_member(e: &Entry) -> bool {
    eligible(e.plan.as_deref())
        && !e.models.is_empty()
        && matches!(e.status, AccountStatus::Work | AccountStatus::Limit { .. })
}

// Only expose normalized windows. Neither account identifiers nor backend JSON leave here.
fn usage_row(e: &Entry) -> Value {
    let window = |family: &str| {
        e.quota.iter().find(|q| q.family == family).map(|q| {
        json!({"remainingPercent": q.remaining * 100.0,
            "resetAtMs": q.reset.as_deref().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.timestamp_millis())})
    })
    };
    json!({"updatedAtMs":e.fetched_at_ms,"limited": matches!(e.status, AccountStatus::Limit { .. }),
        "fiveHour":window("5h"), "weekly":window("week")})
}

impl ChatGptAccounts {
    fn paid(&self, e: &Entry) -> bool {
        e.status == AccountStatus::Work && self.file.enabled(&e.key) && eligible(e.plan.as_deref())
    }
}

impl crate::Router {
    pub fn codex_usage(&self) -> Vec<Value> {
        if !self.models.switches.enabled(ID) {
            return vec![];
        }
        let accounts = &self.models.chatgpt;
        accounts
            .state
            .lock()
            .unwrap()
            .entries
            .iter()
            .filter(|e| usage_member(e) && accounts.file.enabled(&e.key))
            .map(usage_row)
            .collect()
    }

    pub async fn reload_codex_usage(&self) -> (usize, usize) {
        if !self.models.switches.enabled(ID) {
            return (0, 0);
        }
        let (_, updated, total) = self.models.chatgpt.poll_matching(usage_member, true).await;
        (updated, total)
    }

    pub fn codex_available(&self) -> bool {
        let accounts = &self.models.chatgpt;
        self.models.switches.enabled(ID)
            && accounts
                .state
                .lock()
                .unwrap()
                .entries
                .iter()
                .any(|e| accounts.paid(e) && !e.models.is_empty())
    }

    /// Keep native model instructions, tool capabilities and reasoning settings intact.
    pub fn codex_models(&self) -> Vec<Value> {
        if !self.models.switches.enabled(ID) {
            return vec![];
        }
        let hidden = self.hidden_models();
        let accounts = &self.models.chatgpt;
        let state = accounts.state.lock().unwrap();
        let mut seen = std::collections::HashSet::new();
        let mut models = vec![];
        for entry in state.entries.iter().filter(|e| accounts.paid(e)) {
            for model in entry.catalog["models"].as_array().into_iter().flatten() {
                let Some(id) = model["slug"].as_str() else {
                    continue;
                };
                if entry.models.iter().any(|m| m.id == id)
                    && !hidden
                        .iter()
                        .any(|m| m.provider_id == ID && m.model_id == id)
                    && seen.insert(id)
                {
                    let mut native = model.clone();
                    native["supported_in_api"] = json!(true);
                    models.push(native);
                }
            }
        }
        models.sort_by_key(|m| m["priority"].as_i64().unwrap_or(i64::MAX));
        models
    }

    pub async fn codex_response(
        &self,
        session: &str,
        body: &Value,
        compact: bool,
        turn_state: Option<String>,
    ) -> Result<(String, ncore::HttpResponse, u32), String> {
        let model = body["model"].as_str().ok_or("Missing model")?;
        if !self.codex_models().iter().any(|m| m["slug"] == model) {
            return Err("Model unavailable".into());
        }
        let accounts = &self.models.chatgpt;
        let mut attempts = 0;
        let mut tried = std::collections::HashSet::new();
        let mut previous = None;
        loop {
            let selected = {
                let mut state = accounts.state.lock().unwrap();
                let previous = state.sessions.get(session);
                let candidate = state
                    .entries
                    .iter()
                    .filter(|e| {
                        accounts.paid(e)
                            && !tried.contains(&e.key)
                            && e.models.iter().any(|m| m.id == model)
                    })
                    .max_by(|a, b| {
                        (previous == Some(&a.key))
                            .cmp(&(previous == Some(&b.key)))
                            .then_with(|| headroom(a).total_cmp(&headroom(b)))
                    })
                    .map(|e| (e.key.clone(), e.plugin.clone()));
                if let Some((key, _)) = &candidate {
                    state.sessions.insert(session.into(), key.clone());
                }
                candidate
            };
            let Some((key, plugin)) = selected else {
                return previous.ok_or_else(|| "No working ChatGPT Plus or higher account".into());
            };
            attempts += 1;
            let response = plugin
                .codex_response(
                    &*accounts.transport(&key),
                    body.to_string().into(),
                    compact,
                    if attempts == 1 {
                        turn_state.clone()
                    } else {
                        None
                    },
                )
                .await
                .map_err(|e| e.to_string())?;
            if response.status != 429 {
                return Ok((key, response, attempts));
            }
            let (response, words) = refusal_words(response).await;
            accounts.limited(&key, &words);
            tried.insert(key.clone());
            previous = Some((key, response, attempts));
        }
    }

    pub async fn refresh_chatgpt_quota(&self, key: Option<&str>) -> Result<usize, String> {
        if !self.models.switches.enabled(ID) {
            return Err("ChatGPT отключён".into());
        }
        let (_, updated, total) = self.models.chatgpt.poll_quota(key, true).await;
        if total == 0 {
            return Err("Нет включённых аккаунтов".into());
        }
        if updated < total {
            return Err(format!(
                "Обновлено {updated} из {total}. Для остальных сохранены прежние квоты."
            ));
        }
        Ok(updated)
    }

    /// Opt in only in the standalone server. Coalesce bursts and sleep when idle.
    pub fn chatgpt_quota_worker(self: &Arc<Self>) -> mpsc::Sender<()> {
        self.models.chatgpt.state.lock().unwrap().adaptive_quota = true;
        let router = Arc::downgrade(self);
        quota_worker(move || {
            let router = router.upgrade();
            async move {
                let router = router?;
                if !router.models.switches.enabled(ID) {
                    return None;
                }
                let (changed, _, total) = router.models.chatgpt.poll_quota(None, false).await;
                (total > 0).then_some(changed)
            }
        })
    }
}

fn quota_worker<F, Fut>(poll: F) -> mpsc::Sender<()>
where
    F: Fn() -> Fut + Send + 'static,
    Fut: Future<Output = Option<bool>> + Send + 'static,
{
    let (tx, mut rx) = mpsc::channel(1);
    tokio::spawn(async move {
        while rx.recv().await.is_some() {
            let mut step = 0;
            let mut last = Instant::now();
            loop {
                tokio::select! {
                    _ = sleep_until(last + Duration::from_secs(DELAYS[step])) => {},
                    event = rx.recv(), if step > 0 => {
                        event?;
                        step = 0;
                        continue
                    }
                }
                let active = rx.try_recv().is_ok();
                let Some(changed) = poll().await else { break };
                last = Instant::now();
                step = if active || changed { 0 } else { step + 1 };
                if step == DELAYS.len() {
                    break;
                }
            }
        }
        Some(())
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(start_paused = true)]
    async fn polling_backs_off_sleeps_and_restarts() {
        let (tx, mut calls) = mpsc::unbounded_channel();
        let wake = quota_worker(move || {
            tx.send(Instant::now()).unwrap();
            std::future::ready(Some(false))
        });
        wake.send(()).await.unwrap();
        for delay in [60, 90, 180, 300, 1200] {
            let start = Instant::now();
            assert_eq!(
                calls.recv().await.unwrap() - start,
                Duration::from_secs(delay)
            );
        }
        tokio::time::sleep(Duration::from_secs(2400)).await;
        assert!(calls.try_recv().is_err());
        let start = Instant::now();
        wake.send(()).await.unwrap();
        assert_eq!(calls.recv().await.unwrap() - start, Duration::from_secs(60));
        wake.send(()).await.unwrap();
        assert_eq!(
            calls.recv().await.unwrap() - start,
            Duration::from_secs(120)
        );
    }

    #[tokio::test]
    async fn catalog_only_contains_working_paid_models() {
        let dir = std::env::temp_dir().join(crate::accounts_file::new_key());
        let router = crate::Router::new(&dir);
        let accounts = &router.models.chatgpt;
        let add = |plan: &str, slug: &str| {
            let mut item = entry(&accounts.file, slug.into(), None);
            item.plan = Some(plan.into());
            item.status = AccountStatus::Work;
            let info = json!({"slug":slug,"visibility":"list","base_instructions":"native"});
            item.models
                .push(crate::models::openai_model(&info).unwrap());
            item.catalog = json!({"models":[info]});
            accounts.state.lock().unwrap().entries.push(item);
        };
        add("Free", "free-only");
        assert!(!router.codex_available());
        add("Plus", "paid");
        assert!(router.codex_available());
        let models = router.codex_models();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0]["slug"], "paid");
        assert_eq!(models[0]["base_instructions"], "native");
        {
            let mut state = accounts.state.lock().unwrap();
            let e = &mut state.entries[1];
            e.email = Some("private@example.org".into());
            e.fetched_at_ms = Some(1700000000123);
            e.quota = vec![Quota {
                family: "5h".into(),
                remaining: 0.75,
                reset: Some("2027-01-15T08:00:00Z".into()),
            }];
        }
        let mut row = json!({"updatedAtMs":1700000000123_u64,"limited":false,
            "fiveHour":{"remainingPercent":75.0,"resetAtMs":1800000000000_u64},"weekly":null});
        assert_eq!(router.codex_usage(), vec![row.clone()]);
        add("Pro", "other");
        assert_eq!(router.codex_usage().len(), 2);
        accounts.limited("other", "limit");
        accounts.limited("paid", "limit");
        row["limited"] = json!(true);
        assert_eq!(router.codex_usage()[0], row);
        assert!(!router.codex_available());
        assert!(router.codex_models().is_empty());
    }

    #[test]
    fn only_known_paid_plans() {
        for plan in ["Plus", "PRO", "team", "Business", "enterprise", "Edu"] {
            assert!(eligible(Some(plan)));
        }
        for plan in [None, Some("Free"), Some("Go"), Some("unknown")] {
            assert!(!eligible(plan));
        }
    }
}
