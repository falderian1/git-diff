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
use crate::syntax::SyntaxSource;

/// One file of a stash, with the numbers the peek list shows.
pub struct PeekFile {
    pub path: String,
    pub insertions: u64,
    pub deletions: u64,
    pub binary: bool,
    pub patch: FilePatch,
    pub source: SyntaxSource,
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
    /// Case-insensitive substring of the message, typed after `/`.
    pub filter: String,
    /// Indices into `entries` that survive the filter, in order.
    visible: Vec<usize>,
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
            filter: String::new(),
            visible: Vec::new(),
        }
    }

    /// Rebuild the row list from the filter. The only writer of `visible`.
    pub fn refilter(&mut self) {
        let needle = self.filter.trim().to_lowercase();
        self.visible = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                needle.is_empty() || entry.subject.to_lowercase().contains(&needle)
            })
            .map(|(index, _)| index)
            .collect();
        self.clamp();
    }

    /// Replace the filter, keeping the cursor on the same stash when it survives.
    pub fn set_filter(&mut self, text: String) {
        let previous = self.selected_entry().map(|entry| entry.reference.clone());
        self.filter = text;
        self.refilter();
        if let Some(reference) = previous
            && let Some(view) = self
                .visible
                .iter()
                .position(|index| self.entries[*index].reference == reference)
        {
            self.selected = view;
        }
        self.clamp();
    }

    /// Whether the list is narrowed right now.
    pub fn filtering_list(&self) -> bool {
        !self.filter.is_empty()
    }

    /// Underlying index of a row, for the renderer: rows are the filtered list.
    pub fn raw_index(&self, view: usize) -> Option<usize> {
        self.visible.get(view).copied()
    }

    pub fn len(&self) -> usize {
        self.visible.len()
    }

    pub fn is_empty(&self) -> bool {
        self.visible.is_empty()
    }

    /// Read the stack without touching UI state.
    pub fn fetch_entries(repo: &Repo) -> Result<Vec<Entry>, String> {
        repo.stash_list().map_err(|err| err.to_string())
    }

    /// Install a stack fetched on a worker thread, keeping the cursor on the
    /// same `stash@{n}` reference when it survives.
    pub fn apply_entries(&mut self, result: Result<Vec<Entry>, String>) {
        let previous = self.selected_entry().map(|entry| entry.reference.clone());
        match result {
            Ok(entries) => {
                self.entries = entries;
                self.error = None;
            }
            Err(err) => self.error = Some(err),
        }
        self.refilter();
        if let Some(reference) = previous
            && let Some(view) = self
                .visible
                .iter()
                .position(|index| self.entries[*index].reference == reference)
        {
            self.selected = view;
        }
        // A peek of a stash that no longer exists has nothing to show.
        if let Some(peek) = &self.peek
            && !self.entries.iter().any(|e| e.reference == peek.reference)
        {
            self.peek = None;
        }
        self.clamp();
    }

    /// Re-read the stack, keeping the cursor on the same `stash@{n}` reference
    /// when it survives (indices shift when an older stash is dropped).
    pub fn reload(&mut self, repo: &Repo) {
        let result = Self::fetch_entries(repo);
        self.apply_entries(result);
    }

    pub fn selected_entry(&self) -> Option<&Entry> {
        self.visible
            .get(self.selected)
            .and_then(|index| self.entries.get(*index))
    }

    pub fn selected_reference(&self) -> Option<&str> {
        self.selected_entry().map(|entry| entry.reference.as_str())
    }

    /// Fill the per-entry stats only for rows currently on screen. One git
    /// process per visible stash instead of one per stash in the whole stack.
    /// Returns whether any row gained stats (the renderer should repaint).
    pub fn load_visible_stats(&mut self, repo: &Repo, height: usize) -> bool {
        let rows = height.max(1);
        let start = self.offset.min(self.visible.len());
        let end = (start + rows).min(self.visible.len());
        let indices: Vec<usize> = self.visible[start..end]
            .iter()
            .copied()
            .filter(|index| {
                self.entries
                    .get(*index)
                    .is_some_and(|entry| entry.stats.is_none())
            })
            .collect();
        let mut changed = false;
        for index in indices {
            if let Ok(stats) = repo.stash_stats(&self.entries[index].reference) {
                self.entries[index].stats = Some(stats);
                changed = true;
            }
        }
        changed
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
                    let full = repo
                        .stash_diff_full(&reference)
                        .ok()
                        .and_then(|text| unified::parse(&text).ok());
                    peek.files = patches
                        .into_iter()
                        .map(|patch| {
                            let (insertions, deletions) = patch.counts();
                            let path = patch.display_path().to_owned();
                            let source = full
                                .as_ref()
                                .and_then(|files| {
                                    files.iter().find(|file| file.display_path() == path)
                                })
                                .map(SyntaxSource::from_patch)
                                .unwrap_or_else(|| SyntaxSource::from_patch(&patch));
                            PeekFile {
                                path,
                                insertions,
                                deletions,
                                binary: patch.binary,
                                patch,
                                source,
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
        let mut state =
            DiffState::with_source(file.path.clone(), false, patch, file.source.clone(), layout);
        state.subtitle = Some(format!("·  {}", peek.reference.clone()));
        peek.patch = Some(state);
    }

    pub fn close_peek(&mut self) {
        self.peek = None;
    }

    pub fn move_selection(&mut self, delta: isize, height: usize) {
        if self.is_empty() {
            return;
        }
        let last = self.len() - 1;
        self.selected = (self.selected as isize + delta).clamp(0, last as isize) as usize;
        self.ensure_visible(height);
    }

    /// A whole page of rows, the way `Ctrl+F` moves in a pager: the window
    /// steps too, so the screen visibly changes instead of the cursor walking
    /// silently inside a tall viewport.
    pub fn page_selection(&mut self, pages: isize, height: usize) {
        if self.is_empty() || height == 0 {
            return;
        }
        let step = ((height - 1).max(1) as isize) * pages;
        self.move_selection(step, height);
        let max_offset = self.len().saturating_sub(height) as isize;
        self.offset = (self.offset as isize + step).clamp(0, max_offset.max(0)) as usize;
        self.offset = self.offset.min(self.selected);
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
        if self.is_empty() {
            self.selected = 0;
            self.offset = 0;
            return;
        }
        self.selected = self.selected.min(self.len() - 1);
        self.offset = self.offset.min(self.selected);
    }

    /// Clamp the scroll offset for a viewport after the row set shrank.
    pub fn clamp_offset_to(&mut self, height: usize) {
        let height = height.max(1);
        self.offset = self.offset.min(self.len().saturating_sub(height));
        self.clamp();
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

    /// Jump the peek cursor to one end and keep that file on screen.
    pub fn peek_edge(&mut self, end: bool, height: usize, layout: DiffLayout) {
        let Some(peek) = &mut self.peek else {
            return;
        };
        if peek.files.is_empty() {
            return;
        }
        peek.selected = if end { peek.files.len() - 1 } else { 0 };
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
        stash.refilter();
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
        stash.refilter();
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
        stash.refilter();
        let previous = "stash@{2}".to_owned();
        assert!(!stash.entries.iter().any(|e| e.reference == previous));
    }

    #[test]
    fn the_filter_narrows_the_rows_and_the_cursor() {
        let mut stash = Stash::new();
        stash.entries = (0..3).map(entry).collect();
        stash.refilter();
        stash.selected = 2;
        stash.set_filter("stash 1".to_owned());
        assert_eq!(stash.len(), 1);
        assert_eq!(stash.selected_reference(), Some("stash@{1}"));
        stash.set_filter(String::new());
        assert_eq!(stash.len(), 3);
        assert_eq!(stash.selected_reference(), Some("stash@{1}"));
    }

    #[test]
    fn scope_defaults_to_tracked() {
        assert_eq!(Stash::new().scope, Scope::Tracked);
    }
}
