//! Text primitives shared across the document, editor, LSP, and collaboration layers.
//!
//! # Offset convention
//!
//! K0 uses **Unicode scalar value (char) offsets** as its canonical internal
//! offset unit. `TextRange` and `Selection` are expressed in char offsets.
//! `Position` uses the LSP convention of zero-based line and UTF-16 code unit
//! column and is only used at protocol/display boundaries. The document crate
//! owns the conversions between these spaces.

use serde::{Deserialize, Serialize};

/// A half-open range `[start, end)` measured in Unicode scalar values (chars).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct TextRange {
    pub start: usize,
    pub end: usize,
}

impl TextRange {
    /// Create a range. Panics only in debug builds if `start > end`.
    #[must_use]
    pub fn new(start: usize, end: usize) -> Self {
        debug_assert!(start <= end, "TextRange start must not exceed end");
        Self { start, end }
    }

    /// An empty range anchored at a single char offset.
    #[must_use]
    pub const fn caret(offset: usize) -> Self {
        Self {
            start: offset,
            end: offset,
        }
    }

    /// Number of chars covered by the range.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    /// Whether the range covers no chars.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.start == self.end
    }

    /// Whether `offset` lies inside the half-open range.
    #[must_use]
    pub const fn contains(&self, offset: usize) -> bool {
        offset >= self.start && offset < self.end
    }

    /// Clamp the range into `0..=max`.
    #[must_use]
    pub fn clamp(self, max: usize) -> Self {
        let start = self.start.min(max);
        let end = self.end.min(max).max(start);
        Self { start, end }
    }
}

/// A zero-based position using the LSP convention of UTF-16 code unit columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
pub struct Position {
    /// Zero-based line number.
    pub line: usize,
    /// Zero-based column measured in UTF-16 code units.
    pub character: usize,
}

impl Position {
    /// Construct a new position.
    #[must_use]
    pub const fn new(line: usize, character: usize) -> Self {
        Self { line, character }
    }
}

/// A selection expressed in char offsets. A caret is an empty selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct Selection {
    /// The fixed end of the selection.
    pub anchor: usize,
    /// The moving end (the caret).
    pub head: usize,
}

impl Selection {
    /// A collapsed selection at `offset`.
    #[must_use]
    pub const fn caret(offset: usize) -> Self {
        Self {
            anchor: offset,
            head: offset,
        }
    }

    /// A selection spanning `anchor..=head` in either direction.
    #[must_use]
    pub const fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head }
    }

    /// The lower offset of the selection.
    #[must_use]
    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    /// The higher offset of the selection.
    #[must_use]
    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }

    /// A collapsed selection carries no selected chars.
    #[must_use]
    pub fn is_caret(&self) -> bool {
        self.anchor == self.head
    }

    /// View the selection as a range.
    #[must_use]
    pub fn range(&self) -> TextRange {
        TextRange::new(self.start(), self.end())
    }

    /// Clamp both ends into `0..=max`.
    #[must_use]
    pub fn clamp(self, max: usize) -> Self {
        Self {
            anchor: self.anchor.min(max),
            head: self.head.min(max),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_basics() {
        let range = TextRange::new(2, 5);
        assert_eq!(range.len(), 3);
        assert!(!range.is_empty());
        assert!(range.contains(2));
        assert!(range.contains(4));
        assert!(!range.contains(5));
    }

    #[test]
    fn selection_is_direction_agnostic() {
        let forward = Selection::new(2, 7);
        let backward = Selection::new(7, 2);
        assert_eq!(forward.start(), 2);
        assert_eq!(forward.end(), 7);
        assert_eq!(backward.start(), 2);
        assert_eq!(backward.end(), 7);
        assert_eq!(forward.range(), backward.range());
        assert!(!forward.is_caret());
    }

    #[test]
    fn clamp_never_inverts_range() {
        let clamped = TextRange::new(3, 10).clamp(5);
        assert_eq!(clamped, TextRange::new(3, 5));
        let clamped = TextRange::new(9, 10).clamp(5);
        assert_eq!(clamped, TextRange::new(5, 5));
    }
}
