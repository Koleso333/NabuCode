use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::types::{
    AccountStatus, CustomKey, CustomKeyInput, CustomKind, CustomModel, CustomProbe, CustomProvider,
    CustomProviderConfig, Model, ModelRef, ProbeCustomProvider, Provider, ProviderProtocol,
    SaveCustomProvider,
};
use ncore::rt::{BoxFuture, boxed};
use ncore::{
    CancelToken, Core, Endpoint, Error, Format, GenerateOptions, HttpRequest, HttpResponse,
    InboundRequest, Middleware, Next, PassthroughBody, PassthroughOptions, RequestCtx,
};
use reqwest::Url;
use reqwest::header::{HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::models::Route;

const ANTHROPIC_VERSION: &str = "2023-06-01";
// Anthropic refuses a request without max_tokens
const ANTHROPIC_MAX_TOKENS: u64 = 32_000;

pub struct CustomProviders {
    pub(crate) network: crate::network::Network,
    path: PathBuf,
    providers: Mutex<Result<BTreeMap<String, StoredProvider>, String>>,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredProvider {
    config: CustomProviderConfig,
    keys: Vec<StoredKey>,
    #[serde(skip)]
    routing: Arc<Mutex<KeyRouting>>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StoredKey {
    id: String,
    value: String,
}

impl CustomProviders {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("custom-providers.json");
        let providers = match std::fs::read(&path) {
            Ok(raw) => read_saved(&raw).map_err(|err| format!("Could not read custom providers: {err}")),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(err) => Err(format!("Could not read custom providers: {err}")),
        };
        Self { network: Default::default(), path, providers: Mutex::new(providers) }
    }

    pub fn get(&self, id: &str) -> Result<CustomProvider, String> {
        let providers = self.providers.lock().unwrap();
        let saved = providers.as_ref().map_err(Clone::clone)?.get(id).ok_or("Custom provider not found")?;
        let routing = saved.routing.lock().unwrap();
        Ok(CustomProvider {
            config: saved.config.clone(),
            keys: saved
                .keys
                .iter()
                .map(|key| CustomKey { id: key.id.clone(), hint: hint(&key.value), status: routing.status(&key.id) })
                .collect(),
        })
    }

    pub fn save(&self, input: SaveCustomProvider) -> Result<(), String> {
        let SaveCustomProvider { mut config, keys, edit } = input;
        let mut providers = self.providers.lock().unwrap();
        let providers = providers.as_mut().map_err(|err| err.clone())?;
        if !edit && config.id.is_empty() {
            config.id = free_id(&config.name, providers);
        }
        let previous = providers.get(&config.id);
        match (edit, previous.is_some()) {
            (true, false) => return Err("Custom provider not found".into()),
            (false, true) => return Err("A provider with this ID already exists".into()),
            _ => {}
        }
        config.name = config.name.trim().into();
        config.base_url = clean_base(&config.base_url)?;
        for model in &mut config.models {
            model.id = model.id.trim().into();
            if model.name.trim().is_empty() {
                model.name = model.id.clone();
            }
        }
        validate(&config, !keys.is_empty())?;
        let keys = resolve_keys(keys, previous)?;
        let routing = previous
            .filter(|saved| {
                saved.config.protocol == config.protocol
                    && saved.config.base_url == config.base_url
                    && saved.config.headers == config.headers
            })
            .map(|saved| saved.routing.clone())
            .unwrap_or_default();
        let mut updated = providers.clone();
        updated.insert(config.id.clone(), StoredProvider { config, keys, routing });
        self.write(&updated)?;
        *providers = updated;
        Ok(())
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let mut providers = self.providers.lock().unwrap();
        let providers = providers.as_mut().map_err(|err| err.clone())?;
        let mut updated = providers.clone();
        if updated.remove(id).is_none() {
            return Err("Custom provider not found".into());
        }
        self.write(&updated)?;
        *providers = updated;
        Ok(())
    }

    fn write(&self, providers: &BTreeMap<String, StoredProvider>) -> Result<(), String> {
        let body = serde_json::to_vec_pretty(providers).map_err(|err| err.to_string())?;
        let write = || -> std::io::Result<()> {
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = self.path.with_extension("json.tmp");
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            use std::io::Write;
            let mut file = options.open(&tmp)?;
            file.write_all(&body)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(tmp, &self.path)
        };
        write().map_err(|err| format!("Could not save custom providers: {err}"))
    }

    pub fn catalog(&self) -> Vec<Provider> {
        let providers = self.providers.lock().unwrap();
        let Ok(providers) = providers.as_ref() else {
            return Vec::new();
        };
        providers
            .values()
            .map(|saved| Provider {
                id: saved.config.id.clone(),
                name: saved.config.name.clone(),
                custom: true,
                models: saved.config.models.iter().map(listed).collect(),
            })
            .collect()
    }

    /// Every key of the provider was refused.
    pub fn failed(&self, id: &str) -> bool {
        let providers = self.providers.lock().unwrap();
        let Some(saved) = providers.as_ref().ok().and_then(|providers| providers.get(id)) else {
            return false;
        };
        let routing = saved.routing.lock().unwrap();
        !saved.keys.is_empty()
            && saved.keys.iter().all(|key| matches!(routing.states.get(&key.id), Some(KeyState::Rejected { .. })))
    }

    pub(crate) fn forget_session(&self, provider: &str, session: &str) {
        let providers = self.providers.lock().unwrap();
        if let Some(saved) = providers.as_ref().ok().and_then(|all| all.get(provider)) {
            saved.routing.lock().unwrap().sessions.remove(session);
        }
    }

    pub fn route(&self, session: &str, model: &ModelRef) -> Result<Route, String> {
        let providers = self.providers.lock().unwrap();
        let saved = providers
            .as_ref()
            .map_err(Clone::clone)?
            .get(&model.provider_id)
            .ok_or_else(|| format!("Provider {} is not supported yet", model.provider_id))?;
        let config = &saved.config;
        let entry = config
            .models
            .iter()
            .find(|entry| entry.id == model.model_id)
            .ok_or_else(|| format!("Model {} is not configured for {}", model.model_id, config.name))?;
        let protocol = entry.protocol.unwrap_or(config.protocol);
        let url = Url::parse(&config.base_url).map_err(|_| "Invalid provider base URL")?;
        let base_url = url.as_str().trim_end_matches('/');
        let mut endpoint = Endpoint::new(format_of(protocol), base_url).with_signature_namespace(&config.id);
        endpoint.headers = extra_headers(&config.headers, protocol);
        let path_override = has_path(&url).then(|| (base_url.to_owned(), version_of(protocol)));
        endpoint = endpoint.with_middleware(Arc::new(KeyMiddleware {
            network: self.network.clone(),
            provider: config.id.clone(),
            keys: saved.keys.clone(),
            routing: saved.routing.clone(),
            smart: config.smart_routing,
            protocol,
            session: session.into(),
            path_override,
        }));
        let mut options = GenerateOptions::default();
        if protocol == ProviderProtocol::AnthropicMessages {
            options.encode.default_max_tokens = Some(if entry.output > 0 { entry.output } else { ANTHROPIC_MAX_TOKENS });
        }
        Ok(Route { core: None, endpoint, options, account: None })
    }

    /// Finds what the address serves; `known` fills limits the provider doesn't tell.
    pub async fn probe(&self, core: &Core, known: &[Model], input: ProbeCustomProvider) -> Result<CustomProbe, String> {
        self.discover(core, known, input).await.map(|(probe, _)| probe)
    }

    async fn discover(&self, core: &Core, known: &[Model], input: ProbeCustomProvider) -> Result<(CustomProbe, bool), String> {
        let key = match input.key.as_deref().map(str::trim).filter(|key| !key.is_empty()) {
            Some(key) => Some(key.to_owned()),
            None => input.provider.as_deref().and_then(|id| self.usable_key(id)),
        };
        let provider = input.provider.as_deref().unwrap_or("");
        let key_id = self.providers.lock().unwrap().as_ref().ok().and_then(|providers| {
            providers.get(provider)?.keys.iter().find(|k| Some(&k.value) == key.as_ref()).map(|k| k.id.clone())
        });
        let scoped = self.network.core(provider, key_id.as_deref().unwrap_or(""));
        let core = scoped.as_ref().unwrap_or(core);
        let base = clean_base(&input.base_url)?;
        let protocols = match input.protocol {
            Some(protocol) => vec![protocol],
            None => vec![ProviderProtocol::OpenAiChat, ProviderProtocol::AnthropicMessages, ProviderProtocol::Gemini],
        };
        let mut failure: Option<String> = None;
        for protocol in protocols {
            for root in roots(&base, protocol) {
                let url = models_url(&root, protocol);
                let answer = match fetch(core, protocol, &url, key.as_deref(), &input.headers).await {
                    Ok(answer) => answer,
                    Err(message) => {
                        failure.get_or_insert(message);
                        continue;
                    }
                };
                if answer.status >= 400 {
                    // A wrong path answers 404; any other refusal says more
                    if answer.status != 404 || failure.is_none() {
                        failure = Some(answer.error());
                    }
                    continue;
                }
                let native = answer.body["nabu_route"] == 1;
                let Some((found, models)) = read_models(&answer.body) else {
                    failure.get_or_insert_with(|| format!("{url} answered, but not with a list of models"));
                    continue;
                };
                let protocol = match input.protocol {
                    Some(asked) => asked,
                    None if found == ProviderProtocol::OpenAiChat && url.starts_with("https://api.openai.com/") => {
                        ProviderProtocol::OpenAiResponses
                    }
                    None => found,
                };
                let fallback = if native { &[][..] } else { known };
                let models = models.into_iter().map(|model| model.completed(fallback)).collect();
                return Ok((CustomProbe { protocol, base_url: root, models }, native));
            }
        }
        Err(failure.unwrap_or_else(|| "No list of models found at this address".into()))
    }

    /// Reads the models of every automatic provider again; true when any list changed.
    pub async fn refresh_auto(&self, core: &Core, known: &[Model]) -> bool {
        let automatic: Vec<ProbeCustomProvider> = {
            let providers = self.providers.lock().unwrap();
            let Ok(providers) = providers.as_ref() else {
                return false;
            };
            providers
                .values()
                .filter(|saved| saved.config.kind == CustomKind::Auto)
                .map(|saved| ProbeCustomProvider {
                    provider: Some(saved.config.id.clone()),
                    base_url: saved.config.base_url.clone(),
                    key: None,
                    protocol: Some(saved.config.protocol),
                    headers: saved.config.headers.clone(),
                })
                .collect()
        };
        let mut changed = false;
        for probe in automatic {
            let id = probe.provider.clone().unwrap_or_default();
            match self.discover(core, known, probe).await {
                Ok((found, native)) if !found.models.is_empty() => changed |= self.update_models(&id, found.models, native),
                _ => {}
            }
        }
        changed
    }

    fn update_models(&self, id: &str, fresh: Vec<CustomModel>, native: bool) -> bool {
        let mut providers = self.providers.lock().unwrap();
        let Ok(providers) = providers.as_mut() else {
            return false;
        };
        let Some(saved) = providers.get(id) else {
            return false;
        };
        let models = if native { fresh } else { merge(&saved.config.models, fresh) };
        if models == saved.config.models {
            return false;
        }
        let mut updated = providers.clone();
        if let Some(saved) = updated.get_mut(id) {
            saved.config.models = models;
        }
        if self.write(&updated).is_err() {
            return false;
        }
        *providers = updated;
        true
    }

    /// Asks the models list with every key; `notify` runs when the statuses change.
    pub async fn check_keys(&self, core: &Core, id: &str, notify: impl Fn()) -> Result<(), String> {
        let (config, keys, routing) = {
            let providers = self.providers.lock().unwrap();
            let saved = providers.as_ref().map_err(Clone::clone)?.get(id).ok_or("Custom provider not found")?;
            (saved.config.clone(), saved.keys.clone(), saved.routing.clone())
        };
        {
            let mut routing = routing.lock().unwrap();
            for key in &keys {
                routing.states.insert(key.id.clone(), KeyState::Checking);
            }
        }
        notify();
        let url = models_url(&config.base_url, config.protocol);
        let checks = keys.iter().map(|key| async {
            let scoped = self.network.core(id, &key.id);
            let answer = fetch(scoped.as_ref().unwrap_or(core), config.protocol, &url, Some(&key.value), &config.headers).await;
            (key.id.clone(), answer)
        });
        let results = futures_util::future::join_all(checks).await;
        {
            let mut routing = routing.lock().unwrap();
            for (id, answer) in results {
                let state = match answer {
                    Ok(answer) if answer.status < 400 => KeyState::Work,
                    Ok(answer) => KeyState::after(answer.status, answer.retry_after.as_deref(), answer.error()),
                    Err(message) => KeyState::Failed { message },
                };
                routing.states.insert(id, state);
            }
        }
        notify();
        Ok(())
    }

    fn usable_key(&self, id: &str) -> Option<String> {
        let providers = self.providers.lock().unwrap();
        let saved = providers.as_ref().ok()?.get(id)?;
        let routing = saved.routing.lock().unwrap();
        let now = Instant::now();
        saved.keys.iter().find(|key| !routing.blocked(&key.id, now)).or(saved.keys.first()).map(|key| key.value.clone())
    }
}

/// Reads the file, moving providers saved by older versions to the current shape.
pub(super) fn normalize_saved(value: &Value) -> serde_json::Result<Value> {
    serde_json::to_value(read_saved(&serde_json::to_vec(value)?)?)
}

fn read_saved(raw: &[u8]) -> serde_json::Result<BTreeMap<String, StoredProvider>> {
    let saved: BTreeMap<String, Value> = serde_json::from_slice(raw)?;
    saved
        .into_iter()
        .map(|(id, mut provider)| {
            upgrade(&mut provider);
            Ok((id, serde_json::from_value(provider)?))
        })
        .collect()
}

// Older models had family and version instead of a name; older keys could come from the environment
fn upgrade(provider: &mut Value) {
    let models = provider.get_mut("config").and_then(|config| config.get_mut("models")).and_then(Value::as_array_mut);
    for model in models.into_iter().flatten() {
        if model["name"].as_str().is_some_and(|name| !name.is_empty()) {
            continue;
        }
        let parts: Vec<String> = ["family", "version"]
            .iter()
            .filter_map(|field| model[*field].as_str())
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect();
        let name = if parts.is_empty() { model["id"].as_str().unwrap_or_default().to_owned() } else { parts.join(" ") };
        if let Some(model) = model.as_object_mut() {
            model.insert("name".into(), name.into());
        }
    }
    let Some(keys) = provider.get_mut("keys").and_then(Value::as_array_mut) else {
        return;
    };
    keys.retain_mut(|key| {
        let Some(credential) = key.get("credential") else {
            return true;
        };
        let value = credential["Value"].as_str().map(str::to_owned).or_else(|| {
            let name = credential["Env"].as_str()?;
            std::env::var(name).ok().filter(|value| !value.is_empty())
        });
        match (value, key.as_object_mut()) {
            (Some(value), Some(key)) => {
                key.insert("value".into(), value.into());
                true
            }
            _ => false,
        }
    });
}

fn listed(model: &CustomModel) -> Model {
    let context = match (model.context, model.input) {
        (context, 0) => context,
        (0, input) => input,
        (context, input) => context.min(input),
    };
    Model {
        id: model.id.clone(),
        name: model.name.clone(),
        family: family_of(&model.id),
        efforts: model.efforts.clone(),
        context,
        output: model.output,
        images: model.images,
        fast: false,
        older: false,
    }
}

// `anthropic/claude-opus-5-5` → `claude`
fn family_of(id: &str) -> String {
    let name = id.rsplit('/').next().unwrap_or(id);
    name.split(['-', '_', ' ', '.']).next().unwrap_or(name).to_lowercase()
}

/// Start and end of a key: `sk-polza-…a91f`.
fn hint(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= 12 {
        return chars.iter().take(3).chain(['…'].iter()).collect();
    }
    let start: String = chars[..8].iter().collect();
    let end: String = chars[chars.len() - 4..].iter().collect();
    format!("{start}…{end}")
}

fn free_id(name: &str, taken: &BTreeMap<String, StoredProvider>) -> String {
    let base = Some(slug(name)).filter(|slug| !slug.is_empty()).unwrap_or_else(|| "custom".into());
    let mut id = base.clone();
    let mut number = 2;
    while reserved(&id) || taken.contains_key(&id) {
        id = format!("{base}-{number}");
        number += 1;
    }
    id
}

// "Польза крут" → "polza-krut"
fn slug(name: &str) -> String {
    let mut slug = String::new();
    for c in name.to_lowercase().chars() {
        match latin(c) {
            Some(part) => slug.push_str(part),
            None if c.is_ascii_alphanumeric() => slug.push(c),
            None => slug.push('-'),
        }
    }
    slug.split('-').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("-")
}

fn latin(c: char) -> Option<&'static str> {
    Some(match c {
        'а' => "a", 'б' => "b", 'в' => "v", 'г' | 'ґ' => "g", 'д' => "d", 'е' | 'ё' | 'э' => "e", 'ж' => "zh",
        'з' => "z", 'и' | 'і' => "i", 'й' | 'ы' => "y", 'к' => "k", 'л' => "l", 'м' => "m", 'н' => "n", 'о' => "o",
        'п' => "p", 'р' => "r", 'с' => "s", 'т' => "t", 'у' => "u", 'ф' => "f", 'х' => "h", 'ц' => "ts", 'ч' => "ch",
        'ш' => "sh", 'щ' => "sch", 'ъ' | 'ь' => "", 'ю' => "yu", 'я' => "ya", 'ї' => "yi", 'є' => "ye",
        _ => return None,
    })
}

fn reserved(id: &str) -> bool {
    crate::providers::BUILTIN.iter().any(|(builtin, ..)| *builtin == id)
}

/// Drops a trailing slash and an endpoint path pasted from the docs, then checks the address.
fn clean_base(raw: &str) -> Result<String, String> {
    let mut base = raw.trim().trim_end_matches('/').to_owned();
    while let Some(shorter) = ["/chat/completions", "/completions", "/responses", "/messages", "/models"]
        .iter()
        .find_map(|tail| base.strip_suffix(tail))
    {
        base = shorter.trim_end_matches('/').to_owned();
    }
    let url = Url::parse(&base).map_err(|_| "Invalid provider base URL")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Use an HTTP(S) base URL without credentials, query or fragment".into());
    }
    Ok(base)
}

