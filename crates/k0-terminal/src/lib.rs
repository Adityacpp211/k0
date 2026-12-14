//! Local terminal sessions backed by a PTY with bounded output history.
//!
//! Terminal I/O runs off the UI thread. Output is retained only up to a fixed
//! byte budget; when the budget is exceeded the oldest bytes are dropped. This
//! prevents unbounded memory growth during long-running programs.
//!
//! Terminals are **local only**. Joining a collaboration session never grants
//! access to another participant's terminal.

pub mod error;

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use k0_platform::{PtyConfig, PtySession};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::TerminalError;

/// Identifies a terminal tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TerminalId(pub Uuid);

impl TerminalId {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for TerminalId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for TerminalId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Events emitted as a terminal produces output or exits.
#[derive(Debug, Clone)]
pub enum TerminalEvent {
    Output { id: TerminalId, data: Vec<u8> },
    Exited { id: TerminalId, code: i32 },
}

/// A live terminal session.
pub struct TerminalSession {
    id: TerminalId,
    program: String,
    pty: Arc<PtySession>,
    writer: Mutex<Box<dyn Write + Send>>,
    output: Arc<Mutex<VecDeque<u8>>>,
    cols: AtomicU16,
    rows: AtomicU16,
}

const READ_CHUNK: usize = 8192;

impl TerminalSession {
    #[must_use]
    pub fn id(&self) -> TerminalId {
        self.id
    }

    #[must_use]
    pub fn program(&self) -> &str {
        &self.program
    }

    /// Send bytes to the terminal's stdin.
    pub fn write(&self, data: &[u8]) -> Result<(), TerminalError> {
        let mut writer = self.writer.lock();
        writer.write_all(data)?;
        writer.flush()?;
        Ok(())
    }

    /// Resize the PTY.
    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), TerminalError> {
        self.pty.resize(cols, rows)?;
        self.cols.store(cols, Ordering::Relaxed);
        self.rows.store(rows, Ordering::Relaxed);
        Ok(())
    }

    #[must_use]
    pub fn size(&self) -> (u16, u16) {
        (
            self.cols.load(Ordering::Relaxed),
            self.rows.load(Ordering::Relaxed),
        )
    }

    /// The retained output tail as raw bytes.
    #[must_use]
    pub fn output_bytes(&self) -> Vec<u8> {
        self.output.lock().iter().copied().collect()
    }

    /// The retained output tail decoded lossily as UTF-8.
    #[must_use]
    pub fn output_text(&self) -> String {
        String::from_utf8_lossy(&self.output_bytes()).into_owned()
    }

    /// Terminate the child process.
    pub fn kill(&self) -> Result<(), TerminalError> {
        self.pty.kill()?;
        Ok(())
    }

    #[must_use]
    pub fn exit_status(&self) -> Option<u32> {
        match self.pty.try_wait() {
            Ok(Some(status)) => Some(status.exit_code()),
            _ => None,
        }
    }
}

/// Manages the set of local terminal sessions.
pub struct TerminalManager {
    sessions: Mutex<HashMap<TerminalId, Arc<TerminalSession>>>,
    max_output_bytes: usize,
}

