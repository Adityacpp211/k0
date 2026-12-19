//! File identity and path-safety helpers.
//!
//! `FileUri` wraps a normalized absolute path. Path canonicalization and
//! workspace-escape checks are centralized here so that local file operations
//! and remote file operations share one validated path model.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::DomainError;

/// A normalized absolute path identifying a file or directory.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FileUri(String);

impl FileUri {
    /// Create a file URI from a path, normalizing `.`/`..` lexically.
    ///
    /// This does not touch the filesystem; call [`FileUri::canonicalize`] when a
    /// symlink-resolved path is required.
    pub fn new(path: impl Into<PathBuf>) -> Result<Self, DomainError> {
        let path = path.into();
        let normalized = normalize_path(&path);
        if !normalized.is_absolute() {
            return Err(DomainError::InvalidPath(format!(
                "path must be absolute: {}",
                normalized.display()
            )));
        }
        let as_str = normalized
            .to_str()
            .ok_or_else(|| DomainError::InvalidPath("path is not valid UTF-8".to_owned()))?;
        Ok(Self(as_str.to_owned()))
    }

    /// Resolve symlinks and `.`/`..` against the real filesystem.
    pub fn canonicalize(path: impl AsRef<Path>) -> Result<Self, DomainError> {
        let canonical = std::fs::canonicalize(path.as_ref())?;
        Self::new(canonical)
    }

    /// Borrow the path.
    #[must_use]
    pub fn as_path(&self) -> &Path {
        Path::new(&self.0)
    }

    /// Clone into an owned `PathBuf`.
    #[must_use]
    pub fn to_path_buf(&self) -> PathBuf {
        PathBuf::from(&self.0)
    }

    /// The final path component, if any.
    #[must_use]
    pub fn file_name(&self) -> Option<&str> {
        self.as_path().file_name().and_then(|n| n.to_str())
    }

    /// The textual representation.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Verify that this path stays inside `root` after lexical normalization.
    ///
    /// Returns the path relative to `root` when it is contained.
    pub fn relative_to(&self, root: &FileUri) -> Result<PathBuf, DomainError> {
        let root_path = root.as_path();
        let self_path = self.as_path();
        if !self_path.starts_with(root_path) {
            return Err(DomainError::PathEscapesRoot {
                path: self_path.to_path_buf(),
                root: root_path.to_path_buf(),
            });
        }
        self_path
            .strip_prefix(root_path)
            .map(Path::to_path_buf)
            .map_err(|_| DomainError::PathEscapesRoot {
                path: self_path.to_path_buf(),
                root: root_path.to_path_buf(),
            })
    }

    /// Whether this path is contained in `root`.
    #[must_use]
    pub fn is_within(&self, root: &FileUri) -> bool {
        self.as_path().starts_with(root.as_path())
    }

    /// Join a relative path, then re-normalize and require containment in `root`.
    pub fn resolve_within(root: &FileUri, relative: impl AsRef<Path>) -> Result<Self, DomainError> {
        let relative = relative.as_ref();
        if relative.is_absolute() {
            return Err(DomainError::InvalidPath(
                "remote file operations must use relative paths".to_owned(),
            ));
        }
        let joined = normalize_path(&root.as_path().join(relative));
        let uri = Self::new(joined)?;
        uri.relative_to(root)?;
        Ok(uri)
    }
}

impl std::fmt::Display for FileUri {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::str::FromStr for FileUri {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(PathBuf::from(s))
    }
}

/// Lexically normalize a path by resolving `.` and `..` without filesystem I/O.
#[must_use]
pub fn normalize_path(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                // Pop a normal component if possible, otherwise preserve the parent.
                match result.components().next_back() {
                    Some(Component::Normal(_)) => {
                        result.pop();
                    }
                    Some(Component::RootDir) | Some(Component::Prefix(_)) => {
                        // Cannot escape the root; ignore.
                    }
                    _ => result.push(".."),
                }
            }
            other => result.push(other.as_os_str()),
        }
    }
    if result.as_os_str().is_empty() {
        result.push(".");
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_dot_and_dotdot() {
        let normalized = normalize_path(Path::new("/a/b/../c/./d"));
        assert_eq!(normalized, PathBuf::from("/a/c/d"));
    }

    #[test]
    fn rejects_relative_uris() {
        assert!(FileUri::new("relative/path").is_err());
    }

    fn test_root() -> FileUri {
        FileUri::new(std::env::temp_dir().join("k0-uri-test-root")).unwrap()
    }

    #[test]
    fn relative_to_root() {
        let root = test_root();
        let file = FileUri::new(root.as_path().join("src").join("main.rs")).unwrap();
        assert_eq!(
            file.relative_to(&root).unwrap(),
            PathBuf::from("src").join("main.rs")
        );
        assert!(file.is_within(&root));
    }

    #[test]
    fn rejects_escape_via_dotdot() {
        let root = test_root();
        let escaped = FileUri::resolve_within(&root, "../../etc/passwd");
        assert!(escaped.is_err());
    }

    #[test]
    fn rejects_absolute_remote_path() {
        let root = test_root();
        let absolute = root.as_path().join("outside.txt");
        assert!(FileUri::resolve_within(&root, absolute).is_err());
    }
}
