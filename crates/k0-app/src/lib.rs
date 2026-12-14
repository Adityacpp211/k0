//! K0 application orchestration.
//!
//! This crate sits between the UI shell and the lower-level services. It owns
//! the workspace, open documents and editors, local storage, terminals, and the
//! optional collaboration session, and exposes a single command/event boundary.

pub mod app;
pub mod command;
pub mod error;
pub mod event;

pub use app::App;
pub use command::AppCommand;
pub use error::AppError;
pub use event::AppEvent;