fn validate(config: &CustomProviderConfig, has_keys: bool) -> Result<(), String> {
    let id = config.id.as_str();
    if id.is_empty()
        || id.starts_with('-')
        || id.ends_with('-')
        || !id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        || reserved(id)
    {
        return Err("Invalid or reserved provider ID".into());
    }
    if config.name.is_empty() || config.models.is_empty() {
        return Err("Enter a provider name and at least one model".into());
    }
    let mut models = HashSet::new();
    for model in &config.models {
        if model.id.is_empty() || !models.insert(&model.id) {
            return Err("Enter a unique ID for each model".into());
        }
    }
    let protocols: Vec<ProviderProtocol> =
        config.models.iter().filter_map(|model| model.protocol).chain([config.protocol]).collect();
    let mut headers = HashSet::new();
    for (name, value) in &config.headers {
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| "Invalid HTTP header name")?;
        HeaderValue::from_str(value).map_err(|_| "Invalid HTTP header value")?;
        if has_keys && protocols.iter().any(|protocol| name == auth_header(*protocol)) {
            return Err("The authorization header conflicts with the API keys".into());
        }
        if !headers.insert(name) {
            return Err("Duplicate HTTP header name".into());
        }
    }
    Ok(())
}

fn resolve_keys(inputs: Vec<CustomKeyInput>, previous: Option<&StoredProvider>) -> Result<Vec<StoredKey>, String> {
    let mut keys = Vec::<StoredKey>::new();
    for input in inputs {
        let key = match input {
            CustomKeyInput::Keep(id) => previous
                .and_then(|saved| saved.keys.iter().find(|key| key.id == id))
                .cloned()
                .ok_or("A saved API key changed. Reopen the provider settings.")?,
            CustomKeyInput::Value(value) => {
                let value = value.trim().to_owned();
                if value.is_empty() || HeaderValue::from_str(&value).is_err() {
                    return Err("Invalid API key".into());
                }
                let mut id = [0; 16];
                getrandom::fill(&mut id).map_err(|err| err.to_string())?;
                StoredKey { id: format!("{:032x}", u128::from_ne_bytes(id)), value }
            }
        };
        if !keys.iter().any(|saved| saved.value == key.value) {
            keys.push(key);
        }
    }
    Ok(keys)
}

