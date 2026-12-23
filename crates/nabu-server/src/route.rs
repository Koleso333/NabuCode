use crate::sessions::redact;
use nabu_protocol as ui;
use nabu_route::types as route;

pub(crate) trait Convert<T> {
    fn convert(self) -> T;
}

impl<A: Convert<B>, B> Convert<Vec<B>> for Vec<A> {
    fn convert(self) -> Vec<B> {
        self.into_iter().map(Convert::convert).collect()
    }
}

impl<A: Convert<B>, B> Convert<Option<B>> for Option<A> {
    fn convert(self) -> Option<B> {
        self.map(Convert::convert)
    }
}

impl Convert<route::ModelRef> for &ui::ModelRef {
    fn convert(self) -> route::ModelRef {
        route::ModelRef {
            provider_id: self.provider_id.clone(),
            model_id: self.model_id.clone(),
            variant: self.variant.clone(),
            fast: self.fast,
        }
    }
}

impl Convert<ui::Event> for route::Event {
    fn convert(self) -> ui::Event {
        match self {
            Self::ProvidersChanged => ui::Event::ProvidersChanged,
            Self::ProviderUpdated { provider } => ui::Event::ProviderUpdated { provider },
            Self::ProviderLoginFailed { provider, message } => ui::Event::ProviderLoginFailed { provider, message },
            Self::ProviderVerification { provider, email, qr, error } => ui::Event::ProviderVerification { provider, email, qr, error },
            Self::AntigravityAccounts { accounts } => ui::Event::AntigravityAccounts { accounts: accounts.convert() },
            Self::AntigravityLoginFailed { message } => ui::Event::AntigravityLoginFailed { message },
            Self::AntigravityQuota { quota } => ui::Event::AntigravityQuota { quota: quota.convert() },
            Self::ClaudeAccounts { accounts } => ui::Event::ClaudeAccounts { accounts: accounts.convert() },
            Self::ClaudeQuota { quota } => ui::Event::ClaudeQuota { quota: quota.convert() },
            Self::ChatGptAccounts { accounts } => ui::Event::ChatGptAccounts { accounts: accounts.convert() },
            Self::ChatGptQuota { quota } => ui::Event::ChatGptQuota { quota: quota.convert() },
            Self::ChatGptLoginFailed { message } => ui::Event::ChatGptLoginFailed { message },
            Self::GrokAccounts { accounts } => ui::Event::GrokAccounts { accounts: accounts.convert() },
            Self::GrokQuota { quota } => ui::Event::GrokQuota { quota: quota.convert() },
            Self::GrokLoginFailed { message } => ui::Event::GrokLoginFailed { message },
            Self::ZCodeAccounts { accounts } => ui::Event::ZCodeAccounts { accounts: accounts.convert() },
            Self::ZCodeQuota { quota } => ui::Event::ZCodeQuota { quota: quota.convert() },
            Self::ZCodeLoginFailed { message } => ui::Event::ZCodeLoginFailed { message },
            Self::WorkBuddyAccounts { accounts } => ui::Event::WorkBuddyAccounts { accounts: accounts.convert() },
            Self::WorkBuddyCredits { credits } => ui::Event::WorkBuddyCredits { credits: credits.convert() },
            Self::WorkBuddyLoginFailed { message } => ui::Event::WorkBuddyLoginFailed { message },
            Self::DeepAiAccounts { accounts } => ui::Event::DeepAiAccounts { accounts: accounts.convert() },
            Self::DeepAiCredits { credits } => ui::Event::DeepAiCredits { credits: credits.convert() },
            Self::DeepAiLoginFailed { message } => ui::Event::DeepAiLoginFailed { message },
            Self::AgentRouterAccounts { accounts } => ui::Event::AgentRouterAccounts { accounts: accounts.convert() },
            Self::CoArenaAccounts { accounts } => ui::Event::CoArenaAccounts { accounts: accounts.convert() },
            Self::ClaudenAccounts { accounts } => ui::Event::ClaudenAccounts { accounts: accounts.convert() },
            Self::GeminiAccounts { accounts } => ui::Event::GeminiAccounts { accounts: accounts.convert() },
            Self::NvidiaBuildAccounts { accounts } => ui::Event::NvidiaBuildAccounts { accounts: accounts.convert() },
            Self::CoArenaQuota { quota } => ui::Event::CoArenaQuota { quota: quota.convert() },
        }
    }
}

