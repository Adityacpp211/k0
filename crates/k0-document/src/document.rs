//! The canonical, per-file document model.
//!
//! There is exactly one `Document` per open file in a workspace. UI views,
//! syntax, LSP, save, and collaboration all observe the same edit stream.

use k0_domain::{
    DocumentId, EditOrigin, FileUri, LanguageId, Selection, TextEdit, TextRange,
};

use crate::buffer::{LineEnding, RopeBuffer};
use crate::error::DocumentError;
use crate::history::{transform_offset, UndoEntry, UndoManager};

/// Maximum number of undo steps retained per document.
const DEFAULT_UNDO_LIMIT: usize = 10_000;

/// A point-in-time view of a document, suitable for rendering and for bridging
/// to LSP/save/collaboration.
#[derive(Debug, Clone)]
pub struct DocumentSnapshot {
    pub id: DocumentId,
    pub uri: FileUri,
    pub version: u64,
    pub saved_version: u64,
    pub is_dirty: bool,
    pub text: String,
    pub language: LanguageId,
    pub line_ending: LineEnding,
    pub selections: Vec<Selection>,
    pub primary_selection: Selection,
    pub char_len: usize,
    pub line_count: usize,
}

/// Lightweight metadata about a document, without its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentSummary {
    pub id: DocumentId,
    pub uri: FileUri,
    pub version: u64,
    pub is_dirty: bool,
    pub language: LanguageId,
}

/// The result of applying an edit.
#[derive(Debug, Clone)]
pub struct AppliedEdit {
    pub document: DocumentId,
    pub edit: TextEdit,
    pub version: u64,
    pub char_len: usize,
}

/// A single canonical document.
#[derive(Debug)]
pub struct Document {
    id: DocumentId,
    uri: FileUri,
    buffer: RopeBuffer,
    language: LanguageId,
    line_ending: LineEnding,
    version: u64,
    saved_version: u64,
    selections: Vec<Selection>,
    undo: UndoManager,
}

impl Document {
    /// Create a document from already-loaded text.
    #[must_use]
    pub fn open(id: DocumentId, uri: FileUri, text: impl Into<String>) -> Self {
        let text = text.into();
        let language = LanguageId::from_path(uri.as_path());
        let line_ending = LineEnding::detect(&text);
        Self {
            id,
            uri,
            buffer: RopeBuffer::from_text(&text),
            language,
            line_ending,
            version: 0,
            saved_version: 0,
            selections: vec![Selection::caret(0)],
            undo: UndoManager::new(DEFAULT_UNDO_LIMIT),
        }
    }

    #[must_use]
    pub fn id(&self) -> DocumentId {
        self.id
    }

    #[must_use]
    pub fn uri(&self) -> &FileUri {
        &self.uri
    }

    #[must_use]
    pub fn language(&self) -> LanguageId {
        self.language
    }

    pub fn set_language(&mut self, language: LanguageId) {
        self.language = language;
    }

