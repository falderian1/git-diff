//! Application state and key handling.
//!
//! Deliberately a plain struct with plain methods: no global state, no interior
//! mutability, so the headless `--frame` path and the interactive loop drive
//! exactly the same code.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::ListState;

use crate::cli::{Cli, Layout};
use crate::git::Repo;
use crate::git::repo::{Operation, RepoError};
use crate::git::status::{Counts, Entry, Kind, Snapshot};
use crate::term::theme::{self, Theme};

/// The four sections of the worktree view, in display order.
///
/// The order encodes a workflow: what is ready to commit, what still needs
/// staging, what needs resolving, what git does not track yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Staged,
    Changes,
    Conflicts,
    Untracked,
}

impl Group {
    pub const ALL: [Group; 4] = [
        Group::Staged,
        Group::Changes,
        Group::Conflicts,
        Group::Untracked,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Staged => "Staged",
            Self::Changes => "Changes",
            Self::Conflicts => "Conflicts",
            Self::Untracked => "Untracked",
        }
    }

    pub fn count(self, counts: Counts) -> usize {
        match self {
            Self::Staged => counts.staged,
            Self::Changes => counts.changes,
            Self::Conflicts => counts.conflicts,
            Self::Untracked => counts.untracked,
        }
    }
}

/// One line of the worktree view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// Section heading with its entry count.
    Header { group: Group, count: usize },
    /// An entry; `index` points into `Snapshot::entries`.
    Entry { index: usize },
}

pub struct App {
    pub repo: Repo,
    pub repo_name: String,
    pub snapshot: Snapshot,
    pub operation: Option<Operation>,
    pub depth: theme::ColorDepth,
    pub theme: Theme,
    pub layout: Layout,
    pub counts: Counts,
    pub rows: Vec<Row>,
    pub selected: usize,
    pub list_state: ListState,
    pub should_quit: bool,
    pub notice: Option<String>,
}

impl App {
    pub fn new(repo: Repo, cli: &Cli) -> Result<Self, RepoError> {
        let snapshot = repo.status()?;
        let depth = theme::detect(cli.color);
        let mut app = Self {
            repo_name: repo.name(),
            operation: repo.operation(),
            repo,
            snapshot,
            depth,
            theme: Theme::new(depth),
            layout: cli.layout,
            counts: Counts::default(),
            rows: Vec::new(),
            selected: 0,
            list_state: ListState::default(),
            should_quit: false,
            notice: None,
        };
        app.rebuild();
        Ok(app)
    }

    /// Re-read the worktree. Selection stays on the same path when it still
    /// exists, otherwise on the nearest row — a background refresh must not
    /// yank the cursor away from what the user is looking at.
    pub fn refresh(&mut self) -> Result<(), RepoError> {
        let previous = self.selected_path().map(str::to_owned);
        self.snapshot = self.repo.status()?;
        self.operation = self.repo.operation();
        self.rebuild();
        if let Some(path) = previous {
            let found = self.rows.iter().position(|row| {
                matches!(row, Row::Entry { index } if self.snapshot.entries[*index].path == path)
            });
            if let Some(index) = found {
                self.selected = index;
                self.list_state.select(Some(index));
            }
        }
        Ok(())
    }

    fn rebuild(&mut self) {
        self.counts = self.snapshot.counts();
        let mut rows = Vec::new();
        for group in Group::ALL {
            let count = group.count(self.counts);
            if count == 0 {
                continue;
            }
            rows.push(Row::Header { group, count });
            for (index, entry) in self.snapshot.entries.iter().enumerate() {
                if belongs(entry, group) {
                    rows.push(Row::Entry { index });
                }
            }
        }
        self.rows = rows;

        if self.rows.is_empty() {
            self.selected = 0;
            self.list_state.select(None);
            return;
        }
        let first_entry = self
            .rows
            .iter()
            .position(|row| matches!(row, Row::Entry { .. }))
            .unwrap_or(0);
        // The cursor must land on an entry, never on a group header: headers are
        // not selectable, and starting on one makes `k`/PageUp dead at the top.
        let on_entry = matches!(self.rows.get(self.selected), Some(Row::Entry { .. }));
        if !on_entry {
            self.selected = first_entry;
        }
        self.list_state.select(Some(self.selected));
    }

    pub fn selected_entry(&self) -> Option<&Entry> {
        match self.rows.get(self.selected) {
            Some(Row::Entry { index }) => self.snapshot.entries.get(*index),
            _ => None,
        }
    }

    fn selected_path(&self) -> Option<&str> {
        self.selected_entry().map(|entry| entry.path.as_str())
    }

    /// Handle one key press. Returns `true` if the screen needs a redraw.
    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        self.notice = None;

        if ctrl && matches!(key.code, KeyCode::Char('c')) {
            self.should_quit = true;
            return true;
        }

        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.should_quit = true,
            KeyCode::Char('j') | KeyCode::Down => self.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_selection(-1),
            KeyCode::Char('g') | KeyCode::Home => self.select_edge(false),
            KeyCode::Char('G') | KeyCode::End => self.select_edge(true),
            KeyCode::PageDown => self.move_selection(10),
            KeyCode::PageUp => self.move_selection(-10),
            KeyCode::Char('r') => {
                if let Err(err) = self.refresh() {
                    self.notice = Some(format!("refresh failed: {err}"));
                }
            }
            KeyCode::Char('t') => {
                self.layout = match self.layout {
                    Layout::Flat => Layout::Tree,
                    Layout::Tree => Layout::Flat,
                };
                if self.layout == Layout::Tree {
                    self.notice = Some("tree view arrives in M1 — flat for now".to_owned());
                }
            }
            KeyCode::Char(' ') => {
                self.notice = Some("staging arrives in M2".to_owned());
            }
            KeyCode::Char('/') => {
                self.notice = Some("search arrives in M3".to_owned());
            }
            _ => return false,
        }
        true
    }

    fn move_selection(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let mut index = self.selected as isize;
        loop {
            index += delta;
            if index < 0 || index as usize >= self.rows.len() {
                return;
            }
            if matches!(self.rows[index as usize], Row::Entry { .. }) {
                self.selected = index as usize;
                self.list_state.select(Some(self.selected));
                return;
            }
        }
    }

    fn select_edge(&mut self, last: bool) {
        let position = if last {
            self.rows
                .iter()
                .rposition(|row| matches!(row, Row::Entry { .. }))
        } else {
            self.rows
                .iter()
                .position(|row| matches!(row, Row::Entry { .. }))
        };
        if let Some(index) = position {
            self.selected = index;
            self.list_state.select(Some(index));
        }
    }
}

fn belongs(entry: &Entry, group: Group) -> bool {
    match group {
        Group::Staged => entry.staged(),
        Group::Changes => entry.unstaged(),
        Group::Conflicts => entry.kind == Kind::Unmerged,
        Group::Untracked => entry.kind == Kind::Untracked,
    }
}
