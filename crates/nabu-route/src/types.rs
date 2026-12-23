use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Event {
    ProvidersChanged,
    /// The provider's accounts, usage or switch changed.
    ProviderUpdated { provider: String },
    ProviderLoginFailed { provider: String, message: String },
    /// A new verification QR of the account (base64 PNG); it changes while the page waits for a scan.
    /// `error` with an empty QR: the verification stopped.
    ProviderVerification {
        provider: String,
        email: String,
        qr: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    AntigravityAccounts { accounts: Vec<Account> },
    AntigravityLoginFailed { message: String },
    AntigravityQuota { quota: Vec<Quota> },
    ClaudeAccounts { accounts: Vec<Account> },
    ClaudeQuota { quota: Vec<Quota> },
    ChatGptAccounts { accounts: Vec<Account> },
    ChatGptQuota { quota: Vec<Quota> },
    ChatGptLoginFailed { message: String },
    GrokAccounts { accounts: Vec<Account> },
    GrokQuota { quota: Vec<Quota> },
    GrokLoginFailed { message: String },
    ZCodeAccounts { accounts: Vec<Account> },
    ZCodeQuota { quota: Vec<Quota> },
    ZCodeLoginFailed { message: String },
    WorkBuddyAccounts { accounts: Vec<Account> },
    WorkBuddyCredits { credits: Option<Credits> },
    WorkBuddyLoginFailed { message: String },
    DeepAiAccounts { accounts: Vec<Account> },
    DeepAiCredits { credits: Option<Credits> },
    DeepAiLoginFailed { message: String },
    AgentRouterAccounts { accounts: Vec<Account> },
    CoArenaAccounts { accounts: Vec<Account> },
    ClaudenAccounts { accounts: Vec<Account> },
    GeminiAccounts { accounts: Vec<Account> },
    NvidiaBuildAccounts { accounts: Vec<Account> },
    CoArenaQuota { quota: CoArenaQuota },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub models: Vec<Model>,
    #[serde(default)]
    pub custom: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProviderAuth {
    Account,
    Key,
    Custom,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderEntry {
    pub id: String,
    pub name: String,
    pub auth: ProviderAuth,
    /// Accounts or keys added; a custom provider counts as one.
    pub accounts: usize,
    pub enabled: bool,
    /// Every turned-on account or key ended with an error.
    #[serde(default)]
    pub failed: bool,
    /// The first check after startup has not finished yet.
    #[serde(default)]
    pub loading: bool,
}

/// What a usage bar counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UsageUnit {
    /// `used` and `total` are shares, `total` is 1.
    Share,
    Credits,
    Usd,
}

/// One bar of a provider's usage, the same for quotas, credits and money.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageBar {
    /// The provider's own name of the window or model family (`5h`, `week`, `claude`); none for credits and money.
    pub label: Option<String>,
    pub unit: UsageUnit,
    pub used: f64,
    pub total: f64,
    /// RFC 3339 time.
    pub reset: Option<String>,
    /// The window starts with the first request, so its reset isn't counting yet.
    #[serde(default)]
    pub idle: bool,
    /// Some keys weren't checked, so the sum is short.
    #[serde(default)]
    pub partial: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProviderProtocol {
    OpenAiChat,
    OpenAiResponses,
    AnthropicMessages,
    Gemini,
}

/// How much of a custom provider the user sets by hand.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CustomKind {
    /// Address and key; the protocol and models are found by the server and re-read on every start.
    Auto,
    #[default]
    Standard,
    /// Several keys, headers and a protocol per model.
    Advanced,
}

/// A model of a custom provider; a limit of 0 is unknown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomModel {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub context: u64,
    /// Most tokens a request may send, when the provider caps it below the context.
    #[serde(default)]
    pub input: u64,
    #[serde(default)]
    pub output: u64,
    #[serde(default)]
    pub images: bool,
    #[serde(default)]
    pub efforts: Vec<String>,
    /// Overrides the provider's protocol for this model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<ProviderProtocol>,
}

fn turned_on() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomProviderConfig {
    /// Empty for a new provider: the server makes one from the name.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: CustomKind,
    pub protocol: ProviderProtocol,
    pub base_url: String,
    #[serde(default = "turned_on")]
    pub smart_routing: bool,
    pub models: Vec<CustomModel>,
    #[serde(default)]
    pub headers: std::collections::BTreeMap<String, String>,
}