/// Fresh models keep limits typed for ones the provider doesn't tell.
fn merge(saved: &[CustomModel], fresh: Vec<CustomModel>) -> Vec<CustomModel> {
    fresh
        .into_iter()
        .map(|mut model| {
            if let Some(saved) = saved.iter().find(|saved| saved.id == model.id) {
                if model.context == 0 {
                    model.context = saved.context;
                }
                if model.output == 0 {
                    model.output = saved.output;
                }
                if model.efforts.is_empty() {
                    model.efforts = saved.efforts.clone();
                }
            }
            model
        })
        .collect()
}

fn format_of(protocol: ProviderProtocol) -> Format {
    match protocol {
        ProviderProtocol::OpenAiChat => Format::OpenAiChat,
        ProviderProtocol::OpenAiResponses => Format::OpenAiResponses,
        ProviderProtocol::AnthropicMessages => Format::AnthropicMessages,
        ProviderProtocol::Gemini => Format::Gemini,
    }
}

fn version_of(protocol: ProviderProtocol) -> &'static str {
    match protocol {
        ProviderProtocol::Gemini => "/v1beta",
        _ => "/v1",
    }
}

fn auth_header(protocol: ProviderProtocol) -> &'static str {
    match protocol {
        ProviderProtocol::OpenAiChat | ProviderProtocol::OpenAiResponses => "authorization",
        ProviderProtocol::AnthropicMessages => "x-api-key",
        ProviderProtocol::Gemini => "x-goog-api-key",
    }
}

