//! Typed language-service errors.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum LspError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("protocol error: {0}")]
    Protocol(String),

    #[error("rpc error {code}: {message}")]
    Rpc { code: i64, message: String },

    #[error("request timed out: {0}")]
    Timeout(String),

    #[error("language server closed the connection")]
    Closed,

    #[error("language server is not running")]
    NotRunning,
}
