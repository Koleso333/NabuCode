use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

const CALL_TIMEOUT: Duration = Duration::from_secs(30);
const START_TIMEOUT: Duration = Duration::from_secs(20);

/// Where events of the browser and its tabs go: (CDP session id, method, params).
pub type Events = mpsc::UnboundedSender<(Option<String>, String, Value)>;
pub type Incoming = mpsc::UnboundedReceiver<(Option<String>, String, Value)>;

/// A DevTools connection: to the headless Chrome the server runs, or to the user's Chrome through the NabuCode extension.
pub struct Chrome {
    out: mpsc::UnboundedSender<String>,
    next: AtomicU64,
    waiting: Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>,
    closed: AtomicBool,
    _process: Option<Child>,
}

/// The browser's DevTools socket once it answers on `port`; with a set port it writes no DevToolsActivePort.
async fn browser_address(port: u16) -> Option<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.ok()?;
    // The socket address in the answer takes its host and port from the Host header.
    let ask = format!("GET /json/version HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(ask.as_bytes()).await.ok()?;
    // The browser may keep the connection open: read until the body is whole JSON.
    let mut reply = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut chunk)).await.ok()?.ok()?;
        reply.extend_from_slice(&chunk[..read]);
        let text = String::from_utf8_lossy(&reply);
        if let Some((_, body)) = text.split_once("\r\n\r\n")
            && let Ok(version) = serde_json::from_str::<Value>(body)
        {
            return version["webSocketDebuggerUrl"].as_str().map(str::to_owned);
        }
        if read == 0 {
            return None;
        }
    }
}

fn free_port() -> Result<u16, String> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| format!("no free port for the browser: {e}"))?;
    listener.local_addr().map(|a| a.port()).map_err(|e| e.to_string())
}

impl Chrome {
    /// Starts the browser with the profile in `profile` and connects to it; `visible` shows its window.
    pub async fn start(binary: &Path, profile: &Path, events: Events, visible: bool) -> Result<Arc<Self>, String> {
        Self::start_with_args(binary, profile, events, visible, nabu_network::chromium_args()).await
    }

