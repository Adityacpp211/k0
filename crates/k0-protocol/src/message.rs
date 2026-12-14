//! Typed protocol payloads exchanged between K0 clients and the host/relay.

use k0_domain::theme::Color;
use k0_domain::{DocumentId, MessageId, ParticipantId, Role, SessionId};
use serde::{Deserialize, Serialize};

/// The protocol version implemented by this build.
pub const PROTOCOL_VERSION: u32 = 1;

/// Maximum accepted JSON message size, in bytes.
pub const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

/// Client identity sent during the `hello` handshake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol_version: u32,
    pub client_name: String,
    pub client_version: String,
}

/// The host's reply to `hello`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloAck {
    pub protocol_version: u32,
    pub session_id: SessionId,
    pub host_participant_id: ParticipantId,
    pub session_name: String,
}

/// A guest's request to join a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinRequest {
    pub display_name: String,
}

/// The host's decision on a join request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinDecision {
    pub participant_id: ParticipantId,
    pub accepted: bool,
    pub role: Role,
    pub reason: Option<String>,
}

/// Stable description of a participant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParticipantInfo {
    pub id: ParticipantId,
    pub display_name: String,
    pub role: Role,
    pub color: Color,
}

/// A participant joined the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParticipantJoined {
    pub participant: ParticipantInfo,
}

/// A participant left the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParticipantLeft {
    pub participant_id: ParticipantId,
}

/// One entry in a workspace manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestEntry {
    /// Path relative to the workspace root, using forward slashes.
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub language: Option<String>,
}

/// A filtered listing of the shared workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceManifest {
    pub workspace_id: k0_domain::WorkspaceId,
    pub entries: Vec<ManifestEntry>,
}

/// Initial content of a permitted file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSnapshot {
    /// Path relative to the workspace root.
    pub path: String,
    pub content: String,
    pub document_id: DocumentId,
    pub version: u64,
    pub language: Option<String>,
}

/// Yrs state vector for the first synchronization step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncStep {
    pub document_id: DocumentId,
    pub state_vector: Vec<u8>,
}

/// A Yrs update payload for synchronization or incremental application.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentUpdate {
    pub document_id: DocumentId,
    pub update: Vec<u8>,
}

/// A collaborator's cursor within a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorPosition {
    pub document_id: DocumentId,
    pub anchor: usize,
    pub head: usize,
}

/// Ephemeral presence information.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AwarenessUpdate {
    pub participant_id: ParticipantId,
    pub display_name: String,
    pub color: Color,
    pub cursor: Option<CursorPosition>,
    pub active: bool,
}

/// A validated workspace file operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum FileOperation {
    CreateFile { path: String },
    CreateDir { path: String },
    Rename { from: String, to: String },
    Delete { path: String },
}

/// A request to mutate the shared workspace, subject to host authorization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOperationRequest {
    pub operation_id: MessageId,
    pub operation: FileOperation,
}

/// The host's result for a file operation request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOperationResult {
    pub operation_id: MessageId,
    pub success: bool,
    pub error: Option<String>,
}

/// Reason a session is closing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionClose {
    pub reason: String,
}

/// A participant's role changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionChanged {
    pub participant_id: ParticipantId,
    pub role: Role,
}

/// Liveness probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ping {
    pub nonce: u64,
}

/// Liveness reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pong {
    pub nonce: u64,
}
