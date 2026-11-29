use ncore::rt::{BoxFuture, MaybeSend, MaybeSync, boxed};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Mutex;

#[derive(Clone, Serialize, Deserialize)]
pub struct Credentials {
    pub cookie: String,
    pub organization: String,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("cookie", &"[REDACTED]")
            .field("organization", &self.organization)
            .finish()
    }
}

impl Credentials {
    pub fn validate(&self) -> Result<(), String> {
        if self.cookie.is_empty()
            || self.cookie.chars().any(|c| c.is_control())
            || !self.cookie.split(';').any(|part| {
                part.trim().starts_with("sessionKey=") || part.trim().starts_with("sessionKeyV3=")
            })
        {
            return Err("missing or invalid Claude Chat session cookie".into());
        }
        if uuid::Uuid::parse_str(&self.organization).is_err() {
            return Err("invalid Claude Chat organization UUID".into());
        }
        Ok(())
    }
}

pub trait CredentialStore: MaybeSend + MaybeSync {
    fn load(&self) -> BoxFuture<'_, Result<Credentials, String>>;
}

#[derive(Debug)]
pub struct MemoryStore(Mutex<Credentials>);

impl MemoryStore {
    pub fn new(credentials: Credentials) -> Self {
        Self(Mutex::new(credentials))
    }
    pub fn replace(&self, credentials: Credentials) {
        *self.0.lock().unwrap() = credentials;
    }
}

impl CredentialStore for MemoryStore {
    fn load(&self) -> BoxFuture<'_, Result<Credentials, String>> {
        boxed(async { Ok(self.0.lock().unwrap().clone()) })
    }
}
