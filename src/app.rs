//! Application state and key handling.
//!
//! Deliberately a plain struct with plain methods: no global state, no interior
//! mutability, so the headless `--frame` path and the interactive loop drive
//! exactly the same code.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::ListState;

use crate::cli::{Cli, Layout};
use crate::diff::unified::{FilePatch, LineKind};
use crate::diff::view::{self, Layout as DiffLayout, Model, Row as DiffRow};
use crate::git::Repo;
use crate::git::repo::{Operation, RepoError};
use crate::git::status::{Counts, Entry, Kind, Snapshot};
use crate::syntax::{self, PatchStyles};
use crate::term::theme::{self, Theme};

/// Context lines around a hunk. The aligned view asks git for the whole file
/// instead of reading the file itself: one source of truth for content,
/// renames and normalisation.
const CONTEXT: u32 = 3;
const ALIGNED_CONTEXT: u32 = 100_000;

/// Which pane receives keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Worktree,
    Diff,
}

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

/// One file's diff, plus everything needed to draw and navigate it.
pub struct DiffState {
    pub path: String,
    pub staged: bool,
    pub patch: FilePatch,
    pub model: Model,
    pub styles: PatchStyles,
    /// Cursor row inside `model`.
    pub row: usize,
    /// First visible row. Shared by split and aligned because they are one
    /// model; stacked has different rows but the same invariant.
    pub offset: usize,
    /// First visible column (characters, not bytes).
    pub pan: usize,
    pub query: Option<String>,
    pub searching: bool,
    pub added: usize,
    pub deleted: usize,
}

impl DiffState {
    /// Replace the "nothing to show" placeholder line, if that is all the model
    /// has. Used to explain *why* there is nothing (an untracked file, say)
    /// instead of the generic parser message.
    pub fn set_note(&mut self, note: &str) {
        if self.model.rows.len() == 1
            && let Some(row) = self.model.rows.first_mut()
            && matches!(row, crate::diff::view::Row::Note(_))
        {
            *row = crate::diff::view::Row::Note(note.to_owned());
        }
    }

    pub fn new(path: String, staged: bool, patch: FilePatch, layout: DiffLayout) -> Self {
        let model = view::build(&patch, layout);
        let styles = syntax::highlight(&patch, true);
        let added = patch
            .hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .filter(|line| line.kind == LineKind::Add)
            .count();
        let deleted = patch
            .hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .filter(|line| line.kind == LineKind::Del)
            .count();
        let row = model.first_content_row();
        Self {
            path,
            staged,
            patch,
            model,
            styles,
            row,
            offset: 0,
            pan: 0,
            query: None,
            searching: false,
            added,
            deleted,
        }
    }

    pub fn ensure_visible(&mut self, height: usize) {
        if height == 0 {
            return;
        }
        if self.row < self.offset {
            self.offset = self.row;
        } else if self.row >= self.offset + height {
            self.offset = self.row + 1 - height;
        }
        self.offset = self.offset.min(self.model.len().saturating_sub(height));
    }

    pub fn visible_rows(&self, height: usize) -> std::ops::Range<usize> {
        let end = (self.offset + height).min(self.model.len());
        self.offset..end
    }

    pub fn gutter_width(&self) -> usize {
        let widest = self
            .model
            .rows
            .iter()
            .filter_map(DiffRow::side)
            .filter_map(|side| side.no)
            .max()
            .unwrap_or(1);
        widest.to_string().len().max(3)
    }

    /// Move the cursor, clamped to the model. Headers are jumpable here: `n`
    /// and `p` land on them deliberately.
    pub fn move_row(&mut self, delta: isize) {
        if self.model.is_empty() {
            return;
        }
        let last = self.model.len() - 1;
        let next = (self.row as isize + delta).clamp(0, last as isize);
        self.row = next as usize;
    }

