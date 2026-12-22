use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

/// Shown toasts stay here: a dropped toast loses its click handler
#[derive(Default)]
pub struct Toasts(Mutex<Vec<Toast>>);

#[cfg(windows)]
type Toast = windows::UI::Notifications::ToastNotification;
#[cfg(not(windows))]
type Toast = ();

/// An unpackaged app shows toasts under an id it registers itself, with its name and icon
#[cfg(windows)]
pub fn register(app: &AppHandle) {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};

    let Some(folder) = std::env::var_os("LOCALAPPDATA").map(|path| std::path::PathBuf::from(path).join("AlwaysEnd")) else {
        return;
    };
    let icon = folder.join("notify-icon.png");
    let _ = std::fs::create_dir_all(&folder).and_then(|_| std::fs::write(&icon, include_bytes!("../icons/icon.png")));
    let path = format!(r"Software\Classes\AppUserModelId\{}", app.config().identifier);
    if let Ok((key, _)) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(path) {
        let _ = key.set_value("DisplayName", &"NabuCode");
        let _ = key.set_value("IconUri", &icon.to_string_lossy().into_owned());
    }
}

/// Skipped only while the window is in front with that chat on screen; the click opens the chat
#[tauri::command]
pub fn notify(window: WebviewWindow, toasts: tauri::State<Toasts>, title: String, body: String, session: String, watching: bool) -> Result<(), String> {
    if watching && window.is_focused().unwrap_or(false) && !window.is_minimized().unwrap_or(false) {
        return Ok(());
    }
    #[cfg(windows)]
    {
        let toast = show_toast(window.app_handle(), &title, &body, session).map_err(|error| error.to_string())?;
        let mut list = toasts.0.lock().unwrap();
        list.push(toast);
        let extra = list.len().saturating_sub(20);
        list.drain(..extra);
    }
    #[cfg(not(windows))]
    let _ = (toasts, title, body, session);
    Ok(())
}

#[cfg(windows)]
fn show_toast(app: &AppHandle, title: &str, body: &str, session: String) -> windows::core::Result<Toast> {
    use windows::{Data::Xml::Dom::XmlDocument, Foundation::TypedEventHandler, UI::Notifications::{ToastNotification, ToastNotificationManager}, core::HSTRING};

    // The app plays its own sound, so the toast is silent
    let xml = format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual><audio silent="true"/></toast>"#,
        escape(title),
        escape(body)
    );
    let content = XmlDocument::new()?;
    content.LoadXml(&HSTRING::from(xml))?;
    let toast = ToastNotification::CreateToastNotification(&content)?;
    let handle = app.clone();
    toast.Activated(&TypedEventHandler::new(move |_, _| {
        if let Some(window) = handle.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
        let _ = handle.emit("notification-open", session.clone());
        Ok(())
    }))?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(&app.config().identifier))?.Show(&toast)?;
    Ok(toast)
}

#[cfg(windows)]
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
