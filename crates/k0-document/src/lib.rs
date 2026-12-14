//! K0 canonical document and buffer engine.
//!
//! This crate is the center of K0. Every open file has exactly one `Document`.
//! UI editing, syntax, LSP, autosave, and collaboration all flow through the
//! typed edit stream exposed here.
//!
//! # Offset convention
//!
//! Internally K0 uses **char** offsets. Conversions to UTF-8 bytes and to the
//! LSP UTF-16 position model are provided by [`buffer::RopeBuffer`].

pub mod buffer;
pub mod document;
pub mod error;
pub mod history;
pub mod store;

pub use buffer::{LineEnding, RopeBuffer};
pub use document::{AppliedEdit, Document, DocumentSnapshot, DocumentSummary};
pub use error::DocumentError;
pub use history::{transform_offset, transform_range, UndoEntry, UndoManager};
pub use store::{DocumentService, DocumentStore};
