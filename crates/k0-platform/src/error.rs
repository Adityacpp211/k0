//! Typed platform errors.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("pty error: {0}")]
    Pty(String),

    #[error("process error: {0}")]
    Process(String),

    #[error("secret store error: {0}")]
    Secret(String),

    #[error("no home/config directory available")]
    NoHomeDirectory,
}