/// A saved API key: never sent back whole.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomKey {
    pub id: String,
    /// Start and end of the key, like `sk-polza-…a91f`.
    pub hint: String,
    pub status: AccountStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomProvider {
    #[serde(flatten)]
    pub config: CustomProviderConfig,
    pub keys: Vec<CustomKey>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum CustomKeyInput {
    /// A saved key by its id.
    Keep(String),
    Value(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveCustomProvider {
    #[serde(flatten)]
    pub config: CustomProviderConfig,
    pub keys: Vec<CustomKeyInput>,
    pub edit: bool,
}

/// Asks a custom provider's address for its models; without `protocol` the protocol is found too.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeCustomProvider {
    /// A saved provider whose key is used when `key` is empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<ProviderProtocol>,
    #[serde(default)]
    pub headers: std::collections::BTreeMap<String, String>,
}

/// What a probe found: the address to save, which may differ from the typed one.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomProbe {
    pub protocol: ProviderProtocol,
    pub base_url: String,
    pub models: Vec<CustomModel>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub id: String,
    pub name: String,
    pub family: String,
    /// Reasoning effort levels the model accepts; empty when it has none.
    pub efforts: Vec<String>,
    pub context: u64,
    pub output: u64,
    pub images: bool,
    /// Accepts fast mode.
    #[serde(default)]
    pub fast: bool,
    /// An older model, listed apart from the current ones.
    #[serde(default)]
    pub older: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub email: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_credits: Option<f64>,
    /// Plan: `free`, `pro`, `ultra`, `max`, ...; `None` until checked.
    pub tier: Option<String>,
    pub status: AccountStatus,
    #[serde(default = "turned_on")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Credits {
    pub remaining: f64,
    pub total: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoArenaQuota {
    pub total_usd: f64,
    pub used_usd: f64,
    pub remaining_usd: f64,
    pub reset: Option<String>,
    pub partial: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum AccountStatus {
    Unchecked,
    Checking,
    Work,
    Limit { message: String },
    /// The site wants the person to scan a QR before it serves the account.
    Verification,
    Error { message: String },
}

/// Why an account cannot take a request for a model.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    Disabled,
    Unchecked,
    Verification,
    NoModel,
    NoEffort,
    NoCredits,
    Limit { message: String },
    Error { message: String },
}

impl Refusal {
    pub(crate) fn of_status(status: &AccountStatus) -> Option<Self> {
        Some(match status {
            AccountStatus::Work => return None,
            AccountStatus::Unchecked | AccountStatus::Checking => Self::Unchecked,
            AccountStatus::Verification => Self::Verification,
            AccountStatus::Limit { message } => Self::Limit { message: message.clone() },
            AccountStatus::Error { message } => Self::Error { message: message.clone() },
        })
    }

    pub(crate) fn of_models(models: &[Model], model: &ModelRef) -> Option<Self> {
        (!models.iter().any(|known| known.id == model.model_id)).then_some(Self::NoModel)
    }

    /// `of_models`, for providers whose accounts differ in thinking levels.
    pub(crate) fn of_effort(models: &[Model], model: &ModelRef) -> Option<Self> {
        let Some(known) = models.iter().find(|known| known.id == model.model_id) else {
            return Some(Self::NoModel);
        };
        model.variant.as_ref().is_some_and(|effort| !known.efforts.contains(effort)).then_some(Self::NoEffort)
    }
}

pub struct RefusedAccount {
    pub name: String,
    pub why: Refusal,
}

/// Quota of one model family: the share still left and when it next resets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quota {
    pub family: String,
    /// 0.0..=1.0
    pub remaining: f64,
    /// RFC 3339 time.
    pub reset: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ModelKey {
    #[serde(rename = "providerID")]
    pub provider_id: String,
    #[serde(rename = "modelID")]
    pub model_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelRef {
    #[serde(rename = "providerID")]
    pub provider_id: String,
    #[serde(rename = "modelID")]
    pub model_id: String,
    /// Reasoning effort.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fast: bool,
}

#[derive(Clone, Serialize)]
pub struct AccountDetails {
    /// Stable local id, never a credential.
    pub key: String,
    #[serde(flatten)]
    pub account: Account,
    pub usage: Vec<UsageBar>,
}