impl Convert<ui::Model> for route::Model {
    fn convert(self) -> ui::Model {
        ui::Model {
            id: self.id,
            name: self.name,
            family: self.family,
            efforts: self.efforts,
            context: self.context,
            output: self.output,
            images: self.images,
            fast: self.fast,
            older: self.older,
        }
    }
}

impl Convert<ui::Provider> for route::Provider {
    fn convert(self) -> ui::Provider {
        ui::Provider {
            id: self.id,
            name: self.name,
            models: self.models.convert(),
            custom: self.custom,
        }
    }
}

impl Convert<ui::ProviderEntry> for route::ProviderEntry {
    fn convert(self) -> ui::ProviderEntry {
        ui::ProviderEntry {
            id: self.id,
            name: self.name,
            auth: self.auth.convert(),
            accounts: self.accounts,
            enabled: self.enabled,
            failed: self.failed,
            loading: self.loading,
        }
    }
}

impl Convert<ui::ProviderAuth> for route::ProviderAuth {
    fn convert(self) -> ui::ProviderAuth {
        match self {
            Self::Account => ui::ProviderAuth::Account,
            Self::Key => ui::ProviderAuth::Key,
            Self::Custom => ui::ProviderAuth::Custom,
        }
    }
}

impl Convert<ui::Account> for route::Account {
    fn convert(self) -> ui::Account {
        ui::Account {
            email: self.email,
            id: self.id,
            key: None,
            usage: Vec::new(),
            max_credits: self.max_credits,
            tier: self.tier,
            status: self.status.convert(),
            enabled: self.enabled,
        }
    }
}

impl Convert<ui::AccountStatus> for route::AccountStatus {
    fn convert(self) -> ui::AccountStatus {
        match self {
            Self::Unchecked => ui::AccountStatus::Unchecked,
            Self::Checking => ui::AccountStatus::Checking,
            Self::Work => ui::AccountStatus::Work,
            Self::Limit { message } => ui::AccountStatus::Limit { message },
            Self::Verification => ui::AccountStatus::Verification,
            Self::Error { message } => ui::AccountStatus::Error { message },
        }
    }
}

impl Convert<ui::RefusedAccount> for route::RefusedAccount {
    fn convert(self) -> ui::RefusedAccount {
        let why = match self.why {
            route::Refusal::Disabled => ui::Refusal::Disabled,
            route::Refusal::Unchecked => ui::Refusal::Unchecked,
            route::Refusal::Verification => ui::Refusal::Verification,
            route::Refusal::NoModel => ui::Refusal::NoModel,
            route::Refusal::NoEffort => ui::Refusal::NoEffort,
            route::Refusal::NoCredits => ui::Refusal::NoCredits,
            route::Refusal::Limit { message } => ui::Refusal::Limit { message: redact(&message) },
            route::Refusal::Error { message } => ui::Refusal::Error { message: redact(&message) },
        };
        ui::RefusedAccount { name: self.name, why }
    }
}

impl Convert<ui::UsageUnit> for route::UsageUnit {
    fn convert(self) -> ui::UsageUnit {
        match self {
            Self::Share => ui::UsageUnit::Share,
            Self::Credits => ui::UsageUnit::Credits,
            Self::Usd => ui::UsageUnit::Usd,
        }
    }
}

impl Convert<ui::Account> for route::AccountDetails {
    fn convert(self) -> ui::Account {
        ui::Account { key: Some(self.key), usage: self.usage.convert(), ..self.account.convert() }
    }
}