fn auth_value(protocol: ProviderProtocol, key: &str) -> String {
    match auth_header(protocol) {
        "authorization" => format!("Bearer {key}"),
        _ => key.to_owned(),
    }
}

fn extra_headers(headers: &BTreeMap<String, String>, protocol: ProviderProtocol) -> Vec<(String, String)> {
    let mut extra: Vec<(String, String)> = headers.clone().into_iter().collect();
    if protocol == ProviderProtocol::AnthropicMessages && !extra.iter().any(|(name, _)| name.eq_ignore_ascii_case("anthropic-version")) {
        extra.push(("anthropic-version".into(), ANTHROPIC_VERSION.into()));
    }
    extra
}

fn has_path(url: &Url) -> bool {
    !url.path().trim_matches('/').is_empty()
}

/// A bare host gets the protocol's version path, like ncore adds it when sending.
fn models_url(base: &str, protocol: ProviderProtocol) -> String {
    let base = base.trim_end_matches('/');
    match Url::parse(base) {
        Ok(url) if !has_path(&url) => format!("{base}{}/models", version_of(protocol)),
        _ => format!("{base}/models"),
    }
}

/// Addresses to look for models at: the typed one, then with the version path when it has another path.
fn roots(base: &str, protocol: ProviderProtocol) -> Vec<String> {
    let version = version_of(protocol);
    let mut roots = vec![base.to_owned()];
    if Url::parse(base).is_ok_and(|url| has_path(&url) && !url.path().trim_end_matches('/').ends_with(version)) {
        roots.push(format!("{base}{version}"));
    }
    roots
}

