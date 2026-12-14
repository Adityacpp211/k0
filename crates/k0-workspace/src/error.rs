//! Typed workspace errors.

use k0_domain::DomainError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum WorkspaceError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    Domain(#[from] DomainError),

    #[error("workspace root is not a directory: {0}")]
    NotADirectory(String),

    #[error("path is outside the workspace root: {0}")]
    OutsideRoot(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("operation rejected: {0}")]
    Rejected(String),
}