    #[must_use]
    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    pub fn set_line_ending(&mut self, line_ending: LineEnding) {
        if line_ending != self.line_ending {
            self.line_ending = line_ending;
            self.version += 1;
        }
    }

    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }

    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.version != self.saved_version
    }

    #[must_use]
    pub fn char_len(&self) -> usize {
        self.buffer.len_chars()
    }

    #[must_use]
    pub fn text(&self) -> String {
        self.buffer.to_string()
    }

    #[must_use]
    pub fn slice(&self, range: TextRange) -> String {
        self.buffer.slice(range)
    }

    #[must_use]
    pub fn selections(&self) -> &[Selection] {
        &self.selections
    }

    #[must_use]
    pub fn primary_selection(&self) -> Selection {
        self.selections
            .get(0)
            .copied()
            .unwrap_or_else(|| Selection::caret(0))
    }

    /// Replace the full selection set, clamping offsets to the document length.
    pub fn set_selections(&mut self, selections: Vec<Selection>) {
        let len = self.buffer.len_chars();
        let mut selections: Vec<Selection> = selections
            .into_iter()
            .map(|s| s.clamp(len))
            .collect();
        if selections.is_empty() {
            selections.push(Selection::caret(0));
        }
        self.selections = selections;
    }

    /// Convert an LSP-style UTF-16 position into a char offset.
    #[must_use]
    pub fn utf16_position_to_char(&self, line: usize, character: usize) -> usize {
        self.buffer.utf16_position_to_char(line, character)
    }

    /// Convert a char offset into an LSP-style line and UTF-16 column.
    #[must_use]
    pub fn char_to_utf16_position(&self, char_idx: usize) -> (usize, usize) {
        self.buffer.char_to_utf16_position(char_idx)
    }

    /// Convert a char offset into a zero-based line and char column.
    #[must_use]
    pub fn char_to_line_col(&self, char_idx: usize) -> (usize, usize) {
        self.buffer.char_to_line_col(char_idx)
    }

    /// Number of logical lines (a trailing newline yields a final empty line).
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.buffer.len_lines()
    }

    /// Convert a line and char column into a char offset, clamped to line content.
    #[must_use]
    pub fn line_col_to_char(&self, line: usize, col: usize) -> usize {
        self.buffer.line_col_to_char(line, col)
    }

    /// Apply a typed edit to the document.
    pub fn apply_edit(&mut self, edit: TextEdit) -> Result<AppliedEdit, DocumentError> {
        let len = self.buffer.len_chars();
        let range = edit.range.clamp(len);
        let removed = self.buffer.slice(range);
        let inserted_len = edit.inserted_text.chars().count();

        let forward = TextEdit {
            range,
            inserted_text: edit.inserted_text.clone(),
            origin: edit.origin,
        };
        let inverse = TextEdit {
            range: TextRange::new(range.start, range.start + inserted_len),
            inserted_text: removed,
            origin: EditOrigin::UndoRedo,
        };

        let undoable = edit.origin.is_locally_undoable();
        self.raw_apply(&forward)?;

        if undoable {
            self.undo.record(UndoEntry { forward, inverse });
        } else if matches!(edit.origin, EditOrigin::RemotePeer | EditOrigin::ExternalFileChange) {
            // Remote/external edits must never be silently folded into local
            // undo history; the transform in `raw_apply` keeps ranges valid.
        }

        let version = self.version;
        Ok(AppliedEdit {
            document: self.id,
            edit,
            version,
            char_len: self.buffer.len_chars(),
        })
    }

    /// Undo the last local edit. Returns the applied inverse edit.
    pub fn undo(&mut self) -> Result<Option<AppliedEdit>, DocumentError> {
        let Some(entry) = self.undo.pop_undo() else {
            return Ok(None);
        };
        let applied_edit = entry.inverse.clone();
        self.raw_apply(&entry.inverse)?;
        self.undo.push_redo(entry);
        Ok(Some(AppliedEdit {
            document: self.id,
            edit: applied_edit,
            version: self.version,
            char_len: self.buffer.len_chars(),
        }))
    }

    /// Redo the last undone edit. Returns the applied forward edit.
    pub fn redo(&mut self) -> Result<Option<AppliedEdit>, DocumentError> {
        let Some(entry) = self.undo.pop_redo() else {
            return Ok(None);
        };
        let applied_edit = entry.forward.clone();
        self.raw_apply(&entry.forward)?;
        self.undo.push_undo(entry);
        Ok(Some(AppliedEdit {
            document: self.id,
            edit: applied_edit,
            version: self.version,
            char_len: self.buffer.len_chars(),
        }))
    }

    /// Record that the current contents were written to disk.
    pub fn mark_saved(&mut self) {
        self.saved_version = self.version;
    }

    #[must_use]
    pub fn snapshot(&self) -> DocumentSnapshot {
        DocumentSnapshot {
            id: self.id,
            uri: self.uri.clone(),
            version: self.version,
            saved_version: self.saved_version,
            is_dirty: self.is_dirty(),
            text: self.buffer.to_string(),
            language: self.language,
            line_ending: self.line_ending,
            selections: self.selections.clone(),
            primary_selection: self.primary_selection(),
            char_len: self.buffer.len_chars(),
            line_count: self.buffer.len_lines(),
        }
    }

    #[must_use]
    pub fn summary(&self) -> DocumentSummary {
        DocumentSummary {
            id: self.id,
            uri: self.uri.clone(),
            version: self.version,
            is_dirty: self.is_dirty(),
            language: self.language,
        }
    }

    /// The core mutation primitive: applies text, transforms view state and
    /// stored history ranges, and bumps the version.
    fn raw_apply(&mut self, edit: &TextEdit) -> Result<(), DocumentError> {
        let len = self.buffer.len_chars();
        let range = edit.range.clamp(len);
        let inserted_len = edit.inserted_text.chars().count();
        let delta = inserted_len as isize - range.len() as isize;

        self.buffer.replace(range, &edit.inserted_text)?;

        let new_len = self.buffer.len_chars();
        for selection in &mut self.selections {
            selection.anchor = transform_offset(selection.anchor, range, delta).min(new_len);
            selection.head = transform_offset(selection.head, range, delta).min(new_len);
        }

        self.undo.transform(range, delta);
        self.version += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> Document {
        let uri = FileUri::new(std::env::temp_dir().join("k0-test.rs")).unwrap();
        Document::open(DocumentId::new(), uri, text)
    }

    #[test]
    fn insert_advances_version_and_dirties() {
        let mut d = doc("hello");
        assert!(!d.is_dirty());
        d.apply_edit(TextEdit::insert(5, " world", EditOrigin::LocalUser))
            .unwrap();
        assert_eq!(d.text(), "hello world");
        assert_eq!(d.version(), 1);
        assert!(d.is_dirty());
        assert_eq!(d.language(), LanguageId::Rust);
    }

    #[test]
    fn undo_redo_restores_text() {
        let mut d = doc("abc");
        d.apply_edit(TextEdit::insert(3, "def", EditOrigin::LocalUser))
            .unwrap();
        assert_eq!(d.text(), "abcdef");
        let undone = d.undo().unwrap().unwrap();
        assert_eq!(undone.edit.inserted_text, "");
        assert_eq!(d.text(), "abc");
        d.redo().unwrap().unwrap();
        assert_eq!(d.text(), "abcdef");
    }

    #[test]
    fn replace_range() {
        let mut d = doc("hello world");
        d.apply_edit(TextEdit::new(
            TextRange::new(0, 5),
            "goodbye",
            EditOrigin::LocalUser,
        ))
        .unwrap();
        assert_eq!(d.text(), "goodbye world");
    }

    #[test]
    fn remote_edits_are_not_undoable() {
        let mut d = doc("abc");
        d.apply_edit(TextEdit::insert(3, "x", EditOrigin::RemotePeer))
            .unwrap();
        assert!(d.undo().unwrap().is_none());
    }

    #[test]
    fn undo_after_remote_edit_only_reverts_local() {
        let mut d = doc("abc");
        d.apply_edit(TextEdit::insert(0, "X", EditOrigin::LocalUser))
            .unwrap();
        // Remote inserts at the very end; local undo should remove only "X".
        d.apply_edit(TextEdit::insert(4, "Y", EditOrigin::RemotePeer))
            .unwrap();
        assert_eq!(d.text(), "XabcY");
        d.undo().unwrap().unwrap();
        assert_eq!(d.text(), "abcY");
    }

    #[test]
    fn caret_advances_on_typing() {
        let mut d = doc("");
        d.set_selections(vec![Selection::caret(0)]);
        d.apply_edit(TextEdit::insert(0, "hi", EditOrigin::LocalUser))
            .unwrap();
        assert_eq!(d.primary_selection(), Selection::caret(2));
    }

    #[test]
    fn snapshot_carries_offsets() {
        let mut d = doc("aé😀");
        d.set_selections(vec![Selection::caret(3)]);
        let snap = d.snapshot();
        assert_eq!(snap.char_len, 3);
        assert_eq!(snap.primary_selection, Selection::caret(3));
        let (line, col) = d.char_to_utf16_position(3);
        assert_eq!((line, col), (0, 4));
    }
}
