//! Typed protocol errors.

use thiserror::Error;

/// Errors produced while validating or (de)serializing protocol messages.
#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("unsupported protocol version {got} (expected {expected})")]
    UnsupportedVersion { got: u32, expected: u32 },

    #[error("message exceeds maximum size of {max} bytes (was {size})")]
    MessageTooLarge { size: usize, max: usize },

    #[error("missing required field: {0}")]
    MissingField(&'static str),

    #[error("malformed message: {0}")]
    Malformed(String),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}
