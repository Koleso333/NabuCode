use std::sync::{Arc, Mutex};
use ncore::{Core, Transport, HttpRequest, HttpResponse, TransportError};
use ncore_tokio::{HyperTransport, Proxy};
use crate::{BoxFuture, boxed};

#[derive(Clone)]
pub struct Connection {
    pub(crate) net: Arc<HyperTransport>,
    proxy: Option<String>,
}

impl Connection {
    pub fn new(proxy: Option<String>) -> Result<Self, String> {
        let config = proxy.as_deref().map(Proxy::parse).transpose()?;
        Ok(Self { net: Arc::new(HyperTransport::with_proxy(config)), proxy })
    }

    pub fn proxy(&self) -> Option<&str> {
        self.proxy.as_deref()
    }
}

pub type Resolve = Arc<dyn Fn(&str, &str) -> Connection + Send + Sync>;

#[derive(Clone, Default)]
pub(crate) struct Network(pub Option<Resolve>);

tokio::task_local! {
    static SELECTED: Mutex<(Option<String>, u32)>;
}

pub(crate) async fn track<T>(future: impl Future<Output = T>) -> (T, Option<String>, u32) {
    SELECTED.scope(Mutex::default(), async {
        let output = future.await;
        let (key, attempts) = SELECTED.with(|v| std::mem::take(&mut *v.lock().unwrap()));
        (output, key, attempts)
    }).await
}

impl Network {
    pub fn select(&self, provider: &str, key: &str) -> Option<Arc<HyperTransport>> {
        let resolve = self.0.as_ref()?;
        if !key.is_empty() {
            let _ = SELECTED.try_with(|v| v.lock().unwrap().0 = Some(key.into()));
        }
        Some(resolve(provider, key).net)
    }

    pub fn attempt(&self, provider: &str, key: &str) -> Option<Arc<HyperTransport>> {
        let _ = SELECTED.try_with(|v| v.lock().unwrap().1 += 1);
        self.select(provider, key)
    }

    pub fn core(&self, provider: &str, key: &str) -> Option<Core> {
        self.select(provider, key).map(|net| Core::builder(net).build())
    }

    pub fn proxy(&self, provider: &str, key: &str) -> Option<String> {
        match &self.0 {
            Some(resolve) => resolve(provider, key).proxy,
            None => Some(nabu_network::proxy_url().into()),
        }
    }

    pub fn chromium(&self, key: &str) -> Vec<String> {
        if self.0.is_none() { return nabu_network::chromium_args() }
        match self.proxy("aistudio", key) {
            Some(url) => vec![
                format!("--proxy-server={url}"), "--disable-quic".into(),
                "--force-webrtc-ip-handling-policy=disable_non_proxied_udp".into(),
                "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE 127.0.0.1, EXCLUDE [::1]".into(),
            ],
            None => vec!["--no-proxy-server".into()],
        }
    }

    pub fn transport(&self, provider: &str, key: &str, fallback: &Arc<dyn Transport>) -> Arc<dyn Transport> {
        if self.0.is_none() { return fallback.clone() }
        Arc::new(Bound { network: self.clone(), provider: provider.into(), key: key.into() })
    }
}

struct Bound {
    network: Network,
    provider: String,
    key: String,
}

impl Transport for Bound {
    fn send(&self, req: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, TransportError>> {
        boxed(async move {
            let net = self.network.select(&self.provider, &self.key).expect("bound network");
            net.send(req).await
        })
    }
}