    pub fn jump_to(&mut self, row: usize) {
        if !self.model.is_empty() {
            self.row = row.min(self.model.len() - 1);
        }
    }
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
    pub focus: Focus,
    /// Set by `--no-syntax`; also implied by a build without the feature.
    pub no_syntax: bool,
    pub diff: Option<DiffState>,
    pub diff_layout: DiffLayout,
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
            focus: Focus::Worktree,
            no_syntax: cli.no_syntax,
            diff: None,
            diff_layout: DiffLayout::default(),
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
        // An open diff may be stale now; keep it on screen but re-read it.
        if let Some(open) = self
            .diff
            .as_ref()
            .map(|diff| (diff.path.clone(), diff.staged))
        {
            self.load_diff(open.0, open.1);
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

    /// Which side of the index to show for the selected entry: the working tree
    /// when it has unstaged changes (that is what the user is editing), the
    /// index otherwise.
    fn selected_staged_side(&self) -> bool {
        self.selected_entry()
            .map(|entry| entry.staged() && !entry.unstaged())
            .unwrap_or(false)
    }

    pub fn open_selected(&mut self) {
        let Some(path) = self.selected_path().map(str::to_owned) else {
            self.notice = Some("nothing selected".to_owned());
            return;
        };
        let staged = self.selected_staged_side();
        self.load_diff(path, staged);
    }

    pub fn load_diff(&mut self, path: String, staged: bool) {
        let context = match self.diff_layout {
            DiffLayout::Aligned => ALIGNED_CONTEXT,
            _ => CONTEXT,
        };
        match self.repo.diff(&path, staged, context) {
            Ok(patch) => {
                let untracked = self
                    .snapshot
                    .entries
                    .iter()
                    .any(|entry| entry.path == path && entry.kind == Kind::Untracked);
                let mut state = DiffState::new(path, staged, patch, self.diff_layout);
                if self.no_syntax {
                    state.styles = syntax::PatchStyles::default();
                }
                if untracked {
                    state.set_note("untracked file — its content appears here once staged (M2)");
                }
                self.diff = Some(state);
                self.focus = Focus::Diff;
            }
            Err(err) => {
                self.notice = Some(format!("could not read diff: {err}"));
            }
        }
    }

    /// Re-read the open diff with the current layout, keeping the cursor row.
    fn reload_diff(&mut self) {
        let Some((path, staged, row)) = self
            .diff
            .as_ref()
            .map(|diff| (diff.path.clone(), diff.staged, diff.row))
        else {
            return;
        };
        let context = match self.diff_layout {
            DiffLayout::Aligned => ALIGNED_CONTEXT,
            _ => CONTEXT,
        };
        if let Ok(patch) = self.repo.diff(&path, staged, context) {
            let mut state = DiffState::new(path, staged, patch, self.diff_layout);
            if self.no_syntax {
                state.styles = syntax::PatchStyles::default();
            }
            state.row = row.min(state.model.len().saturating_sub(1));
            self.diff = Some(state);
        }
    }

    /// Handle one key press. Returns `true` if the screen needs a redraw.
    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        self.notice = None;

        if ctrl && matches!(key.code, KeyCode::Char('c')) {
            self.should_quit = true;
            return true;
        }

        if self.diff.as_ref().is_some_and(|diff| diff.searching) {
            return self.handle_search_key(key);
        }

        match self.focus {
            Focus::Worktree => self.handle_worktree_key(key, ctrl),
            Focus::Diff => self.handle_diff_key(key, ctrl),
        }
    }