struct Answer {
    status: u16,
    retry_after: Option<String>,
    body: Value,
}

impl Answer {
    fn error(&self) -> String {
        let text = ["/error/message", "/message", "/error", "/detail"]
            .iter()
            .find_map(|pointer| self.body.pointer(pointer).and_then(Value::as_str));
        match text {
            Some(text) => format!("HTTP {}: {text}", self.status),
            None => format!("HTTP {}", self.status),
        }
    }
}

async fn fetch(
    core: &Core,
    protocol: ProviderProtocol,
    url: &str,
    key: Option<&str>,
    headers: &BTreeMap<String, String>,
) -> Result<Answer, String> {
    let parsed = Url::parse(url).map_err(|_| "Invalid provider base URL")?;
    let origin = parsed.origin().ascii_serialization();
    let path = match parsed.query() {
        Some(query) => format!("{}?{query}", parsed.path()),
        None => parsed.path().to_owned(),
    };
    let mut request_headers = extra_headers(headers, protocol);
    if let Some(key) = key {
        request_headers.push((auth_header(protocol).into(), auth_value(protocol, key)));
    }
    let request = InboundRequest { method: "GET".into(), path_and_query: path, headers: request_headers, body: Default::default() };
    let endpoint = Endpoint::new(format_of(protocol), origin);
    let response = tokio::time::timeout(
        Duration::from_secs(20),
        core.passthrough(&endpoint, request, PassthroughOptions::default(), &CancelToken::new()),
    )
    .await
    .map_err(|_| format!("{url} did not answer in time"))?
    .map_err(|err| err.to_string())?;
    let retry_after = response
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("retry-after"))
        .map(|(_, value)| value.clone());
    let PassthroughBody::Full { bytes, .. } = response.body else {
        return Err(format!("{url} answered with a stream"));
    };
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Ok(Answer { status: response.status, retry_after, body })
}

