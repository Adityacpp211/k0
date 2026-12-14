//! The versioned protocol envelope.
//!
//! Every message is wrapped in an envelope carrying protocol version, session
//! and sender identity, a unique message id, and a timestamp. Fields are
//! validated before dispatch. The body is an internally tagged `kind` plus
//! `payload` so the wire format matches the architecture document.

use std::time::{SystemTime, UNIX_EPOCH};

use k0_domain::{MessageId, ParticipantId, SessionId};
use serde::{Deserialize, Serialize};

use crate::error::ProtocolError;
use crate::message::*;

/// The typed body of a protocol message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "payload", rename_all = "snake_case")]
pub enum MessageBody {
    Hello(Hello),
    HelloAck(HelloAck),
    JoinRequest(JoinRequest),
    JoinDecision(JoinDecision),
    ParticipantJoined(ParticipantJoined),
    ParticipantLeft(ParticipantLeft),
    WorkspaceManifest(WorkspaceManifest),
    FileSnapshot(FileSnapshot),
    DocumentSyncStep1(SyncStep),
    DocumentSyncStep2(DocumentUpdate),
    DocumentUpdate(DocumentUpdate),
    AwarenessUpdate(AwarenessUpdate),
    FileOperationRequest(FileOperationRequest),
    FileOperationResult(FileOperationResult),
    Ping(Ping),
    Pong(Pong),
    SessionClose(SessionClose),
    PermissionChanged(PermissionChanged),
}

impl MessageBody {
    /// Stable wire name of the message kind.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Hello(_) => "hello",
            Self::HelloAck(_) => "hello_ack",
            Self::JoinRequest(_) => "join_request",
            Self::JoinDecision(_) => "join_decision",
            Self::ParticipantJoined(_) => "participant_joined",
            Self::ParticipantLeft(_) => "participant_left",
            Self::WorkspaceManifest(_) => "workspace_manifest",
            Self::FileSnapshot(_) => "file_snapshot",
            Self::DocumentSyncStep1(_) => "document_sync_step1",
            Self::DocumentSyncStep2(_) => "document_sync_step2",
            Self::DocumentUpdate(_) => "document_update",
            Self::AwarenessUpdate(_) => "awareness_update",
            Self::FileOperationRequest(_) => "file_operation_request",
            Self::FileOperationResult(_) => "file_operation_result",
            Self::Ping(_) => "ping",
            Self::Pong(_) => "pong",
            Self::SessionClose(_) => "session_close",
            Self::PermissionChanged(_) => "permission_changed",
        }
    }

    /// Whether the host must authorize the sender before acting on the message.
    #[must_use]
    pub const fn requires_authorization(&self) -> bool {
        matches!(
            self,
            Self::FileOperationRequest(_)
                | Self::JoinDecision(_)
                | Self::PermissionChanged(_)
                | Self::SessionClose(_)
                | Self::WorkspaceManifest(_)
                | Self::FileSnapshot(_)
        )
    }
}

/// The outer protocol envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub protocol_version: u32,
    pub session_id: SessionId,
    pub message_id: MessageId,
    pub sender_id: ParticipantId,
    pub sent_at_ms: u64,
    #[serde(flatten)]
    pub body: MessageBody,
}

impl Envelope {
    /// Build a new envelope with the current build's protocol version and a
    /// fresh message id and timestamp.
    #[must_use]
    pub fn new(session_id: SessionId, sender_id: ParticipantId, body: MessageBody) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            session_id,
            message_id: MessageId::new(),
            sender_id,
            sent_at_ms: now_millis(),
            body,
        }
    }

    /// Validate protocol compatibility and required fields.
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.protocol_version != PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion {
                got: self.protocol_version,
                expected: PROTOCOL_VERSION,
            });
        }
        if self.session_id.as_uuid().is_nil() {
            return Err(ProtocolError::MissingField("session_id"));
        }
        if self.message_id.as_uuid().is_nil() {
            return Err(ProtocolError::MissingField("message_id"));
        }
        if self.sender_id.as_uuid().is_nil() {
            return Err(ProtocolError::MissingField("sender_id"));
        }
        self.validate_body()
    }

    fn validate_body(&self) -> Result<(), ProtocolError> {
        match &self.body {
            MessageBody::Hello(hello) => {
                if hello.client_name.is_empty() {
                    return Err(ProtocolError::MissingField("client_name"));
                }
            }
            MessageBody::JoinRequest(req) => {
                if req.display_name.trim().is_empty() {
                    return Err(ProtocolError::MissingField("display_name"));
                }
            }
            MessageBody::WorkspaceManifest(manifest) => {
                for entry in &manifest.entries {
                    validate_relative_path(&entry.path)?;
                }
            }
            MessageBody::FileSnapshot(snapshot) => {
                validate_relative_path(&snapshot.path)?;
            }
            MessageBody::FileOperationRequest(req) => match &req.operation {
                FileOperation::CreateFile { path }
                | FileOperation::CreateDir { path }
                | FileOperation::Delete { path } => validate_relative_path(path)?,
                FileOperation::Rename { from, to } => {
                    validate_relative_path(from)?;
                    validate_relative_path(to)?;
                }
            },
            _ => {}
        }
        Ok(())
    }

    /// Encode the envelope as JSON bytes, enforcing the maximum message size.
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        self.validate()?;
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() > MAX_MESSAGE_BYTES {
            return Err(ProtocolError::MessageTooLarge {
                size: bytes.len(),
                max: MAX_MESSAGE_BYTES,
            });
        }
        Ok(bytes)
    }

    /// Decode and validate an envelope from JSON bytes.
    pub fn decode(bytes: &[u8]) -> Result<Self, ProtocolError> {
        if bytes.len() > MAX_MESSAGE_BYTES {
            return Err(ProtocolError::MessageTooLarge {
                size: bytes.len(),
                max: MAX_MESSAGE_BYTES,
            });
        }
        let envelope: Self = serde_json::from_slice(bytes)?;
        envelope.validate()?;
        Ok(envelope)
    }
}

