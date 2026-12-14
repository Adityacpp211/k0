//! Language services for K0: Tree-sitter syntax highlighting and LSP clients.

pub mod error;
pub mod framing;
pub mod lsp;
pub mod syntax;

pub use error::LspError;
pub use framing::{decode_message, encode_message};
pub use lsp::{LspClient, LspManager, LspServerConfig};
pub use syntax::{highlight, HighlightKind, HighlightSpan};
