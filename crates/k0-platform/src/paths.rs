//! Application directory resolution and creation.

use std::path::{Path, PathBuf};

use crate::error::PlatformError;

/// Standard per-user directories used by K0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl AppPaths {
    /// Resolve OS-appropriate directories, falling back to the current working
    /// directory when a platform does not expose a known location.
    ///
    /// Returns an error only if no base directory at all can be determined.
    pub fn discover() -> Result<Self, PlatformError> {
        let config_dir = dirs::config_dir()
            .or_else(dirs::home_dir)
            .ok_or(PlatformError::NoHomeDirectory)?
            .join("K0");
        let data_dir = dirs::data_dir()
            .or_else(dirs::home_dir)
            .ok_or(PlatformError::NoHomeDirectory)?
            .join("K0");
        let cache_dir = dirs::cache_dir()
            .or_else(dirs::home_dir)
            .ok_or(PlatformError::NoHomeDirectory)?
            .join("K0");
        Ok(Self {
            config_dir,
            data_dir,
            cache_dir,
        })
    }

    /// Build paths rooted at an explicit base directory (useful for tests and
    /// portable installs).
    #[must_use]
    pub fn with_root(base: impl AsRef<Path>) -> Self {
        let base = base.as_ref();
        Self {
            config_dir: base.join("config"),
            data_dir: base.join("data"),
            cache_dir: base.join("cache"),
        }
    }

    /// Create all application directories if they do not exist.
    pub fn ensure(&self) -> Result<(), PlatformError> {
        for dir in [&self.config_dir, &self.data_dir, &self.cache_dir] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }

    /// Path to the SQLite metadata database.
    #[must_use]
    pub fn database_path(&self) -> PathBuf {
        self.data_dir.join("k0.sqlite3")
    }

    /// Path to the themes directory.
    #[must_use]
    pub fn themes_dir(&self) -> PathBuf {
        self.config_dir.join("themes")
    }

    /// Path to the crash-recovery directory for unsaved buffers.
    #[must_use]
    pub fn recovery_dir(&self) -> PathBuf {
        self.data_dir.join("recovery")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_root_builds_children() {
        let paths = AppPaths::with_root("/tmp/k0");
        assert!(paths.config_dir.ends_with("config"));
        assert!(paths.data_dir.ends_with("data"));
        assert!(paths.database_path().ends_with("k0.sqlite3"));
    }

    #[test]
    fn discover_returns_paths() {
        // Should not panic on a normal desktop environment.
        let paths = AppPaths::discover();
        assert!(paths.is_ok());
    }
}
