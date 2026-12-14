//! Rope-backed Unicode text storage and offset conversion helpers.

use k0_domain::TextRange;
use ropey::Rope;

use crate::error::DocumentError;

/// Dominant line ending style of a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineEnding {
    Lf,
    CrLf,
    Cr,
}

impl LineEnding {
    /// Detect the dominant line ending of `text`.
    #[must_use]
    pub fn detect(text: &str) -> Self {
        let bytes = text.as_bytes();
        let mut crlf = 0usize;
        let mut cr = 0usize;
        let mut lf = 0usize;
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\r' => {
                    if bytes.get(i + 1) == Some(&b'\n') {
                        crlf += 1;
                        i += 1;
                    } else {
                        cr += 1;
                    }
                }
                b'\n' => lf += 1,
                _ => {}
            }
            i += 1;
        }
        if crlf >= cr && crlf >= lf && crlf > 0 {
            Self::CrLf
        } else if cr > lf {
            Self::Cr
        } else {
            Self::Lf
        }
    }

    /// The literal sequence used to write this line ending.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Cr => "\r",
        }
    }

    /// Human readable label for the status bar.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
            Self::Cr => "CR",
        }
    }
}

/// A UTF-8 rope with Unicode-aware indexing.
///
/// All indices accepted and returned by this type are **char** indices unless a
/// method explicitly says otherwise, matching the K0 offset convention.
#[derive(Debug, Clone)]
pub struct RopeBuffer {
    rope: Rope,
}

impl RopeBuffer {
    #[must_use]
    pub fn new() -> Self {
        Self { rope: Rope::new() }
    }

    #[must_use]
    pub fn from_text(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
        }
    }

    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    #[must_use]
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    #[must_use]
    pub fn to_string(&self) -> String {
        self.rope.to_string()
    }

    /// Extract the text in `range` as an owned string.
    #[must_use]
    pub fn slice(&self, range: TextRange) -> String {
        let len = self.len_chars();
        let range = range.clamp(len);
        self.rope.slice(range.start..range.end).to_string()
    }

    /// The full contents of `line`, including its trailing line break if any.
    #[must_use]
    pub fn line(&self, line: usize) -> String {
        let line = line.min(self.len_lines().saturating_sub(1));
        self.rope.line(line).to_string()
    }

    /// Replace `range` with `text`.
    pub fn replace(&mut self, range: TextRange, text: &str) -> Result<(), DocumentError> {
        let len = self.len_chars();
        if range.start > range.end || range.end > len {
            return Err(DocumentError::RangeOutOfBounds {
                start: range.start,
                end: range.end,
                len,
            });
        }
        if !range.is_empty() {
            self.rope.remove(range.start..range.end);
        }
        if !text.is_empty() {
            self.rope.insert(range.start, text);
        }
        Ok(())
    }

    /// Convert a char index to a UTF-8 byte index, clamping to the end.
    #[must_use]
    pub fn char_to_byte(&self, char_idx: usize) -> usize {
        let char_idx = char_idx.min(self.len_chars());
        self.rope.char_to_byte(char_idx)
    }

    /// Convert a UTF-8 byte index to a char index, clamping to the end.
    #[must_use]
    pub fn byte_to_char(&self, byte_idx: usize) -> usize {
        let byte_idx = byte_idx.min(self.len_bytes());
        self.rope.byte_to_char(byte_idx)
    }

    /// Convert a char index to a zero-based line and char column.
    #[must_use]
    pub fn char_to_line_col(&self, char_idx: usize) -> (usize, usize) {
        let char_idx = char_idx.min(self.len_chars());
        let line = self.rope.char_to_line(char_idx);
        let line_start = self.rope.line_to_char(line);
        (line, char_idx - line_start)
    }

    /// Convert a zero-based line and char column to a char index, clamped to the
    /// end of that line's content (excluding the line break).
    #[must_use]
    pub fn line_col_to_char(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.len_lines().saturating_sub(1));
        let line_start = self.rope.line_to_char(line);
        let content_len = self.line_content_len(line);
        line_start + col.min(content_len)
    }

    /// Convert a char index to an LSP-style line and UTF-16 column.
    #[must_use]
    pub fn char_to_utf16_position(&self, char_idx: usize) -> (usize, usize) {
        let char_idx = char_idx.min(self.len_chars());
        let line = self.rope.char_to_line(char_idx);
        let line_start = self.rope.line_to_char(line);
        let col: usize = self
            .rope
            .slice(line_start..char_idx)
            .chars()
            .map(char::len_utf16)
            .sum();
        (line, col)
    }

    /// Convert an LSP-style line and UTF-16 column to a char index.
    ///
    /// A column that falls inside a surrogate pair clamps to the start of the
    /// corresponding scalar value.
    #[must_use]
    pub fn utf16_position_to_char(&self, line: usize, character: usize) -> usize {
        let line = line.min(self.len_lines().saturating_sub(1));
        let line_start = self.rope.line_to_char(line);
        let content_len = self.line_content_len(line);
        let mut units = 0usize;
        let mut consumed = 0usize;
        for c in self.rope.slice(line_start..line_start + content_len).chars() {
            let width = c.len_utf16();
            if units + width > character {
                break;
            }
            units += width;
            consumed += 1;
            if units == character {
                break;
            }
        }
        line_start + consumed
    }

    /// Number of chars in `line` excluding trailing `\n` and `\r`.
    #[must_use]
    pub fn line_content_len(&self, line: usize) -> usize {
        if line >= self.len_lines() {
            return 0;
        }
        let start = self.rope.line_to_char(line);
        let end = if line + 1 < self.len_lines() {
            self.rope.line_to_char(line + 1)
        } else {
            self.len_chars()
        };
        let slice = self.rope.slice(start..end);
        let mut len = slice.len_chars();
        while len > 0 {
            let c = slice.char(len - 1);
            if c == '\n' || c == '\r' {
                len -= 1;
            } else {
                break;
            }
        }
        len
    }

    /// Detect the dominant line ending of the current contents.
    #[must_use]
    pub fn detect_line_ending(&self) -> LineEnding {
        LineEnding::detect(&self.rope.slice(..).to_string())
    }
}

