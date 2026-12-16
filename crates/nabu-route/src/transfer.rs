//! Validate imported data against the same schemas used at provider startup.
use serde_json::Value;
use crate::accounts_file::Saved;

pub fn validate(name: &str, data: &mut Value) -> Result<(), String> {
    fn accounts<C: serde::de::DeserializeOwned>(data: &Value) -> bool {
        serde_json::from_value::<Vec<Saved<C>>>(data["accounts"].clone()).is_ok()
    }
    let valid = match name {
        "claude-accounts.json" => accounts::<ncore_claudesub::Credentials>(data),
        "chatgpt-accounts.json" => accounts::<ncore_chatgptsub::Credentials>(data),
        "grok-accounts.json" => accounts::<crate::grok::SavedAccount>(data),
        "zcode-accounts.json" => accounts::<crate::zcode::SavedAccount>(data),
        "workbuddy-accounts.json" => accounts::<crate::workbuddy::SavedAccount>(data),
        "deepai-accounts.json" => accounts::<crate::deepai::SavedAccount>(data),
        "claudeaccchat-accounts.json" => accounts::<crate::claudeaccchat::SavedAccount>(data),
        "antigravity-accounts.json" => serde_json::from_value::<Vec<ncore_antigravity::Account>>(data["accounts"].clone()).is_ok(),
        "custom-providers.json" => {
            *data = crate::custom_providers::normalize_saved(data).map_err(|_|format!("Ошибка формата {name}"))?;
            true
        }
        "providers.json" => serde_json::from_value::<Vec<String>>(data["disabled"].clone()).is_ok()
            && data.get("hidden_models").is_none_or(|v|serde_json::from_value::<Vec<crate::types::ModelKey>>(v.clone()).is_ok()),
        "zcode-client.json" => serde_json::from_value::<ncore_zcodeacc::ClientInfo>(data.clone()).is_ok(),
        "deepai-lane.json" => data["lane"].is_u64(),
        name if name.ends_with("-keys.json") => accounts::<String>(data),
        _ => data.is_boolean(),
    };
    if valid { Ok(()) } else { Err(format!("Ошибка формата {name}")) }
}

pub fn save(path: &std::path::Path, value: &Value) -> Result<(),String> {
    crate::accounts_file::write_json(path,value)
}
