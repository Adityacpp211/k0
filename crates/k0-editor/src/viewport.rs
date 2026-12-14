//! Logical viewport scrolling for a text editor.
//!
//! The viewport only tracks whole lines. Pixel layout and font metrics belong to
//! the UI layer, which maps lines to coordinates.

/// A vertical window over a document's lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewport {
    top_line: usize,
    visible_lines: usize,
}

impl Viewport {
    #[must_use]
    pub fn new(visible_lines: usize) -> Self {
        Self {
            top_line: 0,
            visible_lines: visible_lines.max(1),
        }
    }

    #[must_use]
    pub fn top_line(&self) -> usize {
        self.top_line
    }

    #[must_use]
    pub fn visible_lines(&self) -> usize {
        self.visible_lines
    }

    pub fn set_visible_lines(&mut self, visible_lines: usize) {
        self.visible_lines = visible_lines.max(1);
    }

    pub fn set_top_line(&mut self, top_line: usize) {
        self.top_line = top_line;
    }

    /// The line range currently rendered.
    #[must_use]
    pub fn visible_range(&self, total_lines: usize) -> std::ops::Range<usize> {
        let start = self.top_line.min(total_lines);
        let end = (start + self.visible_lines).min(total_lines);
        start..end
    }

    /// Scroll by a signed number of lines, clamped against the document.
    pub fn scroll_lines(&mut self, delta: isize, total_lines: usize) {
        let max_top = total_lines.saturating_sub(self.visible_lines);
        let next = self.top_line.saturating_add_signed(delta);
        self.top_line = next.min(max_top);
    }

    /// Adjust the window so `line` is visible.
    pub fn ensure_line_visible(&mut self, line: usize, total_lines: usize) {
        if line < self.top_line {
            self.top_line = line;
        } else if line >= self.top_line + self.visible_lines {
            self.top_line = line + 1 - self.visible_lines;
        }
        let max_top = total_lines.saturating_sub(self.visible_lines);
        self.top_line = self.top_line.min(max_top);
    }
}

impl Default for Viewport {
    fn default() -> Self {
        Self::new(24)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensures_caret_visible_on_scroll_down() {
        let mut viewport = Viewport::new(5);
        viewport.ensure_line_visible(10, 20);
        assert_eq!(viewport.top_line(), 6);
        assert_eq!(viewport.visible_range(20), 6..11);
    }

    #[test]
    fn ensures_caret_visible_on_scroll_up() {
        let mut viewport = Viewport::new(5);
        viewport.set_top_line(10);
        viewport.ensure_line_visible(3, 20);
        assert_eq!(viewport.top_line(), 3);
    }

    #[test]
    fn scroll_is_clamped() {
        let mut viewport = Viewport::new(5);
        viewport.scroll_lines(100, 20);
        assert_eq!(viewport.top_line(), 15);
        viewport.scroll_lines(-100, 20);
        assert_eq!(viewport.top_line(), 0);
    }
}
