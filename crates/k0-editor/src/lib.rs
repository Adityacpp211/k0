//! Editor behavior for K0: input translation, cursor movement, and viewport.

pub mod error;
pub mod input;
pub mod render;
pub mod viewport;

pub use error::EditorError;
pub use input::{Editor, EditorResult, InputEvent};
pub use render::{visible_lines, VisibleLine};
pub use viewport::Viewport;
