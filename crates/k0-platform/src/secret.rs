//! Secret storage abstraction.
//!
//! Application code depends on the [`SecretStore`] trait. The default store
//! reads from prefixed environment variables; a future build can plug an OS
//! keyring/credential-manager adapter in here without touching callers. Secrets
//! must never be written to project files or logs.

use std::collections::HashMap;

use parking_lot::Mutex;

use crate::error::PlatformError;

/// A store for sensitive values such as session tokens and private keys.
pub trait SecretStore: Send + Sync {
    fn set(&self, key: &str, value: &str) -> Result<(), PlatformError>;
    fn get(&self, key: &str) -> Result<Option<String>, PlatformError>;
    fn delete(&self, key: &str) -> Result<(), PlatformError>;
}

/// In-memory store used by tests and ephemeral sessions.
#[derive(Default)]
pub struct MemorySecretStore {
    entries: Mutex<HashMap<String, String>>,
}

impl MemorySecretStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for MemorySecretStore {
    fn set(&self, key: &str, value: &str) -> Result<(), PlatformError> {
        self.entries.lock().insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn get(&self, key: &str) -> Result<Option<String>, PlatformError> {
        Ok(self.entries.lock().get(key).cloned())
    }

    fn delete(&self, key: &str) -> Result<(), PlatformError> {
        self.entries.lock().remove(key);
        Ok(())
    }
}

/// Read-only store backed by environment variables such as
/// `K0_SECRET_SESSION_TOKEN`.
pub struct EnvSecretStore {
    prefix: String,
}

impl EnvSecretStore {
    #[must_use]
    pub fn new(prefix: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
        }
    }

    fn env_name(&self, key: &str) -> String {
        let sanitized: String = key
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_uppercase()
                } else {
                    '_'
                }
            })
            .collect();
        format!("{}{}", self.prefix, sanitized)
    }
}

impl SecretStore for EnvSecretStore {
    fn set(&self, _key: &str, _value: &str) -> Result<(), PlatformError> {
        Err(PlatformError::Secret(
            "environment secret store is read-only".to_owned(),
        ))
    }

    fn get(&self, key: &str) -> Result<Option<String>, PlatformError> {
        Ok(std::env::var(self.env_name(key)).ok())
    }

    fn delete(&self, _key: &str) -> Result<(), PlatformError> {
        Err(PlatformError::Secret(
            "environment secret store is read-only".to_owned(),
        ))
    }
}

/// The default secret store for this build.
#[must_use]
pub fn default_store() -> Box<dyn SecretStore> {
    Box::new(EnvSecretStore::new("K0_SECRET_"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_roundtrip() {
        let store = MemorySecretStore::new();
        assert!(store.get("token").unwrap().is_none());
        store.set("token", "abc").unwrap();
        assert_eq!(store.get("token").unwrap().as_deref(), Some("abc"));
        store.delete("token").unwrap();
        assert!(store.get("token").unwrap().is_none());
    }

    #[test]
    fn env_store_sanitizes_names() {
        let store = EnvSecretStore::new("K0_SECRET_");
        assert_eq!(store.env_name("session-token"), "K0_SECRET_SESSION_TOKEN");
    }
}
