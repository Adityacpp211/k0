//! Input-to-edit translation and cursor movement.
//!
//! The editor never owns text: it translates input into typed [`TextEdit`]s and
//! applies them to the canonical [`Document`]. After every mutation the caret is
//! placed explicitly, since document-level offset transforms only guarantee
//! range validity, not editor caret semantics.

use k0_document::Document;
use k0_domain::{DocumentId, EditOrigin, Selection, TextEdit, TextRange};

use crate::error::EditorError;
use crate::viewport::Viewport;

/// High-level input events produced by the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputEvent {
    InsertChar(char),
    InsertText(String),
    Newline,
    Tab,
    Backspace,
    Delete,
    MoveLeft { select: bool },
    MoveRight { select: bool },
    MoveWordLeft { select: bool },
    MoveWordRight { select: bool },
    MoveUp { select: bool },
    MoveDown { select: bool },
    MoveLineStart { select: bool },
    MoveLineEnd { select: bool },
    MoveDocStart { select: bool },
    MoveDocEnd { select: bool },
    SelectAll,
    Undo,
    Redo,
}

/// The effect of handling one input event.
#[derive(Debug, Clone)]
pub struct EditorResult {
    pub text_changed: bool,
    pub selection_changed: bool,
    pub version: u64,
    /// The forward edit, when text changed.
    pub edit: Option<TextEdit>,
}

impl EditorResult {
    fn unchanged(version: u64) -> Self {
        Self {
            text_changed: false,
            selection_changed: false,
            version,
            edit: None,
        }
    }

    fn selection(version: u64) -> Self {
        Self {
            text_changed: false,
            selection_changed: true,
            version,
            edit: None,
        }
    }

    #[must_use]
    pub fn has_changes(&self) -> bool {
        self.text_changed || self.selection_changed
    }
}

/// A single editor view bound to one document.
pub struct Editor {
    document_id: DocumentId,
    viewport: Viewport,
    desired_column: Option<usize>,
    tab_width: usize,
    auto_indent: bool,
}

impl Editor {
    #[must_use]
    pub fn new(document_id: DocumentId) -> Self {
        Self {
            document_id,
            viewport: Viewport::default(),
            desired_column: None,
            tab_width: 4,
            auto_indent: true,
        }
    }

    #[must_use]
    pub fn document_id(&self) -> DocumentId {
        self.document_id
    }

    #[must_use]
    pub fn viewport(&self) -> &Viewport {
        &self.viewport
    }

    pub fn viewport_mut(&mut self) -> &mut Viewport {
        &mut self.viewport
    }

    pub fn set_tab_width(&mut self, tab_width: usize) {
        self.tab_width = tab_width.max(1);
    }

    pub fn set_auto_indent(&mut self, auto_indent: bool) {
        self.auto_indent = auto_indent;
    }

    #[must_use]
    pub fn selected_text(&self, document: &Document) -> String {
        document.slice(document.primary_selection().range())
    }

    /// Apply one input event.
    pub fn handle(
        &mut self,
        document: &mut Document,
        event: InputEvent,
    ) -> Result<EditorResult, EditorError> {
        if document.id() != self.document_id {
            return Err(EditorError::DocumentMismatch);
        }
        match event {
            InputEvent::InsertChar(c) => self.insert_text(document, c.to_string()),
            InputEvent::InsertText(text) => self.insert_text(document, normalize_newlines(&text)),
            InputEvent::Newline => self.newline(document),
            InputEvent::Tab => self.tab(document),
            InputEvent::Backspace => self.backspace(document),
            InputEvent::Delete => self.delete_forward(document),
            InputEvent::MoveLeft { select } => self.move_left(document, select),
            InputEvent::MoveRight { select } => self.move_right(document, select),
            InputEvent::MoveWordLeft { select } => self.move_word_left(document, select),
            InputEvent::MoveWordRight { select } => self.move_word_right(document, select),
            InputEvent::MoveUp { select } => self.move_vertical(document, -1, select),
            InputEvent::MoveDown { select } => self.move_vertical(document, 1, select),
            InputEvent::MoveLineStart { select } => self.move_line_start(document, select),
            InputEvent::MoveLineEnd { select } => self.move_line_end(document, select),
            InputEvent::MoveDocStart { select } => {
                self.set_head(document, 0, select, false)
            }
            InputEvent::MoveDocEnd { select } => {
                let end = document.char_len();
                self.set_head(document, end, select, false)
            }
            InputEvent::SelectAll => {
                let len = document.char_len();
                document.set_selections(vec![Selection::new(0, len)]);
                self.desired_column = None;
                Ok(EditorResult::selection(document.version()))
            }
            InputEvent::Undo => self.history(document, true),
            InputEvent::Redo => self.history(document, false),
        }
    }