/// Reject absolute, parent-escaping, or empty relative paths in protocol data.
fn validate_relative_path(path: &str) -> Result<(), ProtocolError> {
    if path.is_empty() {
        return Err(ProtocolError::MissingField("path"));
    }
    if path.starts_with('/') || path.starts_with('\\') {
        return Err(ProtocolError::Malformed(format!(
            "absolute path not allowed: {path}"
        )));
    }
    // Reject Windows drive prefixes like C:\ or C:/.
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(ProtocolError::Malformed(format!(
            "drive-qualified path not allowed: {path}"
        )));
    }
    for segment in path.split(['/', '\\']) {
        if segment == ".." {
            return Err(ProtocolError::Malformed(format!(
                "parent traversal not allowed: {path}"
            )));
        }
    }
    Ok(())
}

/// Milliseconds since the Unix epoch.
#[must_use]
pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envelope(body: MessageBody) -> Envelope {
        Envelope::new(SessionId::new(), ParticipantId::new(), body)
    }

    #[test]
    fn ping_roundtrips() {
        let env = envelope(MessageBody::Ping(Ping { nonce: 42 }));
        let bytes = env.encode().unwrap();
        let decoded = Envelope::decode(&bytes).unwrap();
        assert_eq!(decoded, env);
        assert_eq!(decoded.body.kind(), "ping");
    }

    #[test]
    fn wire_format_has_kind_and_payload() {
        let env = envelope(MessageBody::Ping(Ping { nonce: 1 }));
        let json: serde_json::Value = serde_json::from_slice(&env.encode().unwrap()).unwrap();
        assert_eq!(json["kind"], "ping");
        assert_eq!(json["payload"]["nonce"], 1);
        assert_eq!(json["protocol_version"], PROTOCOL_VERSION);
    }

    #[test]
    fn rejects_wrong_protocol_version() {
        let mut env = envelope(MessageBody::Ping(Ping { nonce: 1 }));
        env.protocol_version = 999;
        assert!(matches!(
            env.validate(),
            Err(ProtocolError::UnsupportedVersion { .. })
        ));
    }

    #[test]
    fn rejects_oversized_messages() {
        let big = vec![b'x'; MAX_MESSAGE_BYTES + 1];
        assert!(matches!(
            Envelope::decode(&big),
            Err(ProtocolError::MessageTooLarge { .. })
        ));
    }

    #[test]
    fn rejects_parent_traversal_in_file_operations() {
        let env = envelope(MessageBody::FileOperationRequest(FileOperationRequest {
            operation_id: MessageId::new(),
            operation: FileOperation::CreateFile {
                path: "../escape.txt".to_owned(),
            },
        }));
        assert!(matches!(
            env.validate(),
            Err(ProtocolError::Malformed(_))
        ));
    }

    #[test]
    fn rejects_absolute_paths_in_manifest() {
        let env = envelope(MessageBody::WorkspaceManifest(WorkspaceManifest {
            workspace_id: k0_domain::WorkspaceId::new(),
            entries: vec![ManifestEntry {
                path: "/etc/passwd".to_owned(),
                is_dir: false,
                size: 0,
                language: None,
            }],
        }));
        assert!(env.validate().is_err());
    }

    #[test]
    fn privileged_messages_are_flagged() {
        assert!(MessageBody::FileOperationRequest(FileOperationRequest {
            operation_id: MessageId::new(),
            operation: FileOperation::Delete {
                path: "a".to_owned()
            },
        })
        .requires_authorization());
        assert!(!MessageBody::Ping(Ping { nonce: 0 }).requires_authorization());
    }
}
