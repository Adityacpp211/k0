//! K0 workspace service: project tree, ignore rules, safe file operations, and
//! filesystem watching.
//!
//! The filesystem is authoritative for saved files. The document engine is
//! authoritative for unsaved in-memory edits; reconciliation between the two is
//! coordinated by the application layer using events from this crate.

pub mod error;
pub mod ignore;
pub mod watcher;
pub mod workspace;

pub use error::WorkspaceError;
pub use ignore::{IgnorePolicy, is_heavy_dir, is_secret_path, is_vcs_dir};
pub use watcher::{WorkspaceEvent, WorkspaceEventKind, WorkspaceWatcher};
pub use workspace::{Workspace, WorkspaceEntry, WriteRegistry};