/// A model from a provider's list; `images` is unknown when the list doesn't say.
struct Found {
    model: CustomModel,
    images: Option<bool>,
}

impl Found {
    fn new(id: &str, name: Option<&str>, context: u64, output: u64, images: Option<bool>) -> Self {
        let model = CustomModel {
            id: id.into(),
            name: name.filter(|name| !name.is_empty()).map_or_else(|| crate::models::pretty_name(id), without_vendor),
            context,
            input: 0,
            output,
            images: false,
            efforts: Vec::new(),
            protocol: None,
        };
        Self { model, images }
    }

    fn with_efforts(mut self, efforts: Vec<String>) -> Self {
        self.model.efforts = efforts;
        self
    }

    /// Fills what the list didn't tell from a model NabuCode already knows by the same id.
    fn completed(self, known: &[Model]) -> CustomModel {
        let Self { mut model, images } = self;
        let short = |id: &str| id.rsplit('/').next().unwrap_or(id).to_lowercase();
        let same = known
            .iter()
            .find(|other| other.id.eq_ignore_ascii_case(&model.id))
            .or_else(|| known.iter().find(|other| short(&other.id) == short(&model.id)));
        if model.context == 0 {
            model.context = same.map_or(0, |other| other.context);
        }
        if model.output == 0 {
            model.output = same.map_or(0, |other| other.output);
        }
        model.images = images.or(same.map(|other| other.images)).unwrap_or(false);
        if model.efforts.is_empty() {
            model.efforts = same.map(|other| other.efforts.clone()).unwrap_or_default();
        }
        model
    }
}

// OpenRouter-like lists name models "Anthropic: Claude Opus 5.5"; the provider is already in the list's header
fn without_vendor(name: &str) -> String {
    match name.split_once(": ") {
        Some((vendor, rest)) if vendor.split(' ').count() <= 2 => rest.trim().into(),
        _ => name.trim().into(),
    }
}

