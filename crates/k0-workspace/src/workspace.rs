//! The workspace: project root, tree enumeration, and safe file operations.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ignore::WalkBuilder;
use k0_domain::{FileUri, LanguageId, WorkspaceId};
use parking_lot::Mutex;

use crate::error::WorkspaceError;
use crate::ignore::{is_heavy_dir, is_secret_path, is_vcs_dir, IgnorePolicy};

/// Tracks recent K0-initiated writes so the watcher can ignore its own echoes.
#[derive(Debug, Default)]
pub struct WriteRegistry {
    entries: Mutex<HashMap<PathBuf, Instant>>,
}

impl WriteRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record that K0 wrote `path`.
    pub fn mark(&self, path: impl Into<PathBuf>) {
        self.entries.lock().insert(path.into(), Instant::now());
    }

    /// Whether `path` was written by K0 within `window`.
    #[must_use]
    pub fn recently_written(&self, path: &Path, window: Duration) -> bool {
        let mut entries = self.entries.lock();
        entries.retain(|_, at| at.elapsed() < window);
        entries.contains_key(path)
    }
}

/// A single file or directory in the workspace tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceEntry {
    pub uri: FileUri,
    /// Path relative to the workspace root, using forward slashes.
    pub relative_path: String,
    pub name: String,
    pub is_dir: bool,
    pub language: Option<LanguageId>,
}

/// An opened project root.
#[derive(Debug)]
pub struct Workspace {
    id: WorkspaceId,
    root: FileUri,
    policy: IgnorePolicy,
    writes: Arc<WriteRegistry>,
}

