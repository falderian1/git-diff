//! Filesystem watching, so the view can follow changes made outside the app.
//!
//! The watcher is an optimisation, not a dependency: when it cannot be created
//! (inotify watch limit, a network filesystem, a platform notify does not
//! support) the caller falls back to its own refresh timer. Nothing here may
//! panic in the notify thread — a dead app must not take a process down.
//!
//! ## Why some paths are ignored
//!
//! The app refreshes on any event. A refresh runs `git status`/`git diff`,
//! which may write `.git/index`; our own writes (staging, committing) touch
//! `.git/index`, `.git/logs/HEAD` and `.git/objects/…`; a build in the
//! background rewrites `target/` thousands of times. Without the filter below,
//! "refresh because something changed" and "git wrote something while
//! refreshing" feed each other and the app never stops redrawing. The ignored
//! prefixes are the churn that git itself, the build and package managers
//! produce; real user edits never live there.

use std::path::Path;
use std::sync::mpsc::{self, Receiver};

use notify::{RecursiveMode, Watcher as _};

/// Git-internal path fragments whose events never require a refresh.
///
/// Compared as a substring of the event path, including the surrounding
/// separators so a directory named `objects` in the worktree is not mistaken
/// for `.git/objects`. Build churn (`target/`, `node_modules/`) is matched by
/// component against the watched root instead, so a tracked `src/target/`
/// file stays visible.
const NOISE: [&str; 4] = [
    "/.git/objects/",
    "/.git/logs/",
    "/.git/index.lock",
    "/.git/worktrees/",
];

/// A running recursive watch on the worktree.
pub struct Watcher {
    // Held only to keep the watch registered: dropping the notify watcher
    // removes the watches, so this field must outlive the receiver.
    _watcher: notify::RecommendedWatcher,
    rx: Receiver<()>,
}

impl Watcher {
    /// Watch the worktree recursively. Fails softly: a caller that cannot watch
    /// simply refreshes on its own timer.
    pub fn new(root: &Path) -> Result<Self, notify::Error> {
        let (tx, rx) = mpsc::channel();
        let watch_root = root.to_path_buf();

        let mut watcher =
            notify::recommended_watcher(move |event: Result<notify::Event, notify::Error>| {
                // A notify error is not actionable here (the watch itself still
                // exists); the next event retries the refresh.
                let Ok(event) = event else {
                    return;
                };
                // Reads (our own `git status`, an editor stat-ing a file) are
                // not changes.
                if matches!(event.kind, notify::EventKind::Access(_)) {
                    return;
                }
                if event.paths.iter().any(|path| is_noise(path, &watch_root)) {
                    return;
                }
                // The receiver is dropped when the app quits; a failed send is
                // the normal way a watcher thread learns it should stay quiet.
                let _ = tx.send(());
            })?;

        watcher.watch(root, RecursiveMode::Recursive)?;

        Ok(Self {
            _watcher: watcher,
            rx,
        })
    }

    /// True if anything changed since the last call.
    pub fn changed(&self) -> bool {
        // Drain everything: one refresh covers any number of queued events, and
        // leaving them in the channel would report the same change twice.
        self.rx.try_iter().count() > 0
    }
}

fn is_noise(path: &Path, root: &Path) -> bool {
    let text = path.to_string_lossy();
    if NOISE.iter().any(|fragment| text.contains(fragment)) {
        return true;
    }
    // `target` and `node_modules` are churn only at the repository root: a
    // tracked file under `src/target/` is a real edit and must refresh the view.
    let relative = path.strip_prefix(root).unwrap_or(path);
    let mut components = relative.components();
    let Some(first) = components.next().and_then(|part| part.as_os_str().to_str()) else {
        return false;
    };
    first == "target" || first == "node_modules"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_paths_are_recognised() {
        let root = Path::new("/repo");
        assert!(is_noise(
            Path::new("/repo/.git/objects/ab/cdef0123456789"),
            root
        ));
        assert!(is_noise(Path::new("/repo/.git/logs/HEAD"), root));
        assert!(is_noise(Path::new("/repo/.git/index.lock"), root));
        assert!(is_noise(Path::new("/repo/target/debug/build/out"), root));
        assert!(is_noise(
            Path::new("/repo/node_modules/left-pad/index.js"),
            root
        ));
        assert!(!is_noise(Path::new("/repo/src/main.rs"), root));
        // Only root-level directories are ignored: tracked files under a
        // nested `target/`, and names starting with "target", are real edits.
        assert!(!is_noise(Path::new("/repo/src/target/mod.rs"), root));
        assert!(!is_noise(
            Path::new("/repo/src/node_modules/data.txt"),
            root
        ));
        assert!(!is_noise(Path::new("/repo/targets.rs"), root));
    }
}
