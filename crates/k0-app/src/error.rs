//! Typed application errors.
//!
//! Every failure is surfaced as a specific variant so the UI can react without
//! string matching. Lower-layer errors are wrapped transparently.

use k0_domain::DocumentId;
use k0_terminal::error::TerminalError;
use k0_terminal::TerminalId;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error(transparent)]
    Workspace(#[from] k0_workspace::WorkspaceError),

    #[error(transparent)]
    Domain(#[from] k0_domain::DomainError),

    #[error(transparent)]
    Document(#[from] k0_document::DocumentError),

    #[error(transparent)]
    Storage(#[from] k0_storage::StorageError),

    #[error(transparent)]
    Editor(#[from] k0_editor::EditorError),

    #[error(transparent)]
    Terminal(#[from] TerminalError),

    #[error(transparent)]
    Collab(#[from] k0_collab::CollabError),

    #[error("no workspace is open")]
    NoWorkspace,

    #[error("no storage backend is configured")]
    NoStorage,

    #[error("unknown document: {0}")]
    UnknownDocument(DocumentId),

    #[error("unknown terminal: {0}")]
    UnknownTerminal(TerminalId),

    #[error("unknown theme: {0}")]
    UnknownTheme(String),

    #[error("a collaboration session is already active")]
    SessionAlreadyActive,

    #[error("no collaboration session is active")]
    NoSession,

    #[error("the active session is bound to a different document")]
    SessionDocumentMismatch,
}
