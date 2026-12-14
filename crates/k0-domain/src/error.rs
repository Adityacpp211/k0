//! Typed domain errors.

use std::path::PathBuf;

use thiserror::Error;

use crate::permission::{Capability, Role};

/// Errors originating in shared domain logic.
#[derive(Debug, Error)]
pub enum DomainError {
    #[error("invalid path: {0}")]
    InvalidPath(String),

    #[error("invalid color literal: {0}")]
    InvalidColor(String),

    #[error("path {path} escapes workspace root {root}")]
    PathEscapesRoot { path: PathBuf, root: PathBuf },

    #[error("path {0} is not valid UTF-8")]
    NonUtf8Path(PathBuf),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("permission denied: role {role:?} lacks capability {capability:?}")]
    PermissionDenied { role: Role, capability: Capability },

    #[error("not found: {0}")]
    NotFound(String),

    #[error("invalid operation: {0}")]
    InvalidOperation(String),
}
