//! Shared, dependency-light domain types for K0.
//!
//! This crate intentionally depends only on `serde`, `thiserror`, and `uuid`.
//! It must never depend on the GUI, filesystem, database, or network stacks.

pub mod edit;
pub mod error;
pub mod ids;
pub mod language;
pub mod permission;
pub mod text;
pub mod theme;
pub mod uri;

pub use edit::{EditOrigin, TextEdit};
pub use error::DomainError;
pub use ids::{DocumentId, MessageId, ParticipantId, SessionId, WorkspaceId};
pub use language::LanguageId;
pub use permission::{Capability, PermissionPolicy, Role};
pub use text::{Position, Selection, TextRange};
pub use theme::{Theme, ThemeTokens};
pub use uri::FileUri;