    /// Delete the current selection (used by cut and menu commands).
    pub fn delete_selection(
        &mut self,
        document: &mut Document,
    ) -> Result<EditorResult, EditorError> {
        if document.id() != self.document_id {
            return Err(EditorError::DocumentMismatch);
        }
        let selection = document.primary_selection();
        if selection.is_caret() {
            return Ok(EditorResult::unchanged(document.version()));
        }
        self.delete_range(document, selection.range())
    }

    fn insert_text(
        &mut self,
        document: &mut Document,
        text: String,
    ) -> Result<EditorResult, EditorError> {
        if text.is_empty() {
            return Ok(EditorResult::unchanged(document.version()));
        }
        let selection = document.primary_selection();
        let range = selection.range();
        let inserted = text.chars().count();
        let caret = range.start + inserted;
        let edit = TextEdit::new(range, text, EditOrigin::LocalUser);
        self.apply_edit(document, edit, caret)
    }

    fn newline(&mut self, document: &mut Document) -> Result<EditorResult, EditorError> {
        let indent = if self.auto_indent {
            let selection = document.primary_selection();
            let line = document.char_to_line_col(selection.start()).0;
            let start = document.line_col_to_char(line, 0);
            let end = document.line_col_to_char(line, usize::MAX);
            let text = document.slice(TextRange::new(start, end));
            text.chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect::<String>()
        } else {
            String::new()
        };
        self.insert_text(document, format!("\n{indent}"))
    }

    fn tab(&mut self, document: &mut Document) -> Result<EditorResult, EditorError> {
        let selection = document.primary_selection();
        let caret = selection.head;
        let (_, column) = document.char_to_line_col(caret);
        let spaces = self.tab_width - (column % self.tab_width);
        self.insert_text(document, " ".repeat(spaces))
    }

    fn backspace(&mut self, document: &mut Document) -> Result<EditorResult, EditorError> {
        let selection = document.primary_selection();
        if !selection.is_caret() {
            return self.delete_range(document, selection.range());
        }
        if selection.head == 0 {
            return Ok(EditorResult::unchanged(document.version()));
        }
        self.delete_range(document, TextRange::new(selection.head - 1, selection.head))
    }

    fn delete_forward(&mut self, document: &mut Document) -> Result<EditorResult, EditorError> {
        let selection = document.primary_selection();
        if !selection.is_caret() {
            return self.delete_range(document, selection.range());
        }
        if selection.head >= document.char_len() {
            return Ok(EditorResult::unchanged(document.version()));
        }
        self.delete_range(document, TextRange::new(selection.head, selection.head + 1))
    }

    fn delete_range(
        &mut self,
        document: &mut Document,
        range: TextRange,
    ) -> Result<EditorResult, EditorError> {
        if range.is_empty() {
            return Ok(EditorResult::unchanged(document.version()));
        }
        let caret = range.start;
        let edit = TextEdit::delete(range, EditOrigin::LocalUser);
        self.apply_edit(document, edit, caret)
    }

    fn move_left(&mut self, document: &mut Document, select: bool) -> Result<EditorResult, EditorError> {
        let selection = document.primary_selection();
        if select {
            let head = selection.head.saturating_sub(1);
            self.set_head(document, head, true, false)
        } else if !selection.is_caret() {
            let target = selection.start();
            self.set_caret(document, target)
        } else {
            let target = selection.head.saturating_sub(1);
            self.set_caret(document, target)
        }
    }

    fn move_right(&mut self, document: &mut Document, select: bool) -> Result<EditorResult, EditorError> {
        let selection = document.primary_selection();
        let len = document.char_len();
        if select {
            let head = (selection.head + 1).min(len);
            self.set_head(document, head, true, false)
        } else if !selection.is_caret() {
            let target = selection.end();
            self.set_caret(document, target)
        } else {
            let target = (selection.head + 1).min(len);
            self.set_caret(document, target)
        }
    }

    fn move_word_left(
        &mut self,
        document: &mut Document,
        select: bool,
    ) -> Result<EditorResult, EditorError> {
        let chars: Vec<char> = document.text().chars().collect();
        let head = word_left(&chars, document.primary_selection().head);
        self.set_head(document, head, select, false)
    }

