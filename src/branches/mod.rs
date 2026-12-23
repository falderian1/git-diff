//! The branches place: local branches, remote-tracking branches and tags in one
//! screen, plus the state that decides which row is selected.
//!
//! As in `history`, nothing here draws. The renderer is a pure function of this
//! state, and headless key replay asserts on what a user would see after real
//! git calls.

use crate::git::refs::{Branch, Refs, RemoteBranch, Tag};
use crate::git::repo::Repo;

/// The three sections of the pane, cycled with `tab`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Local,
    Remotes,
    Tags,
}

impl Section {
    pub const ALL: [Section; 3] = [Section::Local, Section::Remotes, Section::Tags];

    pub fn title(self) -> &'static str {
        match self {
            Self::Local => "Local",
            Self::Remotes => "Remotes",
            Self::Tags => "Tags",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Local => Self::Remotes,
            Self::Remotes => Self::Tags,
            Self::Tags => Self::Local,
        }
    }

    pub fn previous(self) -> Self {
        match self {
            Self::Local => Self::Tags,
            Self::Remotes => Self::Local,
            Self::Tags => Self::Remotes,
        }
    }
}

/// The branches place's data and cursor.
pub struct Branches {
    pub refs: Refs,
    pub section: Section,
    /// Cursor within the current section.
    pub selected: usize,
    /// First visible row of the current section.
    pub offset: usize,
    /// Why the last load failed, shown in the pane rather than swallowed.
    pub error: Option<String>,
    /// Case-insensitive substring of the name, typed after `/`.
    pub filter: String,
    /// Indices into the current section that survive the filter, in order. The
    /// cursor and the offset count rows of *this* list, never `refs`, so a
    /// narrowed list cannot point at a name it does not show.
    visible: Vec<usize>,
}

impl Default for Branches {
    fn default() -> Self {
        Self::new()
    }
}

impl Branches {
    pub fn new() -> Self {
        Self {
            refs: Refs::default(),
            section: Section::Local,
            selected: 0,
            offset: 0,
            error: None,
            filter: String::new(),
            visible: Vec::new(),
        }
    }

    /// Rebuild the row list from the filter. Cheap enough to run on every
    /// keystroke and after every reload, and the only way `visible` is written.
    pub fn refilter(&mut self) {
        let needle = self.filter.trim().to_lowercase();
        let visible: Vec<usize> = {
            let names: Vec<&str> = match self.section {
                Section::Local => self.refs.branches.iter().map(|b| b.name.as_str()).collect(),
                Section::Remotes => self.refs.remotes.iter().map(|r| r.name.as_str()).collect(),
                Section::Tags => self.refs.tags.iter().map(|t| t.name.as_str()).collect(),
            };
            names
                .iter()
                .enumerate()
                .filter(|(_, name)| needle.is_empty() || name.to_lowercase().contains(&needle))
                .map(|(index, _)| index)
                .collect()
        };
        self.visible = visible;
        self.clamp();
    }