fn read_models(body: &Value) -> Option<(ProviderProtocol, Vec<Found>)> {
    if let Some(items) = body["models"].as_array()
        && items.iter().any(|item| item["name"].as_str().is_some_and(|name| name.starts_with("models/")))
    {
        return Some((ProviderProtocol::Gemini, items.iter().filter_map(gemini_found).collect()));
    }
    let items = body["data"].as_array()?;
    if items.iter().any(|item| item["type"] == "model") {
        return Some((ProviderProtocol::AnthropicMessages, items.iter().filter_map(anthropic_found).collect()));
    }
    if !items.iter().all(|item| item["id"].is_string()) {
        return None;
    }
    let native = body["nabu_route"] == 1;
    Some((ProviderProtocol::OpenAiChat, items.iter().filter_map(|item| openai_found(item, native)).collect()))
}

fn number(item: &Value, pointers: &[&str]) -> u64 {
    pointers.iter().find_map(|pointer| item.pointer(pointer).and_then(Value::as_u64)).unwrap_or(0)
}

fn openai_found(item: &Value, native: bool) -> Option<Found> {
    let id = item["id"].as_str()?;
    let images = ["/architecture/input_modalities", "/input_modalities"]
        .iter()
        .find_map(|pointer| item.pointer(pointer)?.as_array())
        .map(|modalities| modalities.iter().any(|modality| modality == "image"))
        .or_else(|| item.pointer("/capabilities/vision").and_then(Value::as_bool));
    let found = Found::new(
        id,
        item["display_name"].as_str().or_else(|| item["name"].as_str()),
        number(item, &["/context_length", "/context_window", "/max_context_length", "/top_provider/context_length"]),
        number(item, &["/max_completion_tokens", "/max_output_tokens", "/top_provider/max_completion_tokens"]),
        images,
    );
    if native {
        // Keep the router's exact levels, including provider-specific names and empty lists.
        let mut found = found;
        found.model.input = number(item, &["/max_input_tokens"]);
        found.model.efforts = serde_json::from_value(item["reasoning_efforts"].clone()).unwrap_or_default();
        return Some(found);
    }
    Some(found.with_efforts(openai_efforts(item)))
}

/// Levels a list states outright; a bare "reasoning" parameter means the usual three.
fn openai_efforts(item: &Value) -> Vec<String> {
    let level = |value: &Value| value.as_str().or_else(|| value["effort"].as_str()).map(str::to_owned);
    let stated = ["/capabilities/efforts", "/supported_reasoning_levels", "/reasoning_efforts"]
        .iter()
        .find_map(|pointer| item.pointer(pointer)?.as_array())
        .map(|levels| levels.iter().filter_map(level).collect::<Vec<_>>())
        .unwrap_or_default();
    let mut efforts: Vec<String> = stated.into_iter().filter(|effort| known_effort(effort)).collect();
    let reasoning = item["supported_parameters"]
        .as_array()
        .is_some_and(|params| params.iter().any(|param| param == "reasoning" || param == "reasoning_effort"));
    if efforts.is_empty() && reasoning {
        efforts = ["low", "medium", "high"].map(String::from).to_vec();
    }
    efforts
}

fn known_effort(effort: &str) -> bool {
    matches!(effort, "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max")
}

fn anthropic_found(item: &Value) -> Option<Found> {
    let id = item["id"].as_str()?;
    Some(Found::new(id, item["display_name"].as_str(), number(item, &["/max_input_tokens"]), number(item, &["/max_tokens"]), None))
}

fn gemini_found(item: &Value) -> Option<Found> {
    let id = item["name"].as_str()?.strip_prefix("models/")?;
    if let Some(methods) = item["supportedGenerationMethods"].as_array()
        && !methods.iter().any(|method| method == "generateContent")
    {
        return None;
    }
    Some(Found::new(
        id,
        item["displayName"].as_str(),
        number(item, &["/inputTokenLimit"]),
        number(item, &["/outputTokenLimit"]),
        None,
    )
    .with_efforts(crate::api_keys::gemini_efforts(id, item["thinking"].as_bool()).iter().map(|effort| (*effort).into()).collect()))
}

#[derive(Default)]
struct KeyRouting {
    /// The key each chat is pinned to, when keys are spread by chat.
    sessions: HashMap<String, String>,
    active: Option<String>,
    next: usize,
    states: HashMap<String, KeyState>,
}

enum KeyState {
    Checking,
    Work,
    Limited { until: Instant, message: String },
    Rejected { message: String },
    /// The check failed for a reason other than the key; the key is still tried.
    Failed { message: String },
}

impl KeyState {
    fn after(status: u16, retry_after: Option<&str>, message: String) -> Self {
        match status {
            401 | 403 => Self::Rejected { message },
            402 | 429 => Self::Limited { until: retry_at(retry_after), message },
            _ => Self::Failed { message },
        }
    }
}

