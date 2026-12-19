use std::sync::Mutex;

use semver::Version;
use serde::Serialize;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_updater::{Update, UpdaterExt};

/// One manifest per channel, written by scripts/release.ps1
const MANIFESTS: &str = "https://raw.githubusercontent.com/Koleso333/NabuCode/updates";

#[derive(Default)]
pub struct Updates {
    found: Mutex<Option<Update>>,
    download: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Serialize)]
pub struct Found {
    version: String,
    notes: Option<String>,
}

#[derive(Clone, Serialize)]
struct Progress {
    done: u64,
    total: Option<u64>,
}

// Local AlwaysEnd builds must not install a different GUI from the release channel.
#[tauri::command]
pub fn updates_supported() -> bool {
    option_env!("NABUCODE_RELEASE").is_some() && !cfg!(feature = "embed-server")
}

/// A release newer than this build in the channel; an older channel finds nothing until it overtakes it
#[tauri::command]
pub async fn update_check(app: AppHandle, updates: State<'_, Updates>, channel: String) -> Result<Option<Found>, String> {
    if !matches!(channel.as_str(), "stable" | "beta" | "nightly") {
        return Err(format!("Unknown channel: {channel}"));
    }
    let url = format!("{MANIFESTS}/{channel}.json").parse().map_err(|error| format!("{error}"))?;
    let proxy = nabu_network::updates_proxy_url().parse().map_err(|error| format!("{error}"))?;
    let built = option_env!("NABUCODE_BUILT").and_then(|time| time.parse().ok());
    let updater = app
        .updater_builder()
        .proxy(proxy)
        .version_comparator(move |current, remote| is_newer(&current, built, &remote.version, remote.pub_date.map(|date| date.unix_timestamp())))
        .endpoints(vec![url])
        .and_then(|builder| builder.build())
        .map_err(|error| error.to_string())?;
    let update = match updater.check().await {
        Ok(update) => update,
        // GitHub answered without the manifest: no release in this channel yet
        Err(tauri_plugin_updater::Error::ReleaseNotFound) => None,
        Err(error) => return Err(error.to_string()),
    };
    let found = update.as_ref().map(|update| Found { version: update.version.clone(), notes: update.body.clone() });
    *updates.found.lock().unwrap() = update;
    Ok(found)
}

/// Pre-releases of one version go by build time, so 0.1.4-beta.1 overtakes earlier nightlies and later ones overtake it
fn is_newer(current: &Version, built: Option<i64>, update: &Version, published: Option<i64>) -> bool {
    let same_core = (current.major, current.minor, current.patch) == (update.major, update.minor, update.patch);
    if !same_core || current.pre.is_empty() || update.pre.is_empty() || current == update {
        return update > current;
    }
    match (built, published) {
        (Some(built), Some(published)) => published > built,
        _ => update > current,
    }
}

/// Downloads the found update with "update-progress" events and starts its installer; NabuCode exits then
#[tauri::command]
pub fn update_install(app: AppHandle, updates: State<Updates>) -> Result<(), String> {
    let update = updates.found.lock().unwrap().clone().ok_or("No update to install")?;
    let task = tauri::async_runtime::spawn(async move {
        let mut done = 0;
        let report = |chunk: usize, total: Option<u64>| {
            done += chunk as u64;
            let _ = app.emit("update-progress", Progress { done, total });
        };
        let result = update.download(report, || {}).await.and_then(|bytes| update.install(bytes));
        if let Err(error) = result {
            let _ = app.emit("update-failed", error.to_string());
        }
    });
    if let Some(previous) = updates.download.lock().unwrap().replace(task) {
        previous.abort();
    }
    Ok(())
}

/// The downloaded part lives only in memory and goes with the task
#[tauri::command]
pub fn update_cancel(updates: State<Updates>) {
    if let Some(task) = updates.download.lock().unwrap().take() {
        task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn newer(current: &str, built: i64, update: &str, published: i64) -> bool {
        is_newer(&Version::parse(current).unwrap(), Some(built), &Version::parse(update).unwrap(), Some(published))
    }

    #[test]
    fn orders_pre_releases_by_build_time() {
        assert!(newer("0.1.4-nightly.261216", 100, "0.1.4-beta.1", 200));
        assert!(newer("0.1.4-beta.1", 200, "0.1.4-nightly.261222", 300));
        assert!(!newer("0.1.4-nightly.261222", 300, "0.1.4-beta.1", 200));
        assert!(!newer("0.1.4-beta.1", 200, "0.1.4-beta.1", 200));
    }

    #[test]
    fn keeps_semver_across_versions_and_stable() {
        assert!(newer("0.1.4-nightly.261222", 300, "0.1.4", 200));
        assert!(!newer("0.1.4", 300, "0.1.4-beta.2", 400));
        assert!(newer("0.1.4", 300, "0.1.5-nightly.261230", 400));
        assert!(!newer("0.1.5-nightly.261230", 400, "0.1.4-beta.3", 500));
    }
}