impl Convert<ui::UsageBar> for route::UsageBar {
    fn convert(self) -> ui::UsageBar {
        ui::UsageBar {
            label: self.label,
            unit: self.unit.convert(),
            used: self.used,
            total: self.total,
            reset: self.reset,
            idle: self.idle,
            partial: self.partial,
        }
    }
}

impl Convert<ui::Credits> for route::Credits {
    fn convert(self) -> ui::Credits {
        ui::Credits {
            remaining: self.remaining,
            total: self.total,
            reset: self.reset,
        }
    }
}

impl Convert<ui::Quota> for route::Quota {
    fn convert(self) -> ui::Quota {
        ui::Quota {
            family: self.family,
            remaining: self.remaining,
            reset: self.reset,
        }
    }
}

impl Convert<ui::CoArenaQuota> for route::CoArenaQuota {
    fn convert(self) -> ui::CoArenaQuota {
        ui::CoArenaQuota {
            total_usd: self.total_usd,
            used_usd: self.used_usd,
            remaining_usd: self.remaining_usd,
            reset: self.reset,
            partial: self.partial,
        }
    }
}

impl Convert<ui::CustomProvider> for route::CustomProvider {
    fn convert(self) -> ui::CustomProvider {
        ui::CustomProvider {
            config: self.config.convert(),
            keys: self.keys.convert(),
        }
    }
}

impl Convert<ui::CustomKey> for route::CustomKey {
    fn convert(self) -> ui::CustomKey {
        ui::CustomKey {
            id: self.id,
            hint: self.hint,
            status: self.status.convert(),
        }
    }
}

impl Convert<ui::CustomModel> for route::CustomModel {
    fn convert(self) -> ui::CustomModel {
        ui::CustomModel {
            id: self.id,
            name: self.name,
            context: self.context,
            input: self.input,
            output: self.output,
            images: self.images,
            efforts: self.efforts,
            protocol: self.protocol.convert(),
        }
    }
}

impl Convert<ui::CustomKind> for route::CustomKind {
    fn convert(self) -> ui::CustomKind {
        match self {
            Self::Auto => ui::CustomKind::Auto,
            Self::Standard => ui::CustomKind::Standard,
            Self::Advanced => ui::CustomKind::Advanced,
        }
    }
}

impl Convert<ui::ProviderProtocol> for route::ProviderProtocol {
    fn convert(self) -> ui::ProviderProtocol {
        match self {
            Self::OpenAiChat => ui::ProviderProtocol::OpenAiChat,
            Self::OpenAiResponses => ui::ProviderProtocol::OpenAiResponses,
            Self::AnthropicMessages => ui::ProviderProtocol::AnthropicMessages,
            Self::Gemini => ui::ProviderProtocol::Gemini,
        }
    }
}

impl Convert<ui::CustomProviderConfig> for route::CustomProviderConfig {
    fn convert(self) -> ui::CustomProviderConfig {
        ui::CustomProviderConfig {
            id: self.id,
            name: self.name,
            kind: self.kind.convert(),
            protocol: self.protocol.convert(),
            base_url: self.base_url,
            smart_routing: self.smart_routing,
            models: self.models.convert(),
            headers: self.headers,
        }
    }
}

impl Convert<ui::CustomProbe> for route::CustomProbe {
    fn convert(self) -> ui::CustomProbe {
        ui::CustomProbe {
            protocol: self.protocol.convert(),
            base_url: self.base_url,
            models: self.models.convert(),
        }
    }
}

impl Convert<ui::ModelKey> for route::ModelKey {
    fn convert(self) -> ui::ModelKey {
        ui::ModelKey {
            provider_id: self.provider_id,
            model_id: self.model_id,
        }
    }
}

impl Convert<route::Model> for ui::Model {
    fn convert(self) -> route::Model {
        route::Model {
            id: self.id,
            name: self.name,
            family: self.family,
            efforts: self.efforts,
            context: self.context,
            output: self.output,
            images: self.images,
            fast: self.fast,
            older: self.older,
        }
    }
}

