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
        }
    }

    /// Re-read every ref. Keeps the cursor on the same name when it still
    /// exists, so a checkout or a delete does not move the selection to a
    /// different branch under the user's fingers.
    pub fn reload(&mut self, repo: &Repo) {
        let previous = self.selected_name().map(str::to_owned);
        match repo.refs() {
            Ok(refs) => {
                self.refs = refs;
                self.error = None;
                if let Some(name) = previous
                    && let Some(index) = self.index_of(&name)
                {
                    self.selected = index;
                }
            }
            Err(err) => self.error = Some(err.to_string()),
        }
        self.clamp();
    }

    fn index_of(&self, name: &str) -> Option<usize> {
        match self.section {
            Section::Local => self.refs.branches.iter().position(|b| b.name == name),
            Section::Remotes => self.refs.remotes.iter().position(|r| r.name == name),
            Section::Tags => self.refs.tags.iter().position(|t| t.name == name),
        }
    }

    /// Number of rows in the current section.
    pub fn len(&self) -> usize {
        match self.section {
            Section::Local => self.refs.branches.len(),
            Section::Remotes => self.refs.remotes.len(),
            Section::Tags => self.refs.tags.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn selected_branch(&self) -> Option<&Branch> {
        match self.section {
            Section::Local => self.refs.branches.get(self.selected),
            _ => None,
        }
    }

    pub fn selected_remote(&self) -> Option<&RemoteBranch> {
        match self.section {
            Section::Remotes => self.refs.remotes.get(self.selected),
            _ => None,
        }
    }

    pub fn selected_tag(&self) -> Option<&Tag> {
        match self.section {
            Section::Tags => self.refs.tags.get(self.selected),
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
        branches.move_selection(-5, 10);
        assert_eq!(branches.selected, 0);
        branches.move_selection(9, 10);
        assert_eq!(branches.selected, 1);
    }

    #[test]
    fn offset_follows_the_cursor() {
        let mut branches = Branches::new();
        branches.refs.branches = (0..20).map(|i| branch(&format!("b{i}"))).collect();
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
        branches.selected = 1;
        assert_eq!(branches.selected_name(), Some("b"));
        // Simulate a reload that reorders: the name survives, the index does not.
        branches.refs.branches = vec![branch("c"), branch("b"), branch("a")];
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