    fn handle_worktree_key(&mut self, key: KeyEvent, _ctrl: bool) -> bool {
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.should_quit = true,
            KeyCode::Char('j') | KeyCode::Down => self.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_selection(-1),
            KeyCode::Char('g') | KeyCode::Home => self.select_edge(false),
            KeyCode::Char('G') | KeyCode::End => self.select_edge(true),
            KeyCode::PageDown => self.move_selection(10),
            KeyCode::PageUp => self.move_selection(-10),
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right | KeyCode::Tab => {
                self.open_selected();
            }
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
                    self.notice = Some("tree view arrives in M4 — flat for now".to_owned());
                }
            }
            KeyCode::Char(' ') => {
                self.notice = Some("staging arrives in M2".to_owned());
            }
            KeyCode::Char('/') => {
                self.notice = Some("worktree search arrives in M3".to_owned());
            }
            _ => return false,
        }
        true
    }

    fn handle_diff_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        if self.diff.is_none() {
            self.focus = Focus::Worktree;
            return true;
        }
        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Esc | KeyCode::Char('h') | KeyCode::Left | KeyCode::Backspace => {
                self.focus = Focus::Worktree;
            }
            KeyCode::Char('j') | KeyCode::Down => self.diff_move(1),
            KeyCode::Char('k') | KeyCode::Up => self.diff_move(-1),
            KeyCode::PageDown => self.diff_move(10),
            KeyCode::PageUp => self.diff_move(-10),
            KeyCode::Char('g') | KeyCode::Home => self.diff_jump(0),
            KeyCode::Char('G') | KeyCode::End => {
                let last = self
                    .diff
                    .as_ref()
                    .map_or(0, |diff| diff.model.len().saturating_sub(1));
                self.diff_jump(last);
            }
            KeyCode::Char('d') if ctrl => self.diff_move(crate::ui::diff::HALF_PAGE as isize),
            KeyCode::Char('u') if ctrl => self.diff_move(-(crate::ui::diff::HALF_PAGE as isize)),
            KeyCode::Char('n') => self.diff_next(),
            KeyCode::Char('p') => self.diff_previous_hunk(),
            KeyCode::Char('|') => {
                self.diff_layout = self.diff_layout.next();
                self.reload_diff();
            }
            KeyCode::Char('+') | KeyCode::Char('=') => self.diff_pan(-4),
            KeyCode::Char('-') => self.diff_pan(4),
            KeyCode::Char('/') => {
                if let Some(diff) = self.diff.as_mut() {
                    diff.searching = true;
                    diff.query = Some(String::new());
                }
            }
            KeyCode::Char('r') => self.reload_diff(),
            KeyCode::Char(' ') => {
                self.notice = Some("hunk staging arrives in M2".to_owned());
            }
            KeyCode::Char('v') => {
                self.notice = Some("visual line selection arrives in M2".to_owned());
            }
            _ => return false,
        }
        true
    }

    fn diff_move(&mut self, delta: isize) {
        if let Some(diff) = self.diff.as_mut() {
            diff.move_row(delta);
        }
    }

    fn diff_jump(&mut self, row: usize) {
        if let Some(diff) = self.diff.as_mut() {
            diff.jump_to(row);
        }
    }

    fn diff_pan(&mut self, delta: isize) {
        if let Some(diff) = self.diff.as_mut() {
            diff.pan = (diff.pan as isize + delta).max(0) as usize;
        }
    }

    fn diff_next(&mut self) {
        let Some(diff) = self.diff.as_mut() else {
            return;
        };
        match diff.query.clone() {
            Some(query) => {
                if let Some(row) = diff.model.find(&query, diff.row + 1) {
                    diff.jump_to(row);
                }
            }
            None => {
                if let Some(row) = diff.model.next_hunk(diff.row) {
                    diff.jump_to(row);
                }
            }
        }
    }

    fn diff_previous_hunk(&mut self) {
        let Some(diff) = self.diff.as_mut() else {
            return;
        };
        if let Some(row) = diff.model.previous_hunk(diff.row.saturating_sub(1)) {
            diff.jump_to(row);
        }
    }

    fn handle_search_key(&mut self, key: KeyEvent) -> bool {
        let Some(diff) = self.diff.as_mut() else {
            return false;
        };
        match key.code {
            KeyCode::Esc => {
                diff.searching = false;
                diff.query = None;
            }
            KeyCode::Enter => {
                diff.searching = false;
                if let Some(query) = diff.query.clone()
                    && let Some(row) = diff.model.find(&query, diff.row + 1)
                {
                    diff.jump_to(row);
                }
            }
            KeyCode::Backspace => {
                if let Some(query) = diff.query.as_mut() {
                    query.pop();
                }
            }
            KeyCode::Char(ch) => {
                if let Some(query) = diff.query.as_mut() {
                    query.push(ch);
                }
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
