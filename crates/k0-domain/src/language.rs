//! Language identity shared by the document, syntax, and LSP layers.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// A language recognized by K0's syntax and language-intelligence services.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguageId {
    Rust,
    C,
    Cpp,
    Python,
    JavaScript,
    TypeScript,
    Json,
    Toml,
    Markdown,
    Bash,
    Unknown,
}

impl LanguageId {
    /// Detect a language from a file path using its extension.
    #[must_use]
    pub fn from_path(path: &Path) -> Self {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        Self::from_extension(&ext)
    }

    /// Detect a language from a lowercase extension without the dot.
    #[must_use]
    pub fn from_extension(ext: &str) -> Self {
        match ext {
            "rs" => Self::Rust,
            "c" | "h" => Self::C,
            "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => Self::Cpp,
            "py" | "pyi" => Self::Python,
            "js" | "mjs" | "cjs" => Self::JavaScript,
            "ts" | "tsx" | "mts" | "cts" => Self::TypeScript,
            "json" | "jsonc" => Self::Json,
            "toml" => Self::Toml,
            "md" | "markdown" => Self::Markdown,
            "sh" | "bash" | "zsh" => Self::Bash,
            _ => Self::Unknown,
        }
    }

    /// Stable lowercase identifier used in configuration and diagnostics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::C => "c",
            Self::Cpp => "cpp",
            Self::Python => "python",
            Self::JavaScript => "javascript",
            Self::TypeScript => "typescript",
            Self::Json => "json",
            Self::Toml => "toml",
            Self::Markdown => "markdown",
            Self::Bash => "bash",
            Self::Unknown => "unknown",
        }
    }

    /// Human-readable display name.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::C => "C",
            Self::Cpp => "C++",
            Self::Python => "Python",
            Self::JavaScript => "JavaScript",
            Self::TypeScript => "TypeScript",
            Self::Json => "JSON",
            Self::Toml => "TOML",
            Self::Markdown => "Markdown",
            Self::Bash => "Shell",
            Self::Unknown => "Plain Text",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_by_extension() {
        assert_eq!(LanguageId::from_path(Path::new("a/b/main.rs")), LanguageId::Rust);
        assert_eq!(LanguageId::from_path(Path::new("x.py")), LanguageId::Python);
        assert_eq!(LanguageId::from_path(Path::new("x.hpp")), LanguageId::Cpp);
        assert_eq!(LanguageId::from_path(Path::new("x.tsx")), LanguageId::TypeScript);
        assert_eq!(LanguageId::from_path(Path::new("x.unknown")), LanguageId::Unknown);
    }
}