impl Default for RopeBuffer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_offsets() {
        let buf = RopeBuffer::from_text("hello\nworld");
        assert_eq!(buf.len_chars(), 11);
        assert_eq!(buf.len_lines(), 2);
        assert_eq!(buf.char_to_line_col(7), (1, 1));
        assert_eq!(buf.line_col_to_char(1, 1), 7);
        assert_eq!(buf.slice(TextRange::new(0, 5)), "hello");
    }

    #[test]
    fn unicode_offsets_are_char_based() {
        // "aé😀b" -> chars: a(1) é(1) 😀(1) b(1)
        let buf = RopeBuffer::from_text("aé😀b");
        assert_eq!(buf.len_chars(), 4);
        assert_eq!(buf.len_bytes(), 1 + 2 + 4 + 1);
        assert_eq!(buf.char_to_line_col(3), (0, 3));
        assert_eq!(buf.slice(TextRange::new(1, 3)), "é😀");
    }

    #[test]
    fn utf16_positions_respect_surrogate_pairs() {
        // "😀b": emoji is two UTF-16 code units.
        let buf = RopeBuffer::from_text("😀b");
        assert_eq!(buf.char_to_utf16_position(0), (0, 0));
        assert_eq!(buf.char_to_utf16_position(1), (0, 2));
        assert_eq!(buf.char_to_utf16_position(2), (0, 3));
        assert_eq!(buf.utf16_position_to_char(0, 2), 1);
        // A column inside the surrogate pair clamps to the char start.
        assert_eq!(buf.utf16_position_to_char(0, 1), 0);
    }

    #[test]
    fn replace_and_line_endings() {
        let mut buf = RopeBuffer::from_text("foo\r\nbar");
        assert_eq!(buf.detect_line_ending(), LineEnding::CrLf);
        buf.replace(TextRange::new(0, 3), "baz").unwrap();
        assert_eq!(buf.to_string(), "baz\r\nbar");
    }

    #[test]
    fn out_of_bounds_replace_errors() {
        let mut buf = RopeBuffer::from_text("abc");
        assert!(buf.replace(TextRange::new(0, 10), "x").is_err());
    }
}
