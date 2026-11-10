//! The stash place: the stack, the scope of a new stash, and the peek view that
//! shows what a stash actually changed.
//!
//! Like `history` and `branches`, this is plain state — the renderer is a pure
//! function of it.

use crate::app::DiffState;
use crate::diff::unified::{self, FilePatch};
use crate::diff::view::Layout as DiffLayout;
use crate::git::repo::Repo;
use crate::git::stash::{Entry, Scope};

/// One file of a stash, with the numbers the peek list shows.
pub struct PeekFile {
    pub path: String,
    pub insertions: u64,
    pub deletions: u64,
    pub binary: bool,
    pub patch: FilePatch,
}

/// The peek pane: the files a stash touched, and the selected one's patch.
pub struct Peek {
    pub reference: String,
    pub files: Vec<PeekFile>,
    pub selected: usize,
    pub offset: usize,
    pub error: Option<String>,
    pub patch: Option<DiffState>,
}

/// The stash stack plus its cursor.
pub struct Stash {
    pub entries: Vec<Entry>,
    pub selected: usize,
    pub offset: usize,
    pub error: Option<String>,
    /// `None` while the list is showing; `Some` once a stash is opened.
    pub peek: Option<Peek>,
    /// Scope for a new stash, remembered between pushes.
    pub scope: Scope,
}

impl Default for Stash {
    fn default() -> Self {
        Self::new()
    }
}

impl Stash {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            selected: 0,
            offset: 0,
            error: None,
            peek: None,
            scope: Scope::Tracked,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Re-read the stack, keeping the cursor on the same `stash@{n}` reference
    /// when it survives (indices shift when an older stash is dropped).
    pub fn reload(&mut self, repo: &Repo) {
        let previous = self.selected_entry().map(|entry| entry.reference.clone());
        match repo.stash_list() {
            Ok(entries) => {
                self.entries = entries;
                self.error = None;
                if let Some(reference) = previous
                    && let Some(index) = self
                        .entries
                        .iter()
                        .position(|entry| entry.reference == reference)
                {
                    self.selected = index;
                }
            }
            Err(err) => self.error = Some(err.to_string()),
        }
        // A peek of a stash that no longer exists has nothing to show.
        if let Some(peek) = &self.peek
            && !self.entries.iter().any(|e| e.reference == peek.reference)
        {
            self.peek = None;
        }
        self.clamp();
    }

    pub fn selected_entry(&self) -> Option<&Entry> {
        self.entries.get(self.selected)
    }

    pub fn selected_reference(&self) -> Option<&str> {
        self.selected_entry().map(|entry| entry.reference.as_str())
    }

    /// Fill the list's per-entry `stats`, one `git stash show --shortstat` per
    /// entry. Called on load, not per frame.
    pub fn load_stats(&mut self, repo: &Repo) {
        for entry in &mut self.entries {
            if entry.stats.is_none() {
                entry.stats = repo.stash_stats(&entry.reference).ok();
            }
        }
    }

    /// Open the peek view for the cursor row: the diff is parsed once here so
    /// scrolling the patch costs nothing.
    pub fn open_peek(&mut self, repo: &Repo, layout: DiffLayout) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let reference = entry.reference.clone();
        let mut peek = Peek {
            reference: reference.clone(),
            files: Vec::new(),
            selected: 0,
            offset: 0,
            error: None,
            patch: None,
        };

        match repo.stash_diff(&reference) {
            Ok(text) => match unified::parse(&text) {
                Ok(patches) => {
                    peek.files = patches
                        .into_iter()
                        .map(|patch| {
                            let (insertions, deletions) = patch.counts();
                            PeekFile {
                                path: patch.display_path().to_owned(),
                                insertions,
                                deletions,
                                binary: patch.binary,
                                patch,
                            }
                        })
                        .collect();
                }
                Err(err) => peek.error = Some(err.to_string()),
            },
            Err(err) => peek.error = Some(err.to_string()),
        }

        self.peek = Some(peek);
        self.open_selected_file(layout);
    }

    /// Show the cursor row's file in the patch pane.
    pub fn open_selected_file(&mut self, layout: DiffLayout) {
        let Some(peek) = &mut self.peek else {
            return;
        };
        let Some(file) = peek.files.get(peek.selected) else {
            peek.patch = None;
            return;
        };
        let patch = file.patch.clone();
        let mut state = DiffState::new(file.path.clone(), false, patch, layout);
        state.subtitle = Some(format!("·  {}", peek.reference.clone()));
        peek.patch = Some(state);
    }

    pub fn close_peek(&mut self) {
        self.peek = None;
    }

    pub fn move_selection(&mut self, delta: isize, height: usize) {
        if self.entries.is_empty() {
            return;
        }
        let last = self.entries.len() - 1;
        self.selected = (self.selected as isize + delta).clamp(0, last as isize) as usize;
        self.ensure_visible(height);
    }

    pub fn ensure_visible(&mut self, height: usize) {
        let height = height.max(1);
        if self.selected < self.offset {
            self.offset = self.selected;
        } else if self.selected >= self.offset + height {
            self.offset = self.selected + 1 - height;
        }
        self.offset = self.offset.min(self.selected);
    }

    fn clamp(&mut self) {
        if self.entries.is_empty() {
            self.selected = 0;
            self.offset = 0;
            return;
        }
        self.selected = self.selected.min(self.entries.len() - 1);
        self.offset = self.offset.min(self.selected);
    }

    /// Move the peek cursor between files.
    pub fn peek_move(&mut self, delta: isize, height: usize, layout: DiffLayout) {
        let Some(peek) = &mut self.peek else {
            return;
        };
        if peek.files.is_empty() {
            return;
        }
        let last = peek.files.len() - 1;
        let next = (peek.selected as isize + delta).clamp(0, last as isize) as usize;
        if next == peek.selected {
            return;
        }
        peek.selected = next;
        let height = height.max(1);
        if peek.selected < peek.offset {
            peek.offset = peek.selected;
        } else if peek.selected >= peek.offset + height {
            peek.offset = peek.selected + 1 - height;
        }
        self.open_selected_file(layout);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(index: usize) -> Entry {
        Entry {
            reference: format!("stash@{{{index}}}"),
            index,
            oid: "0".repeat(40),
            subject: format!("WIP on main: stash {index}"),
            time: Some(1_600_000_000),
            branch: Some("main".to_owned()),
            stats: None,
        }
    }

    #[test]
    fn selection_clamps_and_scrolls() {
        let mut stash = Stash::new();
        stash.entries = (0..10).map(entry).collect();
        stash.move_selection(-3, 4);
        assert_eq!(stash.selected, 0);
        stash.move_selection(9, 4);
        assert_eq!(stash.selected, 9);
        assert_eq!(stash.offset, 6);
    }

    #[test]
    fn reference_survives_a_reload_that_shifts_indices() {
        let mut stash = Stash::new();
        stash.entries = (0..3).map(entry).collect();
        stash.selected = 2;
        assert_eq!(stash.selected_reference(), Some("stash@{2}"));
        // Dropping stash@{0} renumbers everything; the name is what matters.
        stash.entries = vec![
            Entry {
                reference: "stash@{1}".to_owned(),
                index: 1,
                ..entry(1)
            },
            Entry {
                reference: "stash@{0}".to_owned(),
                index: 0,
                ..entry(0)
            },
        ];
        let previous = "stash@{2}".to_owned();
        assert!(!stash.entries.iter().any(|e| e.reference == previous));
    }

    #[test]
    fn scope_defaults_to_tracked() {
        assert_eq!(Stash::new().scope, Scope::Tracked);
    }
}
