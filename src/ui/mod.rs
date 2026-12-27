//! Rendering. Every function here is pure with respect to the repository: it
//! reads [`App`] and paints, so a frame can be produced headlessly.

pub mod branches;
pub mod commit;
pub mod diff;
pub mod graph;
pub mod help;
pub mod history;
pub mod jump;
pub mod layout;
pub mod merge;
pub mod messages;
pub mod palette;
pub mod range_patch;
pub mod recipes;
pub mod reflog;
pub mod repos;
pub mod settings;
pub mod stash;
pub mod workspace;
pub mod worktree;

pub use layout::draw;
