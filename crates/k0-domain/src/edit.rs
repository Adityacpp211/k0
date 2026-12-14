//! Typed text edits. Every mutation of a document must be expressed as a
//! `TextEdit` so that syntax, LSP, save, and collaboration services can observe
//! the same stream of changes.

use serde::{Deserialize, Serialize};

use crate::text::TextRange;

/// Where an edit originated. Used to decide undo grouping, echo suppression,
/// and whether a change should be mirrored to a CRDT.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditOrigin {
    /// Typed or otherwise caused by the local user.
    LocalUser,
    /// Received from a collaboration peer.
    RemotePeer,
    /// Produced by a language server (formatting, code action).
    LanguageServer,
    /// Produced by undo/redo replay.
    UndoRedo,
    /// Applied because the file changed on disk.
    ExternalFileChange,
}

impl EditOrigin {
    /// Whether edits with this origin should be recorded in local undo history.
    #[must_use]
    pub const fn is_locally_undoable(self) -> bool {
        matches!(self, Self::LocalUser | Self::LanguageServer)
    }

    /// Whether edits with this origin should be mirrored to a CRDT document.
    #[must_use]
    pub const fn should_mirror_to_crdt(self) -> bool {
        matches!(self, Self::LocalUser | Self::LanguageServer)
    }
}

/// A single replacement of a char range with new text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextEdit {
    /// The range being replaced, in char offsets.
    pub range: TextRange,
    /// The text inserted in place of the range.
    pub inserted_text: String,
    /// Where the edit came from.
    pub origin: EditOrigin,
}

impl TextEdit {
    /// Build a new edit.
    #[must_use]
    pub fn new(range: TextRange, inserted_text: impl Into<String>, origin: EditOrigin) -> Self {
        Self {
            range,
            inserted_text: inserted_text.into(),
            origin,
        }
    }

    /// Insert `text` at a collapsed caret.
    #[must_use]
    pub fn insert(offset: usize, text: impl Into<String>, origin: EditOrigin) -> Self {
        Self::new(TextRange::caret(offset), text, origin)
    }

    /// Delete a range, inserting nothing.
    #[must_use]
    pub fn delete(range: TextRange, origin: EditOrigin) -> Self {
        Self::new(range, String::new(), origin)
    }

    /// Number of chars removed by the edit.
    #[must_use]
    pub const fn removed_len(&self) -> usize {
        self.range.len()
    }

    /// Number of chars inserted by the edit.
    #[must_use]
    pub fn inserted_len(&self) -> usize {
        self.inserted_text.chars().count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_and_delete_constructors() {
        let insert = TextEdit::insert(3, "hi", EditOrigin::LocalUser);
        assert!(insert.range.is_empty());
        assert_eq!(insert.range.start, 3);
        assert_eq!(insert.inserted_len(), 2);

        let delete = TextEdit::delete(TextRange::new(1, 4), EditOrigin::RemotePeer);
        assert_eq!(delete.removed_len(), 3);
        assert_eq!(delete.inserted_len(), 0);
    }

    #[test]
    fn origin_policies() {
        assert!(EditOrigin::LocalUser.is_locally_undoable());
        assert!(!EditOrigin::RemotePeer.is_locally_undoable());
        assert!(!EditOrigin::RemotePeer.should_mirror_to_crdt());
        assert!(EditOrigin::LanguageServer.should_mirror_to_crdt());
    }
}
