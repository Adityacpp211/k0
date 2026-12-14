//! K0 SQLite-backed metadata storage.
//!
//! Persists preferences, recent workspaces, open-document recovery records,
//! session history, and the durable collaboration sync queue. Project source
//! files are never stored here.

pub mod error;
pub mod migrations;
pub mod storage;

pub use error::StorageError;
pub use migrations::{migrate, SCHEMA_VERSION};
pub use storage::{OpenDocumentRecord, PendingSync, RecentWorkspace, SessionRecord, Storage};

/// Milliseconds since the Unix epoch.
#[must_use]
pub fn now_millis() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
