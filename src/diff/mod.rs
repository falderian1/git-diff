//! Diff acquisition, parsing and layout.

pub mod patch;
pub mod unified;
pub mod view;
pub mod word;

pub use unified::{Change, FilePatch, Hunk, Line, LineKind};
pub use view::{Layout, Model, Pane, Row, Side};
