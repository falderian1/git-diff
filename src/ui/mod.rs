//! Rendering. Every function here is pure with respect to the repository: it
//! reads [`App`] and paints, so a frame can be produced headlessly.

pub mod commit;
pub mod diff;
pub mod history;
pub mod layout;
pub mod worktree;

pub use layout::draw;