impl TerminalManager {
    /// Create a manager that retains at most `max_output_bytes` per terminal.
    #[must_use]
    pub fn new(max_output_bytes: usize) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            max_output_bytes: max_output_bytes.max(1024),
        }
    }

    /// Default manager with a 1 MiB per-terminal output budget.
    #[must_use]
    pub fn with_defaults() -> Self {
        Self::new(1024 * 1024)
    }

    /// Spawn a new terminal. Output and exit events are delivered to `sink`.
    pub fn spawn(
        &self,
        config: PtyConfig,
        sink: Sender<TerminalEvent>,
    ) -> Result<TerminalId, TerminalError> {
        let id = TerminalId::new();
        let (pty, channels) = PtySession::spawn(&config)?;
        let pty = Arc::new(pty);

        let output = Arc::new(Mutex::new(VecDeque::new()));
        let output_thread = Arc::clone(&output);
        let pty_thread = Arc::clone(&pty);
        let max = self.max_output_bytes;
        let program = config.program.clone();

        std::thread::Builder::new()
            .name(format!("k0-term-{}", &id.0.to_string()[..8]))
            .spawn(move || {
                read_loop(id, channels.reader, output_thread, pty_thread, max, sink);
            })
            .map_err(TerminalError::Io)?;

        let session = Arc::new(TerminalSession {
            id,
            program,
            pty,
            writer: Mutex::new(channels.writer),
            output,
            cols: AtomicU16::new(config.cols),
            rows: AtomicU16::new(config.rows),
        });
        self.sessions.lock().insert(id, session);
        Ok(id)
    }

    #[must_use]
    pub fn get(&self, id: TerminalId) -> Option<Arc<TerminalSession>> {
        self.sessions.lock().get(&id).cloned()
    }

    pub fn write(&self, id: TerminalId, data: &[u8]) -> Result<(), TerminalError> {
        let session = self
            .get(id)
            .ok_or_else(|| TerminalError::UnknownTerminal(id.to_string()))?;
        session.write(data)
    }

    pub fn resize(&self, id: TerminalId, cols: u16, rows: u16) -> Result<(), TerminalError> {
        let session = self
            .get(id)
            .ok_or_else(|| TerminalError::UnknownTerminal(id.to_string()))?;
        session.resize(cols, rows)
    }

    /// Kill and forget a terminal.
    pub fn close(&self, id: TerminalId) -> Result<(), TerminalError> {
        let session = self
            .sessions
            .lock()
            .remove(&id)
            .ok_or_else(|| TerminalError::UnknownTerminal(id.to_string()))?;
        let _ = session.kill();
        Ok(())
    }

    /// Kill and remove every terminal.
    pub fn close_all(&self) {
        let sessions: Vec<_> = self.sessions.lock().drain().map(|(_, s)| s).collect();
        for session in sessions {
            let _ = session.kill();
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.sessions.lock().len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sessions.lock().is_empty()
    }
}

impl Drop for TerminalManager {
    fn drop(&mut self) {
        self.close_all();
    }
}

fn read_loop(
    id: TerminalId,
    mut reader: Box<dyn Read + Send>,
    output: Arc<Mutex<VecDeque<u8>>>,
    pty: Arc<PtySession>,
    max: usize,
    sink: Sender<TerminalEvent>,
) {
    let mut buffer = [0u8; READ_CHUNK];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                let chunk = buffer[..n].to_vec();
                {
                    let mut out = output.lock();
                    out.extend(chunk.iter().copied());
                    while out.len() > max {
                        out.pop_front();
                    }
                }
                if sink
                    .send(TerminalEvent::Output {
                        id,
                        data: chunk,
                    })
                    .is_err()
                {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let code = pty
        .wait()
        .map(|status| status.exit_code() as i32)
        .unwrap_or(-1);
    let _ = sink.send(TerminalEvent::Exited { id, code });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn spawn_echo_and_read_output() {
        let manager = TerminalManager::with_defaults();
        let (tx, rx) = channel();

        #[cfg(windows)]
        let config = PtyConfig::new("cmd.exe").with_args(["/C", "echo hello"]);
        #[cfg(not(windows))]
        let config = PtyConfig::new("sh").with_args(["-c", "echo hello"]);

        let id = manager.spawn(config, tx).unwrap();

        // Drain events until exit or timeout.
        let mut saw_output = false;
        loop {
            match rx.recv_timeout(Duration::from_secs(10)) {
                Ok(TerminalEvent::Output { data, .. }) => {
                    if String::from_utf8_lossy(&data).contains("hello") {
                        saw_output = true;
                    }
                }
                Ok(TerminalEvent::Exited { .. }) => break,
                Err(_) => break,
            }
        }
        assert!(saw_output, "expected echo output from terminal");
        let _ = manager.close(id);
    }

    #[test]
    fn output_buffer_is_bounded() {
        let manager = TerminalManager::new(4096);
        let (tx, _rx) = channel();
        #[cfg(windows)]
        let config = PtyConfig::new("cmd.exe").with_args(["/C", "echo done"]);
        #[cfg(not(windows))]
        let config = PtyConfig::new("sh").with_args(["-c", "echo done"]);
        let id = manager.spawn(config, tx).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let session = manager.get(id).unwrap();
        assert!(session.output_bytes().len() <= 4096);
        let _ = manager.close(id);
    }
}
