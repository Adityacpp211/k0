//! Ignore policy and secret-file detection.

use std::path::Path;

/// Controls which files appear in a workspace listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnorePolicy {
    /// Honor `.gitignore`, global git excludes, and `.git/info/exclude`.
    pub respect_gitignore: bool,
    /// Include dotfiles and dotted directories.
    pub include_hidden: bool,
}

impl Default for IgnorePolicy {
    fn default() -> Self {
        Self {
            respect_gitignore: true,
            include_hidden: false,
        }
    }
}

/// Directories that are never walked, even when not covered by ignore rules.
#[must_use]
pub fn is_vcs_dir(name: &str) -> bool {
    matches!(name, ".git" | ".hg" | ".svn")
}

/// Heavy build/cache directories excluded from collaboration snapshots.
#[must_use]
pub fn is_heavy_dir(name: &str) -> bool {
    matches!(
        name,
        "target"
            | "node_modules"
            | "dist"
            | "build"
            | ".venv"
            | "venv"
            | "__pycache__"
            | ".next"
            | ".cache"
            | ".gradle"
            | ".idea"
    )
}

/// Whether a path looks like a secret or credential that must never be shared
/// automatically.
#[must_use]
pub fn is_secret_path(path: &Path) -> bool {
    let file_name = match path.file_name().and_then(|n| n.to_str()) {
        Some(name) => name,
        None => return false,
    };
    let lower = file_name.to_ascii_lowercase();

    if lower == ".env" || lower.starts_with(".env.") {
        return true;
    }
    if matches!(
        lower.as_str(),
        ".netrc" | "credentials" | "credentials.json" | "id_rsa" | "id_ed25519" | "id_ecdsa"
    ) {
        return true;
    }
    let secret_extensions = [
        "pem", "key", "pfx", "p12", "jks", "keystore", "secret", "secrets",
    ];
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if secret_extensions.contains(&ext.to_ascii_lowercase().as_str()) {
            return true;
        }
    }
    lower.ends_with(".pem") || lower.ends_with(".key")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_secret_files() {
        assert!(is_secret_path(Path::new("/p/.env")));
        assert!(is_secret_path(Path::new("/p/.env.local")));
        assert!(is_secret_path(Path::new("/p/server.pem")));
        assert!(is_secret_path(Path::new("/p/id_rsa")));
        assert!(!is_secret_path(Path::new("/p/src/main.rs")));
        assert!(!is_secret_path(Path::new("/p/README.md")));
    }

    #[test]
    fn classifies_directories() {
        assert!(is_vcs_dir(".git"));
        assert!(is_heavy_dir("node_modules"));
        assert!(is_heavy_dir("target"));
        assert!(!is_heavy_dir("src"));
    }
}
