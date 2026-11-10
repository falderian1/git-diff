//! Everything that shells out to `git`.
//!
//! One rule: no shell. Arguments are passed as an `argv` array, so a path
//! containing spaces, quotes, `$(...)` or a leading `-` cannot turn into a
//! command. Paths that may look like options are passed after `--` by callers
//! that accept user input; the status/diff plumbing here never takes a path
//! from the user in M0.

pub mod actions;
pub mod exec;
pub mod jobs;
pub mod log;
pub mod merge;
pub mod numstat;
pub mod refs;
pub mod repo;
pub mod stash;
pub mod stats;
pub mod status;
pub mod sync;
pub mod watch;
pub mod write;

pub use repo::Repo;
