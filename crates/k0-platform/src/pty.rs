//! Cross-platform PTY adapter built on `portable-pty`.
//!
//! OS-specific pseudo-terminal behavior is concentrated here. The rest of K0
//! talks to [`PtySession`] and never to portable-pty directly.

use std::io::{Read, Write};
use std::path::PathBuf;

use parking_lot::Mutex;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};

use crate::error::PlatformError;

pub use portable_pty::ExitStatus;

/// Configuration for launching a local shell in a PTY.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtyConfig {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    #[serde(default)]
    pub env: Vec<(String, String)>,
    pub cols: u16,
    pub rows: u16,
}

impl PtyConfig {
    /// Build a config for `program`, inheriting the process environment.
    #[must_use]
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            cols: 120,
            rows: 30,
        }
    }

    /// Build a config for the platform default shell.
    #[must_use]
    pub fn default_shell() -> Self {
        let profile = crate::shell::default_shell();
        let mut config = Self::new(profile.program);
        config.args = profile.args;
        config
    }

    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    #[must_use]
    pub fn with_args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    #[must_use]
    pub fn with_size(mut self, cols: u16, rows: u16) -> Self {
        self.cols = cols.max(1);
        self.rows = rows.max(1);
        self
    }
}

/// The read and write halves of a PTY master.
pub struct PtyChannels {
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
}

/// A live local PTY session.
pub struct PtySession {
    master: Mutex<Box<dyn MasterPty + Send>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
}

impl PtySession {
    /// Spawn a PTY-backed child process.
    pub fn spawn(config: &PtyConfig) -> Result<(Self, PtyChannels), PlatformError> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: config.rows.max(1),
                cols: config.cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| PlatformError::Pty(e.to_string()))?;

        let mut builder = CommandBuilder::new(&config.program);
        builder.args(&config.args);
        if let Some(cwd) = &config.cwd {
            builder.cwd(cwd);
        }
        for (key, value) in &config.env {
            builder.env(key, value);
        }

        let child = pair
            .slave
            .spawn_command(builder)
            .map_err(|e| PlatformError::Pty(e.to_string()))?;
        tracing::debug!(program = %config.program, "spawned pty child");
        // Close our handle to the slave side so the child owns the terminal.
        drop(pair.slave);

        let master = pair.master;
        let reader = master
            .try_clone_reader()
            .map_err(|e| PlatformError::Pty(e.to_string()))?;
        let writer = master
            .take_writer()
            .map_err(|e| PlatformError::Pty(e.to_string()))?;

        let session = Self {
            master: Mutex::new(master),
            child: Mutex::new(child),
        };
        Ok((
            session,
            PtyChannels {
                reader,
                writer,
            },
        ))
    }

    /// Resize the terminal.
    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), PlatformError> {
        self.master
            .lock()
            .resize(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| PlatformError::Pty(e.to_string()))
    }

    /// Poll for exit without blocking.
    pub fn try_wait(&self) -> Result<Option<ExitStatus>, PlatformError> {
        self.child
            .lock()
            .try_wait()
            .map_err(|e| PlatformError::Pty(e.to_string()))
    }

    /// Block until the child exits.
    pub fn wait(&self) -> Result<ExitStatus, PlatformError> {
        self.child
            .lock()
            .wait()
            .map_err(|e| PlatformError::Pty(e.to_string()))
    }

    /// Terminate the child process.
    pub fn kill(&self) -> Result<(), PlatformError> {
        self.child
            .lock()
            .kill()
            .map_err(|e| PlatformError::Pty(e.to_string()))
    }

    /// The child's process id, when the platform exposes one.
    #[must_use]
    pub fn process_id(&self) -> Option<u32> {
        self.child.lock().process_id()
    }
}
