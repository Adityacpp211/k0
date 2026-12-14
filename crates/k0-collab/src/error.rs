//! Collaboration errors.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum CollabError {
    #[error("permission denied: {0}")]
    PermissionDenied(String),

    #[error("unknown participant")]
    UnknownParticipant,

    #[error("unknown document")]
    UnknownDocument,

    #[error("failed to decode collaboration payload: {0}")]
    Decode(String),

    #[error("invalid collaboration operation: {0}")]
    Invalid(String),

    #[error(transparent)]
    Domain(#[from] k0_domain::DomainError),
}
