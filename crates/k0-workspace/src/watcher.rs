//! Filesystem watcher that reconciles external changes.
//!
//! K0's own writes are suppressed via a shared [`WriteRegistry`]. Events are
//! debounced and coalesced before being delivered to the consumer. The watcher
//! runs on its own thread so the UI thread is never blocked.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use k0_domain::FileUri;
use notify::{Event, EventKind, RecursiveMode, Watcher};

use crate::error::WorkspaceError;
use crate::ignore::{is_vcs_dir, IgnorePolicy};
use crate::workspace::{Workspace, WriteRegistry};

/// The kind of filesystem change observed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceEventKind {
    Created,
    Modified,
    Removed,
}

/// A debounced filesystem change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceEvent {
    pub uri: FileUri,
    pub kind: WorkspaceEventKind,
}

impl WorkspaceEvent {
    /// Whether this event still looks like K0's own write.
    #[must_use]
    pub fn is_self_write(&self, registry: &WriteRegistry) -> bool {
        registry.recently_written(self.uri.as_path(), Duration::from_millis(750))
    }
}

/// A running recursive filesystem watcher.
pub struct WorkspaceWatcher {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    _watcher: notify::RecommendedWatcher,
}

impl WorkspaceWatcher {
    /// Start watching `workspace`, delivering debounced events to `sink`.
    pub fn start(
        workspace: &Workspace,
        policy: IgnorePolicy,
        sink: Sender<WorkspaceEvent>,
    ) -> Result<Self, WorkspaceError> {
        let root = workspace.root().clone();
        let writes = workspace.writes();

        let (raw_tx, raw_rx) = channel::<notify::Result<Event>>();
        let mut watcher = notify::recommended_watcher(move |res| {
            let _ = raw_tx.send(res);
        })
        .map_err(|e| WorkspaceError::Rejected(format!("watcher init failed: {e}")))?;
        watcher
            .watch(root.as_path(), RecursiveMode::Recursive)
            .map_err(|e| WorkspaceError::Rejected(format!("watch failed: {e}")))?;

        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let handle = std::thread::Builder::new()
            .name("k0-fs-watcher".to_owned())
            .spawn(move || {
                run_loop(raw_rx, sink, root, writes, policy, stop_thread);
            })
            .map_err(WorkspaceError::Io)?;

        Ok(Self {
            stop,
            handle: Some(handle),
            _watcher: watcher,
        })
    }

    /// Stop watching and join the worker thread.
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for WorkspaceWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn run_loop(
    rx: Receiver<notify::Result<Event>>,
    sink: Sender<WorkspaceEvent>,
    root: FileUri,
    writes: Arc<WriteRegistry>,
    policy: IgnorePolicy,
    stop: Arc<AtomicBool>,
) {
    let debounce = Duration::from_millis(150);
    let mut pending: HashMap<PathBuf, WorkspaceEventKind> = HashMap::new();

    while !stop.load(Ordering::Relaxed) {
        match rx.recv_timeout(debounce) {
            Ok(Ok(event)) => {
                if let Some(kind) = classify(&event.kind) {
                    for path in event.paths {
                        absorb(&root, &writes, &policy, kind, path, &mut pending);
                    }
                }
            }
            Ok(Err(err)) => tracing::warn!(?err, "notify error"),
            Err(RecvTimeoutError::Timeout) => {
                if !pending.is_empty() {
                    flush(&sink, pending.drain());
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if !pending.is_empty() {
        flush(&sink, pending.drain());
    }
}

fn classify(kind: &EventKind) -> Option<WorkspaceEventKind> {
    match kind {
        EventKind::Create(_) => Some(WorkspaceEventKind::Created),
        EventKind::Modify(_) => Some(WorkspaceEventKind::Modified),
        EventKind::Remove(_) => Some(WorkspaceEventKind::Removed),
        _ => None,
    }
}

fn absorb(
    root: &FileUri,
    writes: &WriteRegistry,
    policy: &IgnorePolicy,
    kind: WorkspaceEventKind,
    path: PathBuf,
    pending: &mut HashMap<PathBuf, WorkspaceEventKind>,
) {
    if !path.starts_with(root.as_path()) {
        return;
    }
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        if is_vcs_dir(name) {
            return;
        }
        if !policy.include_hidden && name.starts_with('.') {
            return;
        }
    }
    let path = match std::fs::canonicalize(&path) {
        Ok(canonical) if canonical.starts_with(root.as_path()) => canonical,
        Ok(_) => return,
        Err(_) => path,
    };
    if writes.recently_written(&path, Duration::from_millis(750)) {
        return;
    }
    // A later event for the same path supersedes an earlier one.
    pending.insert(path, kind);
}

fn flush(sink: &Sender<WorkspaceEvent>, pending: impl Iterator<Item = (PathBuf, WorkspaceEventKind)>) {
    for (path, kind) in pending {
        let uri = match FileUri::new(path.clone()) {
            Ok(uri) => uri,
            Err(err) => {
                tracing::debug!(?err, path = %path.display(), "skipping non-utf8 watch path");
                continue;
            }
        };
        if sink.send(WorkspaceEvent { uri, kind }).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_event_kinds() {
        assert_eq!(
            classify(&EventKind::Create(notify::event::CreateKind::File)),
            Some(WorkspaceEventKind::Created)
        );
        assert_eq!(
            classify(&EventKind::Remove(notify::event::RemoveKind::File)),
            Some(WorkspaceEventKind::Removed)
        );
        assert_eq!(classify(&EventKind::Access(notify::event::AccessKind::Read)), None);
    }

    #[test]
    fn watcher_reports_external_write() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::open(dir.path()).unwrap();
        let (tx, rx) = channel();
        let watcher = WorkspaceWatcher::start(&ws, IgnorePolicy::default(), tx).unwrap();

        std::fs::write(dir.path().join("external.txt"), "hi").unwrap();
        let event = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("expected a watcher event");
        assert!(event.uri.as_str().ends_with("external.txt"));
        watcher.stop();
    }
}
