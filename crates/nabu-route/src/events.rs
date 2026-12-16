use std::sync::Arc;
use tokio::sync::broadcast;
use crate::types::Event;

#[derive(Clone)]
pub struct Events {
    pub(crate) network: crate::network::Network,
    sender: broadcast::Sender<Event>,
    notify: Arc<dyn Fn(Event) + Send + Sync>,
}

impl Events {
    pub fn new(notify: impl Fn(Event) + Send + Sync + 'static) -> Self {
        Self { network: Default::default(), sender: broadcast::channel(256).0, notify: Arc::new(notify) }
    }

    pub fn send(&self, event: Event) -> Result<usize, broadcast::error::SendError<Event>> {
        (self.notify)(event.clone());
        self.sender.send(event)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.sender.subscribe()
    }
}

impl From<broadcast::Sender<Event>> for Events {
    fn from(sender: broadcast::Sender<Event>) -> Self {
        Self { network: Default::default(), sender, notify: Arc::new(|_| {}) }
    }
}
