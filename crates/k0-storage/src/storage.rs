//! The local metadata database: settings, recent workspaces, open-document
//! recovery records, session history, and the durable collaboration sync queue.
//!
//! Project source files are **never** stored here; they remain ordinary files
//! on disk.

use std::path::Path;
use std::time::Duration;

use k0_domain::{DocumentId, MessageId, SessionId, WorkspaceId};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::de::DeserializeOwned;
use serde::Serialize;
use uuid::Uuid;

use crate::error::StorageError;
use crate::migrations::{migrate, SCHEMA_VERSION};

/// A recently opened workspace root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentWorkspace {
    pub id: String,
    pub path: String,
    pub last_opened_at: i64,
}

/// A durable record of an open document for crash recovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenDocumentRecord {
    pub document_id: DocumentId,
    pub workspace_id: WorkspaceId,
    pub uri: String,
    pub last_known_version: u64,
    pub recovery_path: Option<String>,
}

/// A recorded collaboration session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRecord {
    pub session_id: SessionId,
    pub workspace_id: Option<WorkspaceId>,
    pub role: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
}

/// A durable, not-yet-acknowledged collaboration update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSync {
    pub update_id: MessageId,
    pub session_id: SessionId,
    pub document_id: DocumentId,
    pub payload: Vec<u8>,
    pub created_at: i64,
}

/// Handle to the local SQLite metadata database.
pub struct Storage {
    conn: Mutex<Connection>,
}