impl Workspace {
    /// Open an existing directory as a workspace.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, WorkspaceError> {
        Self::open_with_id(WorkspaceId::new(), root)
    }

    /// Open a workspace with an explicit id (used when sessions are restored).
    pub fn open_with_id(
        id: WorkspaceId,
        root: impl AsRef<Path>,
    ) -> Result<Self, WorkspaceError> {
        let canonical = std::fs::canonicalize(root.as_ref())?;
        if !canonical.is_dir() {
            return Err(WorkspaceError::NotADirectory(
                canonical.display().to_string(),
            ));
        }
        Ok(Self {
            id,
            root: FileUri::new(canonical)?,
            policy: IgnorePolicy::default(),
            writes: Arc::new(WriteRegistry::new()),
        })
    }

    #[must_use]
    pub fn id(&self) -> WorkspaceId {
        self.id
    }

    #[must_use]
    pub fn root(&self) -> &FileUri {
        &self.root
    }

    #[must_use]
    pub fn policy(&self) -> &IgnorePolicy {
        &self.policy
    }

    pub fn set_policy(&mut self, policy: IgnorePolicy) {
        self.policy = policy;
    }

    #[must_use]
    pub fn writes(&self) -> Arc<WriteRegistry> {
        Arc::clone(&self.writes)
    }

    /// Full tree listing (includes secret files; used for the local explorer).
    pub fn entries(&self) -> Result<Vec<WorkspaceEntry>, WorkspaceError> {
        self.collect_entries(false)
    }

    /// Filtered listing for collaboration (excludes secrets and heavy caches).
    pub fn shareable_entries(&self) -> Result<Vec<WorkspaceEntry>, WorkspaceError> {
        self.collect_entries(true)
    }

    fn collect_entries(
        &self,
        exclude_sensitive: bool,
    ) -> Result<Vec<WorkspaceEntry>, WorkspaceError> {
        let root = self.root.to_path_buf();
        let filter_root = root.clone();
        let mut builder = WalkBuilder::new(&root);
        builder
            .hidden(!self.policy.include_hidden)
            .git_ignore(self.policy.respect_gitignore)
            .git_global(self.policy.respect_gitignore)
            .git_exclude(self.policy.respect_gitignore)
            .parents(false)
            .follow_links(false);
        builder.filter_entry(move |entry| {
            let path = entry.path();
            if path == filter_root.as_path() {
                return true;
            }
            let name = match path.file_name().and_then(|n| n.to_str()) {
                Some(name) => name,
                None => return true,
            };
            if is_vcs_dir(name) {
                return false;
            }
            if exclude_sensitive && (is_secret_path(path) || is_heavy_dir(name)) {
                return false;
            }
            true
        });

        let mut entries = Vec::new();
        for result in builder.build() {
            let entry = match result {
                Ok(entry) => entry,
                Err(err) => {
                    tracing::warn!(?err, "workspace walk error");
                    continue;
                }
            };
            let path = entry.path();
            if path == root.as_path() {
                continue;
            }
            let relative = match path.strip_prefix(root.as_path()) {
                Ok(rel) => rel,
                Err(_) => continue,
            };
            let relative_path = relative
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            let name = entry
                .file_name()
                .to_string_lossy()
                .into_owned();
            let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
            let uri = FileUri::new(path.to_path_buf())?;
            let language = (!is_dir).then(|| LanguageId::from_path(path));
            entries.push(WorkspaceEntry {
                uri,
                relative_path,
                name,
                is_dir,
                language,
            });
        }
        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
        });
        Ok(entries)
    }

    /// Resolve a root-relative path, rejecting traversal outside the root.
    pub fn resolve(&self, relative: impl AsRef<Path>) -> Result<FileUri, WorkspaceError> {
        Ok(FileUri::resolve_within(&self.root, relative.as_ref())?)
    }

    /// Resolve and reject symlink escapes for an existing path or its parent.
    pub fn resolve_checked(&self, relative: impl AsRef<Path>) -> Result<FileUri, WorkspaceError> {
        let uri = self.resolve(relative)?;
        self.ensure_no_escape(&uri)?;
        Ok(uri)
    }

    /// Verify `uri` is within the workspace root.
    pub fn ensure_within(&self, uri: &FileUri) -> Result<(), WorkspaceError> {
        if uri.is_within(&self.root) {
            Ok(())
        } else {
            Err(WorkspaceError::OutsideRoot(uri.to_string()))
        }
    }

    fn ensure_no_escape(&self, uri: &FileUri) -> Result<(), WorkspaceError> {
        let root = self.root.as_path();
        // Walk up to the deepest existing ancestor (including dangling
        // symlinks, detected via symlink_metadata) and verify that its
        // symlink-resolved location is still inside the workspace root. This
        // catches symlinked intermediate directories even when the leaf or its
        // immediate parent does not exist yet.
        let mut probe = uri.as_path().to_path_buf();
        loop {
            match std::fs::symlink_metadata(&probe) {
                Ok(_) => {
                    let canonical = std::fs::canonicalize(&probe)?;
                    if !canonical.starts_with(root) {
                        return Err(WorkspaceError::OutsideRoot(uri.to_string()));
                    }
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    match probe.parent() {
                        Some(parent) if parent != probe => probe = parent.to_path_buf(),
                        _ => break,
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    /// Root-relative path for a URI.
    #[must_use]
    pub fn relative_path(&self, uri: &FileUri) -> Option<String> {
        let rel = uri.as_path().strip_prefix(self.root.as_path()).ok()?;
        Some(
            rel.components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/"),
        )
    }

    /// Read a file as UTF-8 text.
    pub fn read_to_string(&self, uri: &FileUri) -> Result<String, WorkspaceError> {
        self.ensure_within(uri)?;
        self.ensure_no_escape(uri)?;
        Ok(std::fs::read_to_string(uri.as_path())?)
    }

    /// Read a root-relative file as UTF-8 text.
    pub fn read_relative(&self, relative: impl AsRef<Path>) -> Result<String, WorkspaceError> {
        let uri = self.resolve_checked(relative)?;
        self.read_to_string(&uri)
    }

    /// Atomically write file contents, preserving permissions where possible.
    pub fn write_atomic(&self, uri: &FileUri, content: &str) -> Result<(), WorkspaceError> {
        self.ensure_within(uri)?;
        self.ensure_no_escape(uri)?;
        let path = uri.as_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let existing_perms = std::fs::metadata(path).ok().map(|m| m.permissions());
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        tmp.write_all(content.as_bytes())?;
        tmp.as_file().sync_all()?;
        if let Some(perms) = existing_perms {
            let _ = tmp.as_file().set_permissions(perms);
        }
        self.writes.mark(path.to_path_buf());
        tmp.persist(path).map_err(|e| WorkspaceError::Io(e.error))?;
        Ok(())
    }

    /// Create a new file, failing if it already exists.
    pub fn create_file(
        &self,
        relative: impl AsRef<Path>,
        content: &str,
    ) -> Result<FileUri, WorkspaceError> {
        let uri = self.resolve_checked(relative)?;
        if let Some(parent) = uri.as_path().parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(uri.as_path())?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        self.writes.mark(uri.to_path_buf());
        Ok(uri)
    }

    /// Create a directory (and any missing parents).
    pub fn create_dir(&self, relative: impl AsRef<Path>) -> Result<FileUri, WorkspaceError> {
        let uri = self.resolve_checked(relative)?;
        std::fs::create_dir_all(uri.as_path())?;
        Ok(uri)
    }

    /// Delete a file or directory tree.
    pub fn delete(&self, relative: impl AsRef<Path>) -> Result<(), WorkspaceError> {
        let uri = self.resolve_checked(relative)?;
        let path = uri.as_path();
        if path == self.root.as_path() {
            return Err(WorkspaceError::Rejected(
                "refusing to delete the workspace root".to_owned(),
            ));
        }
        if path.is_dir() {
            std::fs::remove_dir_all(path)?;
        } else if path.exists() {
            std::fs::remove_file(path)?;
        } else {
            return Err(WorkspaceError::NotFound(uri.to_string()));
        }
        self.writes.mark(path.to_path_buf());
        Ok(())
    }

    /// Rename or move a path within the workspace.
    pub fn rename(
        &self,
        from: impl AsRef<Path>,
        to: impl AsRef<Path>,
    ) -> Result<FileUri, WorkspaceError> {
        let from_uri = self.resolve_checked(from)?;
        let to_uri = self.resolve_checked(to)?;
        if let Some(parent) = to_uri.as_path().parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(from_uri.as_path(), to_uri.as_path())?;
        self.writes.mark(from_uri.to_path_buf());
        self.writes.mark(to_uri.to_path_buf());
        Ok(to_uri)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_ws() -> (tempfile::TempDir, Workspace) {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::open(dir.path()).unwrap();
        (dir, ws)
    }

    #[test]
    fn enumerates_and_sorts_entries() {
        let (_dir, ws) = temp_ws();
        ws.create_dir("src").unwrap();
        ws.create_file("src/main.rs", "fn main() {}").unwrap();
        ws.create_file("README.md", "# hi").unwrap();

        let entries = ws.entries().unwrap();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["src", "main.rs", "README.md"]);
        let main = entries.iter().find(|e| e.name == "main.rs").unwrap();
        assert_eq!(main.language, Some(LanguageId::Rust));
        assert!(!main.is_dir);
    }

    #[test]
    fn atomic_write_roundtrip() {
        let (_dir, ws) = temp_ws();
        let uri = ws.create_file("a.txt", "one").unwrap();
        assert_eq!(ws.read_to_string(&uri).unwrap(), "one");
        ws.write_atomic(&uri, "two").unwrap();
        assert_eq!(ws.read_to_string(&uri).unwrap(), "two");
    }

    #[test]
    fn rejects_traversal() {
        let (_dir, ws) = temp_ws();
        assert!(ws.resolve_checked("../escape").is_err());
        assert!(ws.resolve_checked("ok/../../escape").is_err());
    }

    #[test]
    fn shareable_excludes_secrets() {
        let (_dir, ws) = temp_ws();
        let mut ws = ws;
        ws.set_policy(IgnorePolicy {
            include_hidden: true,
            ..IgnorePolicy::default()
        });
        ws.create_file(".env", "SECRET=1").unwrap();
        ws.create_file("main.rs", "").unwrap();
        let all = ws.entries().unwrap();
        let shared = ws.shareable_entries().unwrap();
        assert!(all.iter().any(|e| e.name == ".env"));
        assert!(!shared.iter().any(|e| e.name == ".env"));
        assert!(shared.iter().any(|e| e.name == "main.rs"));
    }

    #[test]
    fn rename_and_delete() {
        let (_dir, ws) = temp_ws();
        ws.create_file("old.txt", "x").unwrap();
        ws.rename("old.txt", "new.txt").unwrap();
        assert!(!ws.resolve("old.txt").unwrap().as_path().exists());
        assert!(ws.resolve("new.txt").unwrap().as_path().exists());
        ws.delete("new.txt").unwrap();
        assert!(!ws.resolve("new.txt").unwrap().as_path().exists());
    }

    #[test]
    fn write_registry_marks_recent_writes() {
        let registry = WriteRegistry::new();
        registry.mark("/tmp/x");
        assert!(registry.recently_written(Path::new("/tmp/x"), Duration::from_secs(1)));
        assert!(!registry.recently_written(Path::new("/tmp/y"), Duration::from_secs(1)));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_intermediate_directory_escape() {
        use std::os::unix::fs::symlink;

        let outside = tempfile::tempdir().unwrap();
        let (_dir, ws) = temp_ws();
        symlink(outside.path(), ws.root().as_path().join("escape")).unwrap();

        assert!(ws.resolve_checked("escape/new/deep/file.txt").is_err());
        assert!(ws.create_file("escape/new/deep/file.txt", "x").is_err());
        assert!(ws.delete("escape").is_err());
        let link = FileUri::new(ws.root().as_path().join("escape")).unwrap();
        assert!(ws.read_to_string(&link).is_err());
        assert!(!outside.path().join("new").exists());
    }
}
