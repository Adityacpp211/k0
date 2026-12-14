//! Editor errors.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum EditorError {
    #[error(transparent)]
    Document(#[from] k0_document::DocumentError),

    #[error("editor is bound to a different document")]
    DocumentMismatch,
}
