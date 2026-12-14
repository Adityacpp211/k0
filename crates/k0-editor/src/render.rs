//! UI-agnostic visible-line extraction.
//!
//! Syntax spans computed by `k0-language` are absolute char ranges; the UI
//! overlays them on these lines.

use k0_document::Document;
use k0_domain::TextRange;

use crate::viewport::Viewport;

/// One rendered line with its absolute char range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleLine {
    pub index: usize,
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// Extract the lines currently inside `viewport`.
#[must_use]
pub fn visible_lines(document: &Document, viewport: &Viewport) -> Vec<VisibleLine> {
    let total = document.line_count();
    viewport
        .visible_range(total)
        .map(|line| {
            let start = document.line_col_to_char(line, 0);
            let end = document.line_col_to_char(line, usize::MAX);
            VisibleLine {
                index: line,
                start,
                end,
                text: document.slice(TextRange::new(start, end)),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use k0_domain::{DocumentId, FileUri};

    fn document(text: &str) -> Document {
        let uri = FileUri::new(std::env::temp_dir().join("k0-editor-render.rs")).unwrap();
        Document::open(DocumentId::new(), uri, text)
    }

    #[test]
    fn extracts_only_the_visible_window() {
        let doc = document("a\nbb\nccc\ndddd\neeeee");
        let mut viewport = Viewport::new(2);
        viewport.set_top_line(1);
        let lines = visible_lines(&doc, &viewport);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].index, 1);
        assert_eq!(lines[0].text, "bb");
        assert_eq!(lines[1].text, "ccc");
        assert_eq!(lines[1].start, 5);
    }
}