    fn move_word_right(
        &mut self,
        document: &mut Document,
        select: bool,
    ) -> Result<EditorResult, EditorError> {
        let chars: Vec<char> = document.text().chars().collect();
        let head = word_right(&chars, document.primary_selection().head);
        self.set_head(document, head, select, false)
    }

    fn move_vertical(
        &mut self,
        document: &mut Document,
        direction: isize,
        select: bool,
    ) -> Result<EditorResult, EditorError> {
        let selection = document.primary_selection();
        let (line, column) = document.char_to_line_col(selection.head);
        let desired = self.desired_column.unwrap_or(column);
        let last_line = document.line_count().saturating_sub(1);
        let target_line = if direction < 0 {
            line.saturating_sub(1)
        } else {
            (line + 1).min(last_line)
        };
        if target_line == line {
            return Ok(EditorResult::unchanged(document.version()));
        }
        self.desired_column = Some(desired);
        let target = document.line_col_to_char(target_line, desired);
        self.set_head(document, target, select, true)
    }

    fn move_line_start(
        &mut self,
        document: &mut Document,
        select: bool,
    ) -> Result<EditorResult, EditorError> {
        let (line, _) = document.char_to_line_col(document.primary_selection().head);
        let target = document.line_col_to_char(line, 0);
        self.set_head(document, target, select, false)
    }

    fn move_line_end(
        &mut self,
        document: &mut Document,
        select: bool,
    ) -> Result<EditorResult, EditorError> {
        let (line, _) = document.char_to_line_col(document.primary_selection().head);
        let target = document.line_col_to_char(line, usize::MAX);
        self.set_head(document, target, select, false)
    }

    fn history(
        &mut self,
        document: &mut Document,
        undo: bool,
    ) -> Result<EditorResult, EditorError> {
        let applied = if undo {
            document.undo()?
        } else {
            document.redo()?
        };
        let Some(applied) = applied else {
            return Ok(EditorResult::unchanged(document.version()));
        };
        self.desired_column = None;
        let head = document.primary_selection().head;
        let line = document.char_to_line_col(head).0;
        self.viewport.ensure_line_visible(line, document.line_count());
        Ok(EditorResult {
            text_changed: true,
            selection_changed: true,
            version: applied.version,
            edit: Some(applied.edit),
        })
    }

    fn apply_edit(
        &mut self,
        document: &mut Document,
        edit: TextEdit,
        caret: usize,
    ) -> Result<EditorResult, EditorError> {
        let applied = document.apply_edit(edit)?;
        let caret = caret.min(document.char_len());
        document.set_selections(vec![Selection::caret(caret)]);
        self.desired_column = None;
        let line = document.char_to_line_col(caret).0;
        self.viewport.ensure_line_visible(line, document.line_count());
        Ok(EditorResult {
            text_changed: true,
            selection_changed: true,
            version: applied.version,
            edit: Some(applied.edit),
        })
    }

    fn set_caret(
        &mut self,
        document: &mut Document,
        caret: usize,
    ) -> Result<EditorResult, EditorError> {
        let caret = caret.min(document.char_len());
        document.set_selections(vec![Selection::caret(caret)]);
        self.desired_column = None;
        let line = document.char_to_line_col(caret).0;
        self.viewport.ensure_line_visible(line, document.line_count());
        Ok(EditorResult::selection(document.version()))
    }