impl KeyRouting {
    fn blocked(&self, id: &str, now: Instant) -> bool {
        match self.states.get(id) {
            Some(KeyState::Rejected { .. }) => true,
            Some(KeyState::Limited { until, .. }) => now < *until,
            _ => false,
        }
    }

    fn status(&self, id: &str) -> AccountStatus {
        match self.states.get(id) {
            None => AccountStatus::Unchecked,
            Some(KeyState::Checking) => AccountStatus::Checking,
            Some(KeyState::Work) => AccountStatus::Work,
            Some(KeyState::Limited { until, message }) if Instant::now() < *until => AccountStatus::Limit { message: message.clone() },
            Some(KeyState::Limited { .. }) => AccountStatus::Unchecked,
            Some(KeyState::Rejected { message } | KeyState::Failed { message }) => AccountStatus::Error { message: message.clone() },
        }
    }
}

struct KeyMiddleware {
    network: crate::network::Network,
    provider: String,
    keys: Vec<StoredKey>,
    routing: Arc<Mutex<KeyRouting>>,
    smart: bool,
    protocol: ProviderProtocol,
    session: String,
    path_override: Option<(String, &'static str)>,
}

impl KeyMiddleware {
    fn choose(&self, tried: &HashSet<String>) -> Option<StoredKey> {
        let mut routing = self.routing.lock().unwrap();
        let count = self.keys.len();
        let position = |id: &str| self.keys.iter().position(|key| key.id == id);
        let pinned = routing.sessions.get(&self.session).and_then(|id| position(id));
        let start = if self.smart {
            pinned.unwrap_or(routing.next)
        } else {
            routing.active.as_deref().and_then(position).unwrap_or(0)
        };
        let now = Instant::now();
        let order = || (0..count).map(|offset| (start + offset) % count).filter(|&index| !tried.contains(&self.keys[index].id));
        // Blocked keys go last: the provider's own answer says more than a refusal made here
        let index = order().find(|&index| !routing.blocked(&self.keys[index].id, now)).or_else(|| order().next())?;
        let key = self.keys[index].clone();
        if !self.smart {
            routing.active = Some(key.id.clone());
        } else if pinned != Some(index) {
            routing.next = (index + 1) % count;
            routing.sessions.insert(self.session.clone(), key.id.clone());
        }
        Some(key)
    }

    fn mark(&self, key: &str, state: KeyState) {
        self.routing.lock().unwrap().states.insert(key.into(), state);
    }
}

impl Middleware for KeyMiddleware {
    fn name(&self) -> &str {
        "custom provider"
    }

    fn handle<'a>(&'a self, _ctx: &'a RequestCtx, mut req: HttpRequest, next: Next<'a>) -> BoxFuture<'a, Result<HttpResponse, Error>> {
        boxed(async move {
            if let Some((base, version)) = &self.path_override
                && let Some(path) = req.url.strip_prefix(base).and_then(|path| path.strip_prefix(version))
            {
                req.url = format!("{base}{path}");
            }
            if self.keys.is_empty() {
                return next.run(req).await;
            }
            let name = auth_header(self.protocol);
            let mut tried = HashSet::new();
            let mut last = None;
            while let Some(key) = self.choose(&tried) {
                let mut attempt = req.clone();
                attempt.headers.retain(|(header, _)| !header.eq_ignore_ascii_case(name));
                attempt.headers.push((name.into(), auth_value(self.protocol, &key.value)));
                let response = match self.network.attempt(&self.provider, &key.id) {
                    Some(net) => ncore::Transport::send(&*net, attempt).await?,
                    None => next.run(attempt).await?,
                };
                if !matches!(response.status, 401 | 402 | 403 | 429) {
                    if response.status < 400 {
                        self.mark(&key.id, KeyState::Work);
                    }
                    return Ok(response);
                }
                let message = format!("HTTP {}", response.status);
                self.mark(&key.id, KeyState::after(response.status, response.header("retry-after"), message));
                tried.insert(key.id);
                last = Some(response);
            }
            last.ok_or_else(|| Error::Config("No API key is available for this custom provider".into()))
        })
    }
}

fn retry_at(header: Option<&str>) -> Instant {
    let delay = header.and_then(|value| {
        let value = value.trim();
        if let Ok(seconds) = value.parse::<u64>() {
            return Some(Duration::from_secs(seconds));
        }
        let date = chrono::DateTime::parse_from_rfc2822(value).ok()?;
        Some(SystemTime::from(date).duration_since(SystemTime::now()).unwrap_or_default())
    });
    let now = Instant::now();
    let fallback = Duration::from_secs(5 * 60);
    now.checked_add(delay.unwrap_or(fallback)).unwrap_or(now + fallback)
}

#[cfg(test)]
#[path = "custom_providers_tests.rs"]
mod tests;
