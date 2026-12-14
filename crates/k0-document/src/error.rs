//! Typed document errors.

use k0_domain::DocumentId;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DocumentError {
    #[error("unknown document: {0}")]
    UnknownDocument(DocumentId),

    #[error("document already registered: {0}")]
    DuplicateDocument(DocumentId),

    #[error("range {start}..{end} is out of bounds for document of length {len}")]
    RangeOutOfBounds { start: usize, end: usize, len: usize },
}