    fn set_head(
        &mut self,
        document: &mut Document,
        head: usize,
        select: bool,
        preserve_desired: bool,
    ) -> Result<EditorResult, EditorError> {
        let head = head.min(document.char_len());
        let anchor = document.primary_selection().anchor;
        let selection = if select {
            Selection::new(anchor, head)
        } else {
            Selection::caret(head)
        };
        document.set_selections(vec![selection]);
        if !preserve_desired {
            self.desired_column = None;
        }
        let line = document.char_to_line_col(head).0;
        self.viewport.ensure_line_visible(line, document.line_count());
        Ok(EditorResult::selection(document.version()))
    }
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_left(chars: &[char], offset: usize) -> usize {
    let mut index = offset.min(chars.len());
    while index > 0 && !is_word(chars[index - 1]) {
        index -= 1;
    }
    while index > 0 && is_word(chars[index - 1]) {
        index -= 1;
    }
    index
}

fn word_right(chars: &[char], offset: usize) -> usize {
    let len = chars.len();
    let mut index = offset.min(len);
    let start = index;
    while index < len && is_word(chars[index]) {
        index += 1;
    }
    if index == start {
        while index < len && !is_word(chars[index]) {
            index += 1;
        }
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;
    use k0_domain::FileUri;

    fn document(text: &str) -> Document {
        let uri = FileUri::new(std::env::temp_dir().join("k0-editor-input.rs")).unwrap();
        Document::open(DocumentId::new(), uri, text)
    }

    fn editor(doc: &Document) -> Editor {
        Editor::new(doc.id())
    }

    #[test]
    fn typing_inserts_and_advances_caret() {
        let mut doc = document("");
        let mut ed = editor(&doc);
        let result = ed
            .handle(&mut doc, InputEvent::InsertChar('h'))
            .unwrap();
        assert!(result.text_changed);
        assert_eq!(doc.text(), "h");
        assert_eq!(doc.primary_selection().head, 1);
    }

    #[test]
    fn backspace_deletes_selection() {
        let mut doc = document("hello");
        doc.set_selections(vec![Selection::new(1, 4)]);
        let mut ed = editor(&doc);
        ed.handle(&mut doc, InputEvent::Backspace).unwrap();
        assert_eq!(doc.text(), "ho");
        assert_eq!(doc.primary_selection().head, 1);
    }

    #[test]
    fn newline_preserves_indent() {
        let mut doc = document("    foo");
        doc.set_selections(vec![Selection::caret(7)]);
        let mut ed = editor(&doc);
        ed.handle(&mut doc, InputEvent::Newline).unwrap();
        assert_eq!(doc.text(), "    foo\n    ");
        assert_eq!(doc.primary_selection().head, 12);
    }

    #[test]
    fn vertical_movement_keeps_desired_column() {
        let mut doc = document("abcde\nxy\nabcdef");
        doc.set_selections(vec![Selection::caret(4)]);
        let mut ed = editor(&doc);
        ed.handle(&mut doc, InputEvent::MoveDown { select: false }).unwrap();
        assert_eq!(doc.primary_selection().head, 8);
        ed.handle(&mut doc, InputEvent::MoveDown { select: false }).unwrap();
        assert_eq!(doc.primary_selection().head, 13);
    }

    #[test]
    fn word_movement_crosses_identifiers() {
        let mut doc = document("foo bar baz");
        doc.set_selections(vec![Selection::caret(0)]);
        let mut ed = editor(&doc);
        ed.handle(&mut doc, InputEvent::MoveWordRight { select: false })
            .unwrap();
        assert_eq!(doc.primary_selection().head, 3);
        ed.handle(&mut doc, InputEvent::MoveWordRight { select: false })
            .unwrap();
        assert_eq!(doc.primary_selection().head, 4);
        ed.handle(&mut doc, InputEvent::MoveWordRight { select: false })
            .unwrap();
        assert_eq!(doc.primary_selection().head, 7);
    }

    #[test]
    fn select_all_and_delete() {
        let mut doc = document("abc\nxyz");
        let mut ed = editor(&doc);
        ed.handle(&mut doc, InputEvent::SelectAll).unwrap();
        assert_eq!(doc.primary_selection().range(), TextRange::new(0, 7));
        ed.delete_selection(&mut doc).unwrap();
        assert_eq!(doc.text(), "");
    }

    #[test]
    fn undo_redo_through_editor() {
        let mut doc = document("a");
        let mut ed = editor(&doc);
        doc.set_selections(vec![Selection::caret(1)]);
        ed.handle(&mut doc, InputEvent::InsertChar('b')).unwrap();
        assert_eq!(doc.text(), "ab");
        ed.handle(&mut doc, InputEvent::Undo).unwrap();
        assert_eq!(doc.text(), "a");
        ed.handle(&mut doc, InputEvent::Redo).unwrap();
        assert_eq!(doc.text(), "ab");
    }

    #[test]
    fn tab_inserts_to_next_stop() {
        let mut doc = document("ab");
        doc.set_selections(vec![Selection::caret(2)]);
        let mut ed = editor(&doc);
        ed.handle(&mut doc, InputEvent::Tab).unwrap();
        assert_eq!(doc.text(), "ab  ");
        assert_eq!(doc.primary_selection().head, 4);
    }

    #[test]
    fn document_mismatch_is_rejected() {
        let mut doc = document("x");
        let mut ed = Editor::new(DocumentId::new());
        let result = ed.handle(&mut doc, InputEvent::InsertChar('y'));
        assert!(matches!(result, Err(EditorError::DocumentMismatch)));
    }
}