    pub(crate) async fn start_with_args(binary: &Path, profile: &Path, events: Events, visible: bool, args: Vec<String>) -> Result<Arc<Self>, String> {
        let port = free_port()?;
        let mut command = Command::new(binary);
        command
            .args(args)
            .args((!visible).then_some("--headless=new"))
            // Port 0 makes Chrome report navigator.webdriver, which sites take for a bot.
            .arg(format!("--remote-debugging-port={port}"))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--mute-audio",
                "--window-size=1280,800",
                "--disable-features=Translate,MediaRouter",
            ])
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let process = command.spawn().map_err(|e| format!("starting {} failed: {e}", binary.display()))?;
        #[cfg(windows)]
        if let Some(handle) = process.raw_handle() {
            contain_handle(handle);
        }
        let address = tokio::time::timeout(START_TIMEOUT, async {
            loop {
                if let Some(address) = browser_address(port).await {
                    return address;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .map_err(|_| format!("the browser did not start in {} s", START_TIMEOUT.as_secs()))?;
        let (socket, _) = tokio_tungstenite::connect_async(&address)
            .await
            .map_err(|e| format!("connecting to the browser failed: {e}"))?;
        let (mut sink, mut stream) = socket.split();
        let (out, mut outgoing) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(text) = outgoing.recv().await {
                if sink.send(Message::text(text)).await.is_err() {
                    break;
                }
            }
        });
        let chrome = Self::new(out, Some(process));
        let reader = chrome.clone();
        tokio::spawn(async move {
            while let Some(Ok(message)) = stream.next().await {
                if let Message::Text(text) = message {
                    reader.receive(&text, &events);
                }
            }
            reader.close();
        });
        Ok(chrome)
    }

    /// A connection whose messages go out through `out`; the owner passes what comes back to `receive`.
    pub fn new(out: mpsc::UnboundedSender<String>, process: Option<Child>) -> Arc<Self> {
        Arc::new(Self { out, next: AtomicU64::new(1), waiting: Mutex::default(), closed: AtomicBool::new(false), _process: process })
    }

    /// Ends the connection: calls waiting for an answer fail.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        for (_, waiting) in self.waiting.lock().unwrap().drain() {
            let _ = waiting.send(Err("the browser closed".into()));
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    pub fn receive(&self, text: &str, events: &Events) {
        let Ok(value) = serde_json::from_str::<Value>(text) else { return };
        if let Some(id) = value["id"].as_u64() {
            let Some(waiting) = self.waiting.lock().unwrap().remove(&id) else { return };
            let result = match value.get("error") {
                Some(error) => Err(error["message"].as_str().unwrap_or("unknown error").to_owned()),
                None => Ok(value.get("result").cloned().unwrap_or(Value::Null)),
            };
            let _ = waiting.send(result);
            return;
        }
        if let Some(method) = value["method"].as_str() {
            let session = value["sessionId"].as_str().map(str::to_owned);
            let _ = events.send((session, method.to_owned(), value.get("params").cloned().unwrap_or(Value::Null)));
        }
    }

    /// Calls a DevTools method of the browser (`session` None) or of an attached tab.
    pub async fn call(&self, session: Option<&str>, method: &str, params: Value) -> Result<Value, String> {
        if self.is_closed() {
            return Err("the browser closed".into());
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        let (tell, answer) = oneshot::channel();
        self.waiting.lock().unwrap().insert(id, tell);
        if self.out.send(message.to_string()).is_err() {
            self.waiting.lock().unwrap().remove(&id);
            return Err("the browser closed".into());
        }
        match tokio::time::timeout(CALL_TIMEOUT, answer).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("the browser closed".into()),
            Err(_) => {
                self.waiting.lock().unwrap().remove(&id);
                Err(format!("the browser did not answer {method} in {} s", CALL_TIMEOUT.as_secs()))
            }
        }
    }
}

pub fn system() -> Option<PathBuf> {
    system_browsers().into_iter().find(|p| p.is_file())
}

#[cfg(windows)]
fn system_browsers() -> Vec<PathBuf> {
    let roots = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].map(std::env::var_os);
    let apps = [
        "Google/Chrome/Application/chrome.exe",
        "Microsoft/Edge/Application/msedge.exe",
        "BraveSoftware/Brave-Browser/Application/brave.exe",
        "Chromium/Application/chrome.exe",
    ];
    apps.iter()
        .flat_map(|app| {
            roots
                .iter()
                .flatten()
                .map(move |root| Path::new(root).join(app))
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn system_browsers() -> Vec<PathBuf> {
    let roots = [
        Some(PathBuf::from("/Applications")),
        dirs::home_dir().map(|h| h.join("Applications")),
    ];
    let apps = [
        "Google Chrome.app/Contents/MacOS/Google Chrome",
        "Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "Brave Browser.app/Contents/MacOS/Brave Browser",
        "Chromium.app/Contents/MacOS/Chromium",
    ];
    apps.iter()
        .flat_map(|app| roots.iter().flatten().map(move |root| root.join(app)))
        .collect()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn system_browsers() -> Vec<PathBuf> {
    let names = [
        "google-chrome",
        "google-chrome-stable",
        "chromium",
        "chromium-browser",
        "microsoft-edge",
        "brave-browser",
    ];
    let path = std::env::var_os("PATH").unwrap_or_default();
    names
        .iter()
        .flat_map(|name| std::env::split_paths(&path).map(move |dir| dir.join(name)))
        .collect()
}

/// The same for a process known by its handle.
#[cfg(windows)]
pub fn contain_handle(handle: std::os::windows::io::RawHandle) {
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    use std::sync::LazyLock;
    static JOB: LazyLock<usize> = LazyLock::new(|| unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size,
        );
        job as usize
    });
    unsafe { AssignProcessToJobObject(*JOB as _, handle as _) };
}

