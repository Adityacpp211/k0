//! Collaboration for K0: Yrs CRDT documents, presence, and session permissions.

pub mod document;
pub mod error;
pub mod presence;
pub mod session;

pub use document::{client_id_for, SharedDocument};
pub use error::CollabError;
pub use presence::Presence;
pub use session::{CollaborationSession, SessionSnapshot, SessionState};
