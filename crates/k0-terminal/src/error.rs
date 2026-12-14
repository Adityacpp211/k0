//! Typed terminal errors.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum TerminalError {
    #[error("platform error: {0}")]
    Platform(#[from] k0_platform::PlatformError),

    #[error("unknown terminal: {0}")]
    UnknownTerminal(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}
