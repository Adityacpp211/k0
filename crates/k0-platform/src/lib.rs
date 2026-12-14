//! K0 operating-system adapters.
//!
//! This is the only crate that is allowed to concentrate OS-specific APIs:
//! directory resolution, process spawning, pseudo-terminals, and secret storage.
//! Every capability is exposed behind a trait or stable struct so the rest of
//! the application never branches on the operating system.

pub mod error;
pub mod paths;
pub mod process;
pub mod pty;
pub mod secret;
pub mod shell;

pub use error::PlatformError;
pub use paths::AppPaths;
pub use process::{find_executable, run_captured, spawn_piped, ProcessSpec};
pub use pty::{ExitStatus, PtyChannels, PtyConfig, PtySession};
pub use secret::{default_store, MemorySecretStore, SecretStore};
pub use shell::{default_shell, known_shells, ShellProfile};