    /// Replace the filter, keeping the cursor on the same name when it survives
    /// the new pattern.
    pub fn set_filter(&mut self, text: String) {
        let previous = self.selected_name().map(str::to_owned);
        self.filter = text;
        self.refilter();
        if let Some(name) = previous
            && let Some(index) = self.index_of(&name)
        {
            self.selected = index;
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

    /// Read every ref without touching UI state.
    pub fn fetch_refs(repo: &Repo) -> Result<Refs, String> {
        repo.refs().map_err(|err| err.to_string())
    }

    /// Install refs fetched on a worker thread, keeping the cursor on the same
    /// name when it still exists.
    pub fn apply_refs(&mut self, result: Result<Refs, String>) {
        let previous = self.selected_name().map(str::to_owned);
        match result {
            Ok(refs) => {
                self.refs = refs;
                self.error = None;
            }
            Err(err) => self.error = Some(err),
        }
        self.refilter();
        if let Some(name) = previous
            && let Some(index) = self.index_of(&name)
        {
            self.selected = index;
        }
        self.clamp();
    }

    /// Re-read every ref. Keeps the cursor on the same name when it still
    /// exists, so a checkout or a delete does not move the selection to a
    /// different branch under the user's fingers.
    pub fn reload(&mut self, repo: &Repo) {
        let result = Self::fetch_refs(repo);
        self.apply_refs(result);
    }

    /// Row index of a name in the narrowed list.
    fn index_of(&self, name: &str) -> Option<usize> {
        let raw = match self.section {
            Section::Local => self.refs.branches.iter().position(|b| b.name == name),
            Section::Remotes => self.refs.remotes.iter().position(|r| r.name == name),
            Section::Tags => self.refs.tags.iter().position(|t| t.name == name),
        }?;
        self.visible.iter().position(|index| *index == raw)
    }

    /// Jump to a named ref in a chosen section, clearing any old filter.
    pub fn jump_to(&mut self, section: Section, name: &str, height: usize) -> bool {
        self.section = section;
        self.filter.clear();
        self.refilter();
        if let Some(index) = self.index_of(name) {
            self.selected = index;
            self.ensure_visible(height);
            true
        } else {
            false
        }
    }

    /// Number of rows in the current section.
    pub fn len(&self) -> usize {
        self.visible.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn selected_branch(&self) -> Option<&Branch> {
        match self.section {
            Section::Local => self
                .visible
                .get(self.selected)
                .and_then(|i| self.refs.branches.get(*i)),
            _ => None,
        }
    }

    pub fn selected_remote(&self) -> Option<&RemoteBranch> {
        match self.section {
            Section::Remotes => self
                .visible
                .get(self.selected)
                .and_then(|i| self.refs.remotes.get(*i)),
            _ => None,
        }
    }

    pub fn selected_tag(&self) -> Option<&Tag> {
        match self.section {
            Section::Tags => self
                .visible
                .get(self.selected)
                .and_then(|i| self.refs.tags.get(*i)),
            _ => None,
        }
    }

    /// The name on the cursor row, whatever section it is in.
    pub fn selected_name(&self) -> Option<&str> {
        match self.section {
            Section::Local => self.selected_branch().map(|b| b.name.as_str()),
            Section::Remotes => self.selected_remote().map(|r| r.name.as_str()),
            Section::Tags => self.selected_tag().map(|t| t.name.as_str()),
        }
    }

    /// Oid of the cursor row, for the "create a tag here" prompt.
    pub fn selected_oid(&self) -> Option<&str> {
        match self.section {
            Section::Local => self.selected_branch().map(|b| b.oid.as_str()),
            Section::Remotes => self.selected_remote().map(|r| r.oid.as_str()),
            Section::Tags => self.selected_tag().map(|t| t.oid.as_str()),
        }
    }

    pub fn switch(&mut self, section: Section) {
        if self.section == section {
            return;
        }
        self.section = section;
        self.selected = 0;
        self.offset = 0;
        // The filter is per section: a pattern that matched a branch rarely
        // matches a tag, and carrying it over would show an empty list.
        self.filter.clear();
        self.refilter();
    }

    pub fn move_selection(&mut self, delta: isize, height: usize) {
        if self.is_empty() {
            return;
        }
        let last = self.len() - 1;
        let next = self.selected as isize + delta;
        self.selected = next.clamp(0, last as isize) as usize;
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

    pub fn select_edge(&mut self, end: bool, height: usize) {
        if self.is_empty() {
            return;
        }
        self.selected = if end { self.len() - 1 } else { 0 };
        self.ensure_visible(height);
    }

    pub fn ensure_visible(&mut self, height: usize) {
        let height = height.max(1);
        if self.selected < self.offset {
            self.offset = self.selected;
        } else if self.selected >= self.offset + height {
            self.offset = self.selected + 1 - height;
        }
        self.clamp();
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

    /// Remote names for the "push to which remote" choice; `origin` first when
    /// present, because that is what git would pick.
    pub fn remote_names(&self) -> &[String] {
        &self.refs.remote_names
    }

    /// The default remote for a push: the current branch's upstream remote when
    /// it has one, else `origin`, else the only remote there is.
    pub fn default_remote(&self) -> Option<&str> {
        if let Some(branch) = self.refs.head()
            && let Some(upstream) = &branch.upstream
        {
            let remote = upstream.split('/').next().unwrap_or(upstream);
            if self.refs.remote_names.iter().any(|name| name == remote) {
                return Some(remote);
            }
        }
        if self.refs.remote_names.iter().any(|name| name == "origin") {
            return Some("origin");
        }
        match self.refs.remote_names.as_slice() {
            [only] => Some(only.as_str()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(name: &str) -> Branch {
        Branch {
            name: name.to_owned(),
            oid: "0".repeat(40),
            head: false,
            upstream: None,
            ahead: 0,
            behind: 0,
            gone: false,
        }
    }

    #[test]
    fn sections_cycle_in_both_directions() {
        assert_eq!(Section::Local.next(), Section::Remotes);
        assert_eq!(Section::Remotes.next(), Section::Tags);
        assert_eq!(Section::Tags.next(), Section::Local);
        assert_eq!(Section::Local.previous(), Section::Tags);
        for section in Section::ALL {
            assert_eq!(section.next().previous(), section);
        }
    }

    #[test]
    fn switching_section_resets_the_cursor() {
        let mut branches = Branches::new();
        branches.refs.branches = vec![branch("a"), branch("b")];
        branches.selected = 1;
        branches.switch(Section::Tags);
        assert_eq!(branches.selected, 0);
        assert_eq!(branches.offset, 0);
        assert_eq!(branches.len(), 0);
    }

    #[test]
    fn selection_clamps_at_both_ends() {
        let mut branches = Branches::new();
        branches.refs.branches = vec![branch("a"), branch("b")];
        branches.refilter();
        branches.move_selection(-5, 10);
        assert_eq!(branches.selected, 0);
        branches.move_selection(9, 10);
        assert_eq!(branches.selected, 1);
    }

    #[test]
    fn the_filter_narrows_the_rows_and_the_cursor() {
        let mut branches = Branches::new();
        branches.refs.branches = (0..9)
            .map(|i| branch(&format!("feat/{i}")))
            .chain([branch("main")])
            .collect();
        branches.refilter();
        assert_eq!(branches.len(), 10);
        branches.set_filter("FEAT/1".to_owned());
        assert_eq!(branches.len(), 1);
        assert_eq!(branches.selected_name(), Some("feat/1"));
        // Clearing the filter brings everything back, cursor intact.
        branches.set_filter(String::new());
        assert_eq!(branches.len(), 10);
        assert_eq!(branches.selected_name(), Some("feat/1"));
        // A pattern that matches nothing leaves no row, and no panic.
        branches.set_filter("nothing".to_owned());
        assert!(branches.is_empty());
        assert_eq!(branches.selected_name(), None);
    }

    #[test]
    fn a_page_moves_the_window_and_not_only_the_cursor() {
        let mut branches = Branches::new();
        branches.refs.branches = (0..30).map(|i| branch(&format!("b{i}"))).collect();
        branches.refilter();
        branches.page_selection(1, 10);
        assert_eq!(branches.selected, 9);
        assert_eq!(branches.offset, 9, "the window never moved");
        branches.page_selection(-1, 10);
        assert_eq!(branches.selected, 0);
        assert_eq!(branches.offset, 0);
        // The last page stops at the end instead of scrolling past it.
        branches.page_selection(10, 10);
        assert_eq!(branches.selected, 29);
        assert_eq!(branches.offset, 20);
    }

    #[test]
    fn offset_follows_the_cursor() {
        let mut branches = Branches::new();
        branches.refs.branches = (0..20).map(|i| branch(&format!("b{i}"))).collect();
        branches.refilter();
        branches.selected = 15;
        branches.ensure_visible(5);
        assert_eq!(branches.offset, 11);
        branches.selected = 2;
        branches.ensure_visible(5);
        assert_eq!(branches.offset, 2);
    }

    #[test]
    fn reload_keeps_the_cursor_on_the_same_name() {
        let mut branches = Branches::new();
        branches.refs.branches = vec![branch("a"), branch("b"), branch("c")];
        branches.refilter();
        branches.selected = 1;
        assert_eq!(branches.selected_name(), Some("b"));
        // Simulate a reload that reorders: the name survives, the index does not.
        branches.refs.branches = vec![branch("c"), branch("b"), branch("a")];
        branches.refilter();
        if let Some(index) = branches.index_of("b") {
            branches.selected = index;
        }
        assert_eq!(branches.selected, 1);
        assert_eq!(branches.selected_name(), Some("b"));
    }

    #[test]
    fn default_remote_prefers_the_upstream_then_origin() {
        let mut branches = Branches::new();
        branches.refs.remote_names = vec!["upstream".to_owned(), "origin".to_owned()];
        assert_eq!(branches.default_remote(), Some("origin"));

        let mut head = branch("main");
        head.head = true;
        head.upstream = Some("upstream/main".to_owned());
        branches.refs.branches = vec![head];
        assert_eq!(branches.default_remote(), Some("upstream"));

        branches.refs.remote_names = vec!["solo".to_owned()];
        assert_eq!(branches.default_remote(), Some("solo"));
        branches.refs.remote_names.clear();
        assert_eq!(branches.default_remote(), None);
    }
}
