//! Undo/redo history with range transformation.

use k0_domain::{TextEdit, TextRange};

/// A single reversible edit: the forward edit and its inverse.
#[derive(Debug, Clone)]
pub struct UndoEntry {
    pub forward: TextEdit,
    pub inverse: TextEdit,
}

impl UndoEntry {
    fn transform(&mut self, change: TextRange, delta: isize) {
        self.forward.range = transform_range(self.forward.range, change, delta);
        self.inverse.range = transform_range(self.inverse.range, change, delta);
    }
}

/// Moves an offset across an applied replacement.
///
/// Edits have right gravity: an insertion exactly at `offset` pushes the offset
/// to the right, which lets a caret advance naturally as text is typed.
#[must_use]
pub fn transform_offset(offset: usize, change: TextRange, delta: isize) -> usize {
    if offset < change.start {
        offset
    } else if offset >= change.end {
        offset.saturating_add_signed(delta)
    } else {
        change.start
    }
}

/// Moves a range across an applied replacement, preserving start/end ordering.
#[must_use]
pub fn transform_range(range: TextRange, change: TextRange, delta: isize) -> TextRange {
    let start = transform_offset(range.start, change, delta);
    let end = transform_offset(range.end, change, delta);
    TextRange::new(start.min(end), start.max(end))
}

/// Bounded undo/redo stacks. Limits prevent unbounded memory growth on long
/// editing sessions.
#[derive(Debug)]
pub struct UndoManager {
    undo: Vec<UndoEntry>,
    redo: Vec<UndoEntry>,
    limit: usize,
}

impl UndoManager {
    #[must_use]
    pub fn new(limit: usize) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            limit: limit.max(1),
        }
    }

    pub fn record(&mut self, entry: UndoEntry) {
        self.redo.clear();
        self.undo.push(entry);
        if self.undo.len() > self.limit {
            self.undo.remove(0);
        }
    }

    pub fn pop_undo(&mut self) -> Option<UndoEntry> {
        self.undo.pop()
    }

    pub fn pop_redo(&mut self) -> Option<UndoEntry> {
        self.redo.pop()
    }

    pub fn push_redo(&mut self, entry: UndoEntry) {
        self.redo.push(entry);
    }

    pub fn push_undo(&mut self, entry: UndoEntry) {
        self.undo.push(entry);
        if self.undo.len() > self.limit {
            self.undo.remove(0);
        }
    }

    /// Move stored ranges across an edit that was applied to the document.
    pub fn transform(&mut self, change: TextRange, delta: isize) {
        for entry in &mut self.undo {
            entry.transform(change, delta);
        }
        for entry in &mut self.redo {
            entry.transform(change, delta);
        }
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

impl Default for UndoManager {
    fn default() -> Self {
        Self::new(10_000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use k0_domain::EditOrigin;

    fn range(start: usize, end: usize) -> TextRange {
        TextRange::new(start, end)
    }

    #[test]
    fn insertion_has_right_gravity() {
        let change = range(5, 5);
        assert_eq!(transform_offset(4, change, 2), 4);
        assert_eq!(transform_offset(5, change, 2), 7);
        assert_eq!(transform_offset(9, change, 2), 11);
    }

    #[test]
    fn deletion_shifts_trailing_offsets_left() {
        let change = range(5, 8);
        assert_eq!(transform_offset(3, change, -3), 3);
        assert_eq!(transform_offset(6, change, -3), 5);
        assert_eq!(transform_offset(8, change, -3), 5);
        assert_eq!(transform_offset(10, change, -3), 7);
    }

    #[test]
    fn undo_redo_roundtrip() {
        let mut mgr = UndoManager::new(10);
        let entry = UndoEntry {
            forward: TextEdit::new(range(0, 0), "hi", EditOrigin::LocalUser),
            inverse: TextEdit::new(range(0, 2), "", EditOrigin::UndoRedo),
        };
        mgr.record(entry);
        assert!(mgr.can_undo());
        assert!(!mgr.can_redo());
        let popped = mgr.pop_undo().unwrap();
        mgr.push_redo(popped);
        assert!(!mgr.can_undo());
        assert!(mgr.can_redo());
    }
}
