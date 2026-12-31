use std::sync::Arc;
use crate::{Models, Route, AgentHook, CancelToken, Error, RunStop, Tools, boxed, BoxFuture, ir};
use crate::api_keys::agentrouter_upstream_busy;
use crate::types::ModelRef;
use ir::Block;
use ncore::{Agent, CachePolicy, RunOptions, Generation};
use ncore_tokio::TokioClock;

impl Models {
    /// Includes the actual key when middleware selects it during transmission.
    pub async fn send(&self, provider: &str, route: &Route, request: &ir::Request, cancel: &CancelToken)
        -> (Result<Generation, Error>, Option<String>, u32)
    {
        crate::network::track(async {
            let core = self.network.core(provider, route.account.as_deref().unwrap_or_default());
            core.as_ref().unwrap_or(self.core_of(route)).generate(&route.endpoint, request, &route.options, cancel).await
        }).await
    }

    /// Runs `future` and tells which account its last request went through.
    pub async fn watch_account<T>(&self, future: impl Future<Output = T>) -> (T, Option<String>) {
        let (output, account, _) = crate::network::track(future).await;
        (output, account)
    }

    pub async fn generate(&self, route: &Route, request: &ir::Request, cancel: &CancelToken) -> Result<Generation, Error> {
        self.core_of(route).generate(&route.endpoint, request, &route.options, cancel).await
    }

    pub(crate) fn core_of<'a>(&'a self, route: &'a Route) -> &'a ncore::Core {
        route.core.as_ref().unwrap_or(&self.core)
    }

    pub fn agent<'a>(&'a self, route: &'a Route, tools: &'a dyn Tools, hook: Arc<dyn AgentHook>, portable: bool) -> RoutedAgent<'a> {
        let agent = Agent::new(self.core_of(route), &route.endpoint, Arc::new(TokioClock)).tools(tools).hook(hook);
        let agent = if portable { agent.hook(Arc::new(PortableAgentRouterHistory)) } else { agent };
        RoutedAgent { agent, route }
    }

    pub fn failover(&self, model: &ModelRef, route: &Route, stop: &mut RunStop, streaming: bool) -> Option<crate::ProviderError> {
        if let (RunStop::Failed(Error::Provider(e)), Some(account)) = (stop, &route.account)
            && !model.fast
            && (matches!(model.provider_id.as_str(), "gemini" | "claudeaccchat") || !streaming)
            && self.limited(model, account, e)
            && (!streaming || model.provider_id == "claudeaccchat")
        {
            return Some(e.clone());
        }
        None
    }
}

pub struct RoutedAgent<'a> {
    agent: Agent<'a>,
    route: &'a Route,
}

impl RoutedAgent<'_> {
    pub fn run(&self, request: ir::Request, cancel: &CancelToken) -> impl futures_util::Stream<Item = crate::LoopEvent> + Unpin + '_ {
        let mut generate = self.route.options.clone();
        generate.cache.get_or_insert_with(CachePolicy::default);
        let options = RunOptions {
            generate,
            cancel: cancel.clone(),
            restart_streams: false,
            max_steps: 1000,
            ..RunOptions::default()
        };
        self.agent.run(request, options)
    }
}

pub fn preserves_reasoning(model: &str, provider: &str) -> bool {
    model == provider && matches!(provider, "workbuddy-account" | "deepai-account")
}

const RETRY_DELAYS: [u64; 6] = [1, 2, 5, 10, 10, 30];

/// The pause before the next attempt and how many attempts there are, None when unlimited.
pub fn retry_delay(model: &str, stop: &RunStop, retries: u32) -> Option<(u64, Option<u32>)> {
    // DeepAI may bill a failed request, so only its 409 comes back: the chat's request cut a moment ago still holds the session
    if model == "deepai-account" {
        let busy = matches!(stop, RunStop::Failed(Error::Provider(e)) if e.status == Some(409));
        return (busy && retries < 3).then_some((2, Some(3)));
    }
    let transient = match stop {
        RunStop::Failed(Error::Provider(e))
            if needs_portable_history(model, stop)
                || (model == "agentrouter"
                    && agentrouter_upstream_busy(&e.message)) =>
        {
            return Some((if retries < 5 { 1 } else { 5 }, None));
        }
        RunStop::Failed(Error::Provider(e)) => e.kind.is_transient(),
        RunStop::Failed(Error::Transport(_)) => true,
        _ => false,
    };
    let delay = RETRY_DELAYS.get(retries as usize).copied().filter(|_| transient)?;
    Some((delay, Some(RETRY_DELAYS.len() as u32)))
}

pub fn needs_portable_history(model: &str, stop: &RunStop) -> bool {
    let RunStop::Failed(Error::Provider(error)) = stop else {
        return false;
    };
    model == "agentrouter"
        && error
            .message
            .split_once("The requested item was created under a different ")
            .is_some_and(|(_, resource)| {
                resource.starts_with("Azure OpenAI resource.")
                    || resource.starts_with("*** OpenAI resource.")
            })
}

struct PortableAgentRouterHistory;

impl AgentHook for PortableAgentRouterHistory {
    fn before_step<'a>(
        &'a self,
        _step: u32,
        request: &'a mut ir::Request,
    ) -> BoxFuture<'a, Result<(), String>> {
        // Tool results refer to call_id. The separate Responses item id belongs to Azure.
        request.messages.retain_mut(|message| {
            message.content.retain_mut(|block| match block {
                Block::Thinking(_) | Block::Opaque(_) => false,
                Block::ToolCall(call) => {
                    call.sig = None;
                    true
                }
                _ => true,
            });
            !message.content.is_empty()
        });
        boxed(async { Ok(()) })
    }
}