impl Storage {
    /// Open (creating if needed) the database at `path`.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        Self::init(Connection::open(path)?)
    }

    /// Open an ephemeral in-memory database (tests, throwaway sessions).
    pub fn open_in_memory() -> Result<Self, StorageError> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self, StorageError> {
        conn.busy_timeout(Duration::from_secs(5))?;
        let _ = conn.query_row("PRAGMA journal_mode=WAL", [], |row| row.get::<_, String>(0));
        conn.pragma_update(None, "foreign_keys", "ON")?;
        migrate(&conn)?;
        tracing::debug!(version = SCHEMA_VERSION, "metadata database ready");
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// The applied schema version.
    pub fn schema_version(&self) -> Result<i64, StorageError> {
        let version = self.conn.lock().query_row(
            "SELECT MAX(version) FROM schema_migrations",
            [],
            |row| row.get::<_, Option<i64>>(0),
        )?;
        let version = version.unwrap_or(0);
        debug_assert!(version <= SCHEMA_VERSION);
        Ok(version)
    }

    // ---- settings -------------------------------------------------------

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), StorageError> {
        let now = crate::now_millis();
        self.conn.lock().execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value, now],
        )?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>, StorageError> {
        Ok(self
            .conn
            .lock()
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                row.get::<_, String>(0)
            })
            .optional()?)
    }

    pub fn set_json<T: Serialize>(&self, key: &str, value: &T) -> Result<(), StorageError> {
        let encoded = serde_json::to_string(value)?;
        self.set_setting(key, &encoded)
    }

    pub fn get_json<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, StorageError> {
        match self.get_setting(key)? {
            Some(raw) => Ok(Some(serde_json::from_str(&raw)?)),
            None => Ok(None),
        }
    }

    // ---- recent workspaces ---------------------------------------------

    /// Record that a workspace was opened now. Returns its id.
    pub fn touch_recent_workspace(&self, path: &Path) -> Result<String, StorageError> {
        let id = Uuid::new_v4().to_string();
        let path_str = path.to_string_lossy().into_owned();
        self.conn.lock().execute(
            "INSERT INTO recent_workspaces (id, path, last_opened_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(path) DO UPDATE SET last_opened_at = excluded.last_opened_at",
            params![id, path_str, crate::now_millis()],
        )?;
        Ok(id)
    }

    pub fn recent_workspaces(&self, limit: usize) -> Result<Vec<RecentWorkspace>, StorageError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT id, path, last_opened_at FROM recent_workspaces
             ORDER BY last_opened_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |row| {
            Ok(RecentWorkspace {
                id: row.get(0)?,
                path: row.get(1)?,
                last_opened_at: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    // ---- workspace state -----------------------------------------------

    pub fn save_workspace_state(
        &self,
        workspace_id: WorkspaceId,
        state_json: &str,
    ) -> Result<(), StorageError> {
        self.conn.lock().execute(
            "INSERT INTO workspace_state (workspace_id, state_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(workspace_id) DO UPDATE SET state_json = excluded.state_json, updated_at = excluded.updated_at",
            params![workspace_id.to_string(), state_json, crate::now_millis()],
        )?;
        Ok(())
    }

    pub fn load_workspace_state(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Option<String>, StorageError> {
        Ok(self
            .conn
            .lock()
            .query_row(
                "SELECT state_json FROM workspace_state WHERE workspace_id = ?1",
                [workspace_id.to_string()],
                |row| row.get::<_, String>(0),
            )
            .optional()?)
    }

    // ---- open documents (crash recovery) -------------------------------

    pub fn upsert_open_document(&self, record: &OpenDocumentRecord) -> Result<(), StorageError> {
        self.conn.lock().execute(
            "INSERT INTO open_documents
                (document_id, workspace_id, uri, last_known_version, recovery_path)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(document_id) DO UPDATE SET
                workspace_id = excluded.workspace_id,
                uri = excluded.uri,
                last_known_version = excluded.last_known_version,
                recovery_path = excluded.recovery_path",
            params![
                record.document_id.to_string(),
                record.workspace_id.to_string(),
                record.uri,
                record.last_known_version as i64,
                record.recovery_path,
            ],
        )?;
        Ok(())
    }

    pub fn remove_open_document(&self, document_id: DocumentId) -> Result<(), StorageError> {
        self.conn.lock().execute(
            "DELETE FROM open_documents WHERE document_id = ?1",
            [document_id.to_string()],
        )?;
        Ok(())
    }

    pub fn list_open_documents(&self) -> Result<Vec<OpenDocumentRecord>, StorageError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT document_id, workspace_id, uri, last_known_version, recovery_path
             FROM open_documents",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (doc, ws, uri, version, recovery) = row?;
            out.push(OpenDocumentRecord {
                document_id: parse_id(&doc)?,
                workspace_id: parse_id(&ws)?,
                uri,
                last_known_version: version.max(0) as u64,
                recovery_path: recovery,
            });
        }
        Ok(out)
    }

    // ---- session history -----------------------------------------------

    pub fn start_session(
        &self,
        session_id: SessionId,
        workspace_id: Option<WorkspaceId>,
        role: &str,
    ) -> Result<(), StorageError> {
        self.conn.lock().execute(
            "INSERT INTO session_history (session_id, workspace_id, role, started_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                session_id.to_string(),
                workspace_id.map(|w| w.to_string()),
                role,
                crate::now_millis(),
            ],
        )?;
        Ok(())
    }

    pub fn end_session(&self, session_id: SessionId) -> Result<(), StorageError> {
        self.conn.lock().execute(
            "UPDATE session_history SET ended_at = ?2 WHERE session_id = ?1 AND ended_at IS NULL",
            params![session_id.to_string(), crate::now_millis()],
        )?;
        Ok(())
    }

    pub fn list_sessions(&self) -> Result<Vec<SessionRecord>, StorageError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT session_id, workspace_id, role, started_at, ended_at
             FROM session_history ORDER BY started_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, Option<i64>>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (session, ws, role, started, ended) = row?;
            out.push(SessionRecord {
                session_id: parse_id(&session)?,
                workspace_id: ws.as_deref().map(parse_id).transpose()?,
                role,
                started_at: started,
                ended_at: ended,
            });
        }
        Ok(out)
    }

    // ---- pending collaboration sync ------------------------------------

    /// Persist an unacknowledged update, returning its id.
    pub fn enqueue_pending_sync(
        &self,
        session_id: SessionId,
        document_id: DocumentId,
        payload: &[u8],
    ) -> Result<MessageId, StorageError> {
        let update_id = MessageId::new();
        self.conn.lock().execute(
            "INSERT INTO pending_sync (update_id, session_id, document_id, payload, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                update_id.to_string(),
                session_id.to_string(),
                document_id.to_string(),
                payload,
                crate::now_millis(),
            ],
        )?;
        Ok(update_id)
    }

    pub fn list_pending_sync(
        &self,
        session_id: SessionId,
    ) -> Result<Vec<PendingSync>, StorageError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT update_id, session_id, document_id, payload, created_at
             FROM pending_sync WHERE session_id = ?1 ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map([session_id.to_string()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Vec<u8>>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (update, session, document, payload, created) = row?;
            out.push(PendingSync {
                update_id: parse_id(&update)?,
                session_id: parse_id(&session)?,
                document_id: parse_id(&document)?,
                payload,
                created_at: created,
            });
        }
        Ok(out)
    }

    pub fn remove_pending_sync(&self, update_id: MessageId) -> Result<(), StorageError> {
        self.conn.lock().execute(
            "DELETE FROM pending_sync WHERE update_id = ?1",
            [update_id.to_string()],
        )?;
        Ok(())
    }

    pub fn pending_sync_count(&self) -> Result<usize, StorageError> {
        let count = self.conn.lock().query_row(
            "SELECT COUNT(*) FROM pending_sync",
            [],
            |row| row.get::<_, i64>(0),
        )?;
        Ok(count.max(0) as usize)
    }
}

