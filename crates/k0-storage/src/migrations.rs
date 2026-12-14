//! Schema migrations for the local metadata database.

use rusqlite::Connection;

use crate::error::StorageError;

/// Current schema version.
pub const SCHEMA_VERSION: i64 = 1;

const MIGRATION_0001: &str = r#"
CREATE TABLE IF NOT EXISTS settings (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS recent_workspaces (
    id             TEXT PRIMARY KEY,
    path           TEXT NOT NULL UNIQUE,
    last_opened_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS workspace_state (
    workspace_id TEXT PRIMARY KEY,
    state_json   TEXT NOT NULL,
    updated_at   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS open_documents (
    document_id        TEXT PRIMARY KEY,
    workspace_id       TEXT NOT NULL,
    uri                TEXT NOT NULL,
    last_known_version INTEGER NOT NULL,
    recovery_path      TEXT
);

CREATE TABLE IF NOT EXISTS session_history (
    session_id  TEXT PRIMARY KEY,
    workspace_id TEXT,
    role        TEXT NOT NULL,
    started_at  INTEGER NOT NULL,
    ended_at    INTEGER
);

CREATE TABLE IF NOT EXISTS pending_sync (
    update_id   TEXT PRIMARY KEY,
    session_id  TEXT NOT NULL,
    document_id TEXT NOT NULL,
    payload     BLOB NOT NULL,
    created_at  INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_pending_sync_session ON pending_sync (session_id);
"#;

/// Apply all migrations needed to bring `conn` to the current schema version.
pub fn migrate(conn: &Connection) -> Result<(), StorageError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version    INTEGER PRIMARY KEY,
            applied_at INTEGER NOT NULL
        );",
    )?;

    let applied: Option<i64> = conn
        .query_row(
            "SELECT MAX(version) FROM schema_migrations",
            [],
            |row| row.get(0),
        )
        .ok()
        .flatten();

    if applied.unwrap_or(0) < 1 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(MIGRATION_0001)?;
        tx.execute(
            "INSERT OR REPLACE INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
            rusqlite::params![1i64, crate::now_millis()],
        )?;
        tx.commit()?;
    }

    debug_assert!(applied.unwrap_or(0) <= SCHEMA_VERSION);
    Ok(())
}