impl Convert<route::Provider> for ui::Provider {
    fn convert(self) -> route::Provider {
        route::Provider {
            id: self.id,
            name: self.name,
            models: self.models.convert(),
            custom: self.custom,
        }
    }
}

impl Convert<route::ModelKey> for ui::ModelKey {
    fn convert(self) -> route::ModelKey {
        route::ModelKey {
            provider_id: self.provider_id,
            model_id: self.model_id,
        }
    }
}

impl Convert<route::SaveCustomProvider> for ui::SaveCustomProvider {
    fn convert(self) -> route::SaveCustomProvider {
        route::SaveCustomProvider {
            config: self.config.convert(),
            keys: self.keys.convert(),
            edit: self.edit,
        }
    }
}

impl Convert<route::CustomProviderConfig> for ui::CustomProviderConfig {
    fn convert(self) -> route::CustomProviderConfig {
        route::CustomProviderConfig {
            id: self.id,
            name: self.name,
            kind: self.kind.convert(),
            protocol: self.protocol.convert(),
            base_url: self.base_url,
            smart_routing: self.smart_routing,
            models: self.models.convert(),
            headers: self.headers,
        }
    }
}

impl Convert<route::CustomModel> for ui::CustomModel {
    fn convert(self) -> route::CustomModel {
        route::CustomModel {
            id: self.id,
            name: self.name,
            context: self.context,
            input: self.input,
            output: self.output,
            images: self.images,
            efforts: self.efforts,
            protocol: self.protocol.convert(),
        }
    }
}

impl Convert<route::CustomKind> for ui::CustomKind {
    fn convert(self) -> route::CustomKind {
        match self {
            Self::Auto => route::CustomKind::Auto,
            Self::Standard => route::CustomKind::Standard,
            Self::Advanced => route::CustomKind::Advanced,
        }
    }
}

impl Convert<route::ProviderProtocol> for ui::ProviderProtocol {
    fn convert(self) -> route::ProviderProtocol {
        match self {
            Self::OpenAiChat => route::ProviderProtocol::OpenAiChat,
            Self::OpenAiResponses => route::ProviderProtocol::OpenAiResponses,
            Self::AnthropicMessages => route::ProviderProtocol::AnthropicMessages,
            Self::Gemini => route::ProviderProtocol::Gemini,
        }
    }
}

impl Convert<route::CustomKeyInput> for ui::CustomKeyInput {
    fn convert(self) -> route::CustomKeyInput {
        match self {
            Self::Keep(key) => route::CustomKeyInput::Keep(key),
            Self::Value(key) => route::CustomKeyInput::Value(key),
        }
    }
}

impl Convert<route::ProbeCustomProvider> for ui::ProbeCustomProvider {
    fn convert(self) -> route::ProbeCustomProvider {
        route::ProbeCustomProvider {
            provider: self.provider,
            base_url: self.base_url,
            key: self.key,
            protocol: self.protocol.convert(),
            headers: self.headers,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_events_keep_their_payload() {
        let events = [
            route::Event::ProviderVerification {
                provider: "aistudio".into(), email: "local@example.test".into(),
                qr: String::new(), error: Some("expired".into()),
            },
            route::Event::ChatGptAccounts {
                accounts: vec![route::Account {
                    email: "local@example.test".into(), id: Some("id".into()), max_credits: None, tier: None,
                    status: route::AccountStatus::Limit { message: "limited".into() }, enabled: false,
                }],
            },
            route::Event::DeepAiCredits {
                credits: Some(route::Credits { remaining: 1.5, total: 10.0, reset: None }),
            },
        ];
        for event in events {
            let expected = serde_json::to_value(&event).unwrap();
            let converted: ui::Event = event.convert();
            assert_eq!(serde_json::to_value(converted).unwrap(), expected);
        }
    }
}