fn parse_id<T: std::str::FromStr>(raw: &str) -> Result<T, StorageError> {
    raw.parse()
        .map_err(|_| StorageError::NotFound(format!("malformed id: {raw}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn storage() -> Storage {
        Storage::open_in_memory().unwrap()
    }

    #[test]
    fn schema_migrates_once() {
        let store = storage();
        assert_eq!(store.schema_version().unwrap(), 1);
    }

    #[test]
    fn settings_roundtrip_strings_and_json() {
        let store = storage();
        assert!(store.get_setting("theme").unwrap().is_none());
        store.set_setting("theme", "graphite-violet").unwrap();
        assert_eq!(
            store.get_setting("theme").unwrap().as_deref(),
            Some("graphite-violet")
        );

        store.set_json("panels", &vec![1, 2, 3]).unwrap();
        let panels: Option<Vec<i32>> = store.get_json("panels").unwrap();
        assert_eq!(panels, Some(vec![1, 2, 3]));
    }

    #[test]
    fn recent_workspaces_ordered_and_deduped() {
        let store = storage();
        store.touch_recent_workspace(Path::new("/a")).unwrap();
        store.touch_recent_workspace(Path::new("/b")).unwrap();
        store.touch_recent_workspace(Path::new("/a")).unwrap();
        let recent = store.recent_workspaces(10).unwrap();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].path, "/a");
    }

    #[test]
    fn workspace_state_roundtrip() {
        let store = storage();
        let ws = WorkspaceId::new();
        assert!(store.load_workspace_state(ws).unwrap().is_none());
        store.save_workspace_state(ws, "{\"tab\":1}").unwrap();
        assert_eq!(
            store.load_workspace_state(ws).unwrap().as_deref(),
            Some("{\"tab\":1}")
        );
    }

    #[test]
    fn open_documents_upsert_and_list() {
        let store = storage();
        let doc = DocumentId::new();
        let mut record = OpenDocumentRecord {
            document_id: doc,
            workspace_id: WorkspaceId::new(),
            uri: "/p/a.rs".to_owned(),
            last_known_version: 1,
            recovery_path: None,
        };
        store.upsert_open_document(&record).unwrap();
        record.last_known_version = 2;
        store.upsert_open_document(&record).unwrap();
        let open = store.list_open_documents().unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].last_known_version, 2);
        store.remove_open_document(doc).unwrap();
        assert!(store.list_open_documents().unwrap().is_empty());
    }

    #[test]
    fn pending_sync_queue() {
        let store = storage();
        let session = SessionId::new();
        let doc = DocumentId::new();
        let update = store.enqueue_pending_sync(session, doc, b"payload").unwrap();
        assert_eq!(store.pending_sync_count().unwrap(), 1);
        let pending = store.list_pending_sync(session).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].payload, b"payload");
        store.remove_pending_sync(update).unwrap();
        assert_eq!(store.pending_sync_count().unwrap(), 0);
    }

    #[test]
    fn session_history_lifecycle() {
        let store = storage();
        let session = SessionId::new();
        store.start_session(session, None, "host").unwrap();
        store.end_session(session).unwrap();
        let sessions = store.list_sessions().unwrap();
        assert_eq!(sessions.len(), 1);
        assert!(sessions[0].ended_at.is_some());
    }
}
