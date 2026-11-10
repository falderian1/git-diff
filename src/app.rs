//! Application state and key handling.
//!
//! Deliberately a plain struct with plain methods: no global state, no interior
//! mutability, so the headless `--frame` path and the interactive loop drive
//! exactly the same code.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::ListState;

use crate::cli::{Cli, Layout};
use crate::diff::patch::HunkSelection;
use crate::diff::unified::{FilePatch, LineKind};
use crate::diff::view::{self, Layout as DiffLayout, Model, Row as DiffRow};
use crate::git::Repo;
use crate::git::actions::ResetMode;
use crate::git::jobs::{Jobs, Op, Outcome};
use crate::git::repo::{Operation, RepoError};
use crate::git::status::{Counts, Entry, Kind, Snapshot};
use crate::git::watch::Watcher;
use crate::history::{FilterKind, History};
use crate::syntax::{self, PatchStyles};
use crate::term::theme::{self, Theme};
use crate::ui::commit::Composer;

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

/// One path in one section. The same file can appear twice (staged and
/// unstaged changes), and "stage" and "unstage" mean different things for the
/// two rows, so a mark is a (path, group) pair rather than a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub path: String,
    pub group: Group,
}

/// A destructive action waiting for its confirmation.
#[derive(Debug, Clone)]
pub enum Pending {
    Discard {
        tracked: Vec<String>,
        untracked: Vec<String>,
    },
    /// Discard one hunk or line range: the patch is applied in reverse to the
    /// working tree, so it is built here and only *applied* on confirmation.
    DiscardPatch {
        patch: String,
    },
    /// `git reset --soft HEAD~1` — keeps the changes staged.
    UndoCommit,
    /// A reset to an older commit. `mode` decides how much is discarded, which
    /// is why `Hard` is the one that asks for the sha to be typed.
    Reset {
        mode: ResetMode,
        rev: String,
    },
    /// Leave the current branch and check out a commit.
    CheckoutCommit(String),
    CherryPick(String),
    /// Revert a commit by creating its inverse on the current branch.
    Revert(String),
}

impl Pending {
    pub fn describe(&self) -> String {
        match self {
            Self::Discard { tracked, untracked } => {
                let count = tracked.len() + untracked.len();
                format!("discard {count} file{}", plural(count))
            }
            Self::DiscardPatch { .. } => "discard this change".to_owned(),
            Self::UndoCommit => "undo the last commit (keeps it staged)".to_owned(),
            Self::Reset { mode, rev } => {
                format!(
                    "reset --{} to {}",
                    mode.as_str(),
                    crate::history::short(rev)
                )
            }
            Self::CheckoutCommit(oid) => {
                format!(
                    "leave this branch and check out {}",
                    crate::history::short(oid)
                )
            }
            Self::CherryPick(oid) => format!("cherry-pick {}", crate::history::short(oid)),
            Self::Revert(oid) => format!("revert {}", crate::history::short(oid)),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Confirm {
    /// Second press of the same key. Cheaper than typing a path, and enough for
    /// a tracked file whose content is recoverable from the index.
    Again {
        pending: Pending,
        key: KeyCode,
        ctrl: bool,
        hint: String,
    },
    /// Untracked files have no copy anywhere: deleting them is the one action
    /// that cannot be undone, so the name must be typed.
    Typed {
        pending: Pending,
        expected: String,
        typed: String,
    },
}

/// A one-line text prompt: filters, branch names, tag names.
pub struct Prompt {
    pub kind: PromptKind,
    pub title: &'static str,
    pub hint: &'static str,
    pub value: String,
}

/// What a prompt will do with the text it collects.
pub enum PromptKind {
    Filter(FilterKind),
    Branch { at: String },
    Tag { at: String },
}

/// The reset menu: one key chooses how much of the worktree survives.
pub struct ResetMenu {
    pub oid: String,
}

/// Everything that takes over the screen or the key map.
pub enum Overlay {
    Composer(Composer),
    Confirm(Confirm),
    Jobs,
    Prompt(Prompt),
    Reset(ResetMenu),
}

/// Which place the app is showing: the two keys out of five that exist so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Changes,
    History,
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
    /// Replaces the "staged / unstaged" label in the pane header; the history
    /// inspector uses it to say which commit the patch came from.
    pub subtitle: Option<String>,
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
    /// Row the line selection was anchored at (`v`), while it is active.
    pub visual: Option<usize>,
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
        let styles = PatchStyles::new(&patch, true);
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
            subtitle: None,
            patch,
            model,
            styles,
            row,
            offset: 0,
            pan: 0,
            query: None,
            searching: false,
            visual: None,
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
    pub place: Place,
    pub history: History,
    /// Rows the history list can show, written by the renderer and read by the
    /// key handler: paging and cursor clamping both need it.
    pub history_height: usize,
    /// Set by `--no-syntax`; also implied by a build without the feature.
    pub no_syntax: bool,
    pub diff: Option<DiffState>,
    pub diff_layout: DiffLayout,
    /// Marked rows for a bulk action. A mark carries its group because the same
    /// path can appear twice with opposite meanings.
    pub marked: Vec<Mark>,
    /// Row the mark range extends from, set by the first `m`.
    pub mark_anchor: Option<usize>,
    /// Writes run one at a time, off the UI thread, and are logged.
    pub jobs: Jobs,
    /// `None` when the platform refuses to watch (or the tree is too big):
    /// auto-refresh then simply does not happen and `r` still works.
    pub watch: Option<Watcher>,
    pub overlay: Option<Overlay>,
    /// The draft of a commit that has not landed yet, so a rejected commit can
    /// put the user's text back instead of dropping it.
    retry_composer: Option<Composer>,
    /// Headless replay (`--frame`) has no event loop, so jobs run inline and the
    /// frame shows the real result instead of a spinners.
    pub synchronous: bool,
    pub should_quit: bool,
    pub notice: Option<String>,
}

impl App {
    pub fn new(repo: Repo, cli: &Cli) -> Result<Self, RepoError> {
        let snapshot = repo.status()?;
        let depth = theme::detect(cli.color);
        let (watch, watch_failed) = match Watcher::new(repo.workdir()) {
            Ok(watch) => (Some(watch), false),
            Err(_) => (None, true),
        };
        let jobs = Jobs::new(repo.clone());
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
            place: Place::Changes,
            history: History::new(),
            history_height: 1,
            no_syntax: cli.no_syntax,
            diff: None,
            diff_layout: DiffLayout::default(),
            marked: Vec::new(),
            mark_anchor: None,
            jobs,
            watch,
            overlay: None,
            retry_composer: None,
            synchronous: cli.frame,
            should_quit: false,
            notice: None,
        };
        app.rebuild();
        if watch_failed {
            app.notice = Some(
                "no filesystem watch — the list refreshes on r instead of by itself".to_owned(),
            );
        }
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
        // An open diff may be stale now; re-read it without moving the cursor
        // or the focus, because `r` is a refresh, not a navigation.
        if self.diff.is_some() {
            self.reload_diff();
        }
        self.prune_marks();
        Ok(())
    }

    /// Refresh without the side effects of a user-initiated one: no diff is
    /// opened or re-focused, and the cursor stays on a row that still exists.
    pub fn refresh_quiet(&mut self) -> Result<(), RepoError> {
        self.snapshot = self.repo.status()?;
        self.operation = self.repo.operation();
        self.rebuild();
        self.prune_marks();
        if self.diff.is_some() {
            self.reload_diff();
            if let Some(note) = self.clean_note()
                && let Some(diff) = self.diff.as_mut()
            {
                diff.set_note(&note);
            }
        }
        Ok(())
    }

    /// A file whose changes have all been staged no longer has a diff; say so
    /// instead of leaving a stale "no textual changes" line.
    fn clean_note(&self) -> Option<String> {
        let diff = self.diff.as_ref()?;
        let staged = diff.staged;
        let has_side = self.snapshot.entries.iter().any(|entry| {
            entry.path == diff.path
                && if staged {
                    entry.staged()
                } else {
                    entry.unstaged()
                }
        });
        (!has_side).then(|| {
            if staged {
                "nothing staged for this file any more".to_owned()
            } else {
                "no unstaged changes left in this file".to_owned()
            }
        })
    }

    /// Run the queue and the watcher once. Returns `true` when the screen
    /// changed and needs a redraw.
    pub fn tick(&mut self) -> bool {
        let outcomes = self.jobs.pump();
        let finished = !outcomes.is_empty();
        self.after_jobs(outcomes);
        let busy = self.jobs.busy();
        let watched = self.watch.as_ref().is_some_and(|watch| watch.changed())
            && self.refresh_quiet().is_ok();
        // `finished` matters on its own: a write that failed changes no file, so
        // without it the error would sit unpainted until the next keypress.
        finished || busy || watched
    }

    fn after_jobs(&mut self, outcomes: Vec<Outcome>) {
        if outcomes.is_empty() {
            return;
        }
        let mut message = None;
        for outcome in outcomes {
            if outcome.label.starts_with("commit") {
                // The commit outcome decides whether the draft is still needed.
                if outcome.result.is_ok() {
                    self.retry_composer = None;
                } else if let Some(draft) = self.retry_composer.take() {
                    self.overlay = Some(Overlay::Composer(draft));
                }
            }
            match outcome.result {
                Ok(detail) => message = Some(detail),
                Err(err) => {
                    self.notice = Some(err);
                    message = None;
                }
            }
        }
        if let Err(err) = self.refresh_quiet() {
            self.notice = Some(format!("refresh failed: {err}"));
            return;
        }
        if self.place == Place::History {
            // A commit, checkout or reset rewrites what the log shows.
            self.history.reload(&self.repo);
        }
        if self.notice.is_none() {
            self.notice = message.filter(|text| !text.is_empty());
        }
    }

    /// Queue a write. Headless replay has no event loop to run the worker, so
    /// there it executes inline and the printed frame is the real result.
    fn submit(&mut self, op: Op) {
        if self.synchronous {
            let outcomes = self.jobs.run_blocking(op);
            self.after_jobs(outcomes);
        } else {
            self.jobs.submit(op);
        }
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
        let Some((path, staged, row, offset, pan, query, searching, visual)) =
            self.diff.as_ref().map(|diff| {
                (
                    diff.path.clone(),
                    diff.staged,
                    diff.row,
                    diff.offset,
                    diff.pan,
                    diff.query.clone(),
                    diff.searching,
                    diff.visual,
                )
            })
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
            let last = state.model.len().saturating_sub(1);
            state.row = row.min(last);
            state.offset = offset.min(state.row);
            state.pan = pan;
            state.query = query;
            state.searching = searching;
            state.visual = visual.map(|anchor| anchor.min(last));
            self.diff = Some(state);
        }
    }

    /// Refuse to leave while a write is in flight: the process exiting under a
    /// `git apply` is how an index ends up half-written. `ctrl-c` still forces
    /// it, because a stuck child must never trap the terminal.
    fn request_quit(&mut self) {
        if self.jobs.busy() {
            self.notice =
                Some("a write is running — wait for it, or ctrl-k cancels what is queued".into());
            return;
        }
        self.should_quit = true;
    }

    /// Handle one key press. Returns `true` if the screen needs a redraw.
    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        self.notice = None;

        if ctrl && matches!(key.code, KeyCode::Char('c')) {
            // Inside the composer, ctrl-c throws away the draft, not the app:
            // a half-typed commit message is not worth an accidental exit.
            if matches!(self.overlay, Some(Overlay::Composer(_))) {
                self.overlay = None;
                return true;
            }
            self.request_quit();
            return true;
        }

        if self.overlay.is_some() {
            return match self.overlay {
                Some(Overlay::Composer(_)) => self.handle_composer_key(key),
                Some(Overlay::Confirm(_)) => self.handle_confirm_key(key),
                Some(Overlay::Jobs) => self.handle_jobs_key(key, ctrl),
                Some(Overlay::Prompt(_)) => self.handle_prompt_key(key, ctrl),
                Some(Overlay::Reset(_)) => self.handle_reset_key(key),
                None => false,
            };
        }

        // A search box swallows digits: `1` in a query is a character, not a
        // request to change place.
        if self.place == Place::Changes && self.diff.as_ref().is_some_and(|diff| diff.searching) {
            return self.handle_search_key(key);
        }

        // Places are switched from anywhere: they are navigation, not a mode
        // inside a pane.
        match key.code {
            KeyCode::Char('1') => {
                self.enter_place(Place::Changes);
                return true;
            }
            KeyCode::Char('2') => {
                self.enter_place(Place::History);
                return true;
            }
            _ => {}
        }

        if self.place == Place::History {
            return self.handle_history_key(key, ctrl);
        }

        match self.focus {
            Focus::Worktree => self.handle_worktree_key(key, ctrl),
            Focus::Diff => self.handle_diff_key(key, ctrl),
        }
    }

    fn handle_worktree_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        match key.code {
            // Control combinations first: `ctrl-k` must not fall through to the
            // plain `k` arm below.
            KeyCode::Char('k') if ctrl => self.cancel_jobs(),
            KeyCode::Char('z') if ctrl => self.request_undo_commit(),
            KeyCode::F(2) => self.overlay = Some(Overlay::Jobs),
            KeyCode::Char('q') | KeyCode::Esc => self.request_quit(),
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
            KeyCode::Char(' ') => self.stage_selection(),
            KeyCode::Char('m') => self.toggle_mark(),
            // Shift-J/K extends the mark range; plain j/k only moves.
            KeyCode::Char('J') => self.extend_marks(1),
            KeyCode::Char('K') => self.extend_marks(-1),
            KeyCode::Char('x') => self.discard_selection(),
            KeyCode::Char('c') => self.open_composer(false),
            KeyCode::Char('a') => self.open_composer(true),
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
            KeyCode::Char('q') => self.request_quit(),
            KeyCode::Esc | KeyCode::Char('h') | KeyCode::Left | KeyCode::Backspace => {
                // Esc leaves line-selection mode before it leaves the pane: one
                // key, one level back.
                if self.diff.as_ref().is_some_and(|diff| diff.visual.is_some()) {
                    if let Some(diff) = self.diff.as_mut() {
                        diff.visual = None;
                    }
                } else {
                    self.focus = Focus::Worktree;
                }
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
                if self.diff.as_ref().is_some_and(|diff| diff.visual.is_some()) {
                    self.stage_visual();
                } else {
                    self.stage_hunk();
                }
            }
            KeyCode::Char('v') => self.toggle_visual(),
            KeyCode::Char('d') => self.discard_visual(),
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

    // ---- selection and bulk actions -----------------------------------

    /// The rows a bulk action applies to: the marks when there are any,
    /// otherwise the row under the cursor.
    pub fn selection(&self) -> Vec<Mark> {
        if !self.marked.is_empty() {
            return self.marked.clone();
        }
        self.cursor_mark().into_iter().collect()
    }

    /// Which section a row belongs to: the nearest header above it.
    pub fn group_at(&self, row: usize) -> Option<Group> {
        if self.rows.is_empty() {
            return None;
        }
        let row = row.min(self.rows.len() - 1);
        self.rows[..=row].iter().rev().find_map(|row| match row {
            Row::Header { group, .. } => Some(*group),
            Row::Entry { .. } => None,
        })
    }

    pub fn toggle_mark(&mut self) {
        let Some(mark) = self.cursor_mark() else {
            return;
        };
        match self.marked.iter().position(|existing| *existing == mark) {
            Some(index) => {
                self.marked.remove(index);
                if self.marked.is_empty() {
                    self.mark_anchor = None;
                }
            }
            None => {
                self.marked.push(mark);
                self.mark_anchor = Some(self.selected);
            }
        }
    }

    /// The (path, group) of the row under the cursor.
    fn cursor_mark(&self) -> Option<Mark> {
        let Some(Row::Entry { index }) = self.rows.get(self.selected) else {
            return None;
        };
        let group = self.group_at(self.selected)?;
        Some(Mark {
            path: self.snapshot.entries.get(*index)?.path.clone(),
            group,
        })
    }

    fn clear_marks(&mut self) {
        self.marked.clear();
        self.mark_anchor = None;
    }

    /// Drop marks whose row disappeared (it was staged, committed or reverted).
    fn prune_marks(&mut self) {
        let marks = std::mem::take(&mut self.marked);
        self.marked = marks
            .into_iter()
            .filter(|mark| {
                self.snapshot
                    .entries
                    .iter()
                    .any(|entry| entry.path == mark.path && belongs(entry, mark.group))
            })
            .collect();
        if self.marked.is_empty() {
            self.mark_anchor = None;
        }
    }

    pub fn stage_selection(&mut self) {
        let mut stage = Vec::new();
        let mut unstage = Vec::new();
        let mut unmerged = None;
        for mark in self.selection() {
            // `git add` on an unmerged path drops the conflict entries and
            // stages the file with its `<<<<<<<` markers in place — a bogus
            // "resolution". Resolving is M5's job.
            if self
                .snapshot
                .entries
                .iter()
                .any(|entry| entry.path == mark.path && entry.kind == Kind::Unmerged)
            {
                unmerged = Some(mark.path.clone());
                continue;
            }
            let target = if mark.group == Group::Staged {
                &mut unstage
            } else {
                &mut stage
            };
            if !target.contains(&mark.path) {
                target.push(mark.path);
            }
        }
        if let Some(path) = unmerged {
            self.notice = Some(format!("{path} is unmerged — resolve it first"));
        }
        if stage.is_empty() && unstage.is_empty() {
            self.notice
                .get_or_insert_with(|| "nothing selected".to_owned());
            return;
        }
        self.clear_marks();
        if !stage.is_empty() {
            self.submit(Op::Stage(stage));
        }
        if !unstage.is_empty() {
            self.submit(Op::Unstage(unstage));
        }
    }

    pub fn discard_selection(&mut self) {
        let mut tracked: Vec<String> = Vec::new();
        let mut untracked: Vec<String> = Vec::new();
        let mut unmerged = None;
        for mark in self.selection() {
            let entry = self
                .snapshot
                .entries
                .iter()
                .find(|entry| entry.path == mark.path);
            if entry.is_some_and(|entry| entry.kind == Kind::Unmerged) {
                unmerged = Some(mark.path.clone());
                continue;
            }
            // A staged new file has no worktree copy to restore, and a `??`
            // entry is not in the index at all: both are decided by the group
            // the row lives in, not by the porcelain letter alone.
            let is_untracked = mark.group == Group::Untracked
                || entry.is_some_and(|entry| entry.kind == Kind::Untracked);
            let target = if is_untracked {
                &mut untracked
            } else {
                &mut tracked
            };
            if !target.contains(&mark.path) {
                target.push(mark.path);
            }
        }
        if let Some(path) = unmerged {
            self.notice = Some(format!("{path} is unmerged — resolve it first"));
        }
        if tracked.is_empty() && untracked.is_empty() {
            self.notice
                .get_or_insert_with(|| "nothing selected".to_owned());
            return;
        }
        let pending = Pending::Discard { tracked, untracked };
        self.overlay = Some(Overlay::Confirm(
            self.confirm_for(pending, KeyCode::Char('x')),
        ));
    }

    /// Untracked content exists nowhere else, so it needs the name typed;
    /// everything else is recoverable from the index and only needs a second
    /// press.
    fn confirm_for(&self, pending: Pending, key: KeyCode) -> Confirm {
        // `reset --hard` destroys worktree changes that no other copy holds, so
        // it is the one action in the history pane that asks for the sha.
        if let Pending::Reset {
            mode: ResetMode::Hard,
            rev,
        } = &pending
        {
            return Confirm::Typed {
                expected: crate::history::short(rev),
                pending,
                typed: String::new(),
            };
        }
        let untracked = match &pending {
            Pending::Discard { untracked, .. } => untracked.clone(),
            _ => Vec::new(),
        };
        if let Some(first) = untracked.first() {
            // Deleting several untracked files is not made safe by typing one of
            // their names, so a batch asks for the verb instead.
            let expected = if untracked.len() > 1 {
                "discard".to_owned()
            } else {
                std::path::Path::new(first)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| first.clone())
            };
            return Confirm::Typed {
                pending,
                expected,
                typed: String::new(),
            };
        }
        Confirm::Again {
            hint: format!("press the same key again to {}", pending.describe()),
            pending,
            key,
            ctrl: false,
        }
    }

    /// Extend the mark range from the anchor to the cursor.
    pub fn extend_marks(&mut self, delta: isize) {
        let anchor = match self.mark_anchor {
            Some(anchor) => anchor,
            None => {
                self.mark_anchor = Some(self.selected);
                self.selected
            }
        };
        self.move_selection(delta);
        let (start, end) = if anchor <= self.selected {
            (anchor, self.selected)
        } else {
            (self.selected, anchor)
        };
        for row in start..=end {
            let Some(Row::Entry { index }) = self.rows.get(row) else {
                continue;
            };
            let Some(group) = self.group_at(row) else {
                continue;
            };
            let mark = Mark {
                path: self.snapshot.entries[*index].path.clone(),
                group,
            };
            if !self.marked.contains(&mark) {
                self.marked.push(mark);
            }
        }
    }

    // ---- overlay key handling -----------------------------------------

    fn handle_composer_key(&mut self, key: KeyEvent) -> bool {
        let Some(Overlay::Composer(composer)) = self.overlay.as_mut() else {
            return false;
        };
        match composer.handle_key(key) {
            crate::ui::commit::Action::None => {}
            crate::ui::commit::Action::Cancel => self.overlay = None,
            crate::ui::commit::Action::Submit => self.submit_composer(),
        }
        true
    }

    fn handle_confirm_key(&mut self, key: KeyEvent) -> bool {
        let Some(Overlay::Confirm(confirm)) = self.overlay.take() else {
            return false;
        };
        match confirm {
            Confirm::Again {
                pending,
                key: expected,
                ctrl,
                hint,
            } => {
                let same_key =
                    key.code == expected && key.modifiers.contains(KeyModifiers::CONTROL) == ctrl;
                if same_key {
                    self.run_pending(pending);
                } else if key.code == KeyCode::Esc || key.code == KeyCode::Char('q') {
                    self.notice = Some("cancelled".to_owned());
                } else {
                    self.overlay = Some(Overlay::Confirm(Confirm::Again {
                        pending,
                        key: expected,
                        ctrl,
                        hint,
                    }));
                }
            }
            Confirm::Typed {
                pending,
                expected,
                mut typed,
            } => match key.code {
                KeyCode::Esc => self.notice = Some("cancelled".to_owned()),
                KeyCode::Backspace => {
                    typed.pop();
                    self.overlay = Some(Overlay::Confirm(Confirm::Typed {
                        pending,
                        expected,
                        typed,
                    }));
                }
                KeyCode::Enter if typed == expected => self.run_pending(pending),
                KeyCode::Enter => {
                    self.notice = Some(format!("type {expected} exactly, then Enter"));
                    self.overlay = Some(Overlay::Confirm(Confirm::Typed {
                        pending,
                        expected,
                        typed: String::new(),
                    }));
                }
                KeyCode::Char(ch) => {
                    typed.push(ch);
                    self.overlay = Some(Overlay::Confirm(Confirm::Typed {
                        pending,
                        expected,
                        typed,
                    }));
                }
                _ => {
                    self.overlay = Some(Overlay::Confirm(Confirm::Typed {
                        pending,
                        expected,
                        typed,
                    }));
                }
            },
        }
        true
    }

    fn handle_jobs_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::F(2) => self.overlay = None,
            KeyCode::Char('k') if ctrl => self.cancel_jobs(),
            _ => return false,
        }
        true
    }

    pub fn cancel_jobs(&mut self) {
        let cancelled = self.jobs.cancel_pending();
        self.notice = Some(if cancelled == 0 {
            "no queued writes to cancel".to_owned()
        } else {
            format!("cancelled {cancelled} queued write{}", plural(cancelled))
        });
    }

    fn run_pending(&mut self, pending: Pending) {
        match pending {
            Pending::Discard { tracked, untracked } => {
                self.clear_marks();
                self.submit(Op::Discard { tracked, untracked });
            }
            Pending::DiscardPatch { patch } => {
                self.submit(Op::ApplyWorktree {
                    patch,
                    reverse: true,
                });
            }
            Pending::UndoCommit => self.submit(Op::UndoCommit),
            Pending::Reset { mode, rev } => self.submit(Op::Reset { mode, rev }),
            Pending::CheckoutCommit(oid) => self.submit(Op::CheckoutDetached(oid)),
            Pending::CherryPick(oid) => self.submit(Op::CherryPick(oid)),
            Pending::Revert(oid) => self.submit(Op::Revert(oid)),
        }
    }

    // ---- commit -------------------------------------------------------

    pub fn open_composer(&mut self, amend: bool) {
        self.notice = None;
        if amend {
            match self.repo.last_commit_message() {
                Ok(message) => {
                    let composer = Composer::from_message(&message, true);
                    self.overlay = Some(Overlay::Composer(composer));
                }
                Err(err) => self.notice = Some(format!("could not read the last message: {err}")),
            }
            return;
        }
        if self.counts.staged == 0 {
            self.notice = Some("nothing staged — stage a change first".to_owned());
            return;
        }
        self.overlay = Some(Overlay::Composer(Composer::new()));
    }

    fn submit_composer(&mut self) {
        let Some(Overlay::Composer(composer)) = self.overlay.as_ref() else {
            return;
        };
        if composer.is_empty() {
            self.notice = Some("a commit needs a subject".to_owned());
            return;
        }
        let op = Op::Commit {
            message: composer.message(),
            amend: composer.amend,
            signoff: composer.signoff,
        };
        // Keep the draft until the commit actually lands: a pre-commit hook or a
        // rejected message must not cost the user their typing.
        self.retry_composer = match self.overlay.take() {
            Some(Overlay::Composer(composer)) => Some(composer),
            other => {
                self.overlay = other;
                None
            }
        };
        self.submit(op);
    }

    pub fn request_undo_commit(&mut self) {
        match self.repo.head_exists() {
            Ok(true) => {}
            Ok(false) => {
                self.notice = Some("there is no commit to undo".to_owned());
                return;
            }
            Err(err) => {
                self.notice = Some(format!("could not read HEAD: {err}"));
                return;
            }
        }
        let pending = Pending::UndoCommit;
        self.overlay = Some(Overlay::Confirm(Confirm::Again {
            hint: "press ctrl-z again to undo the last commit".to_owned(),
            pending,
            key: KeyCode::Char('z'),
            ctrl: true,
        }));
    }

    // ---- hunk and line staging ----------------------------------------

    /// The hunk under the cursor. A header counts, so `space` on the band works.
    fn hunk_at_cursor(&self) -> Option<usize> {
        let diff = self.diff.as_ref()?;
        match diff.model.rows.get(diff.row)? {
            DiffRow::Header { index, .. } => Some(*index),
            DiffRow::Line { left, right } => {
                left.as_ref().or(right.as_ref()).map(|side| side.source.0)
            }
            DiffRow::Note(_) => None,
        }
    }

    /// Row range → one inclusive line range per hunk it touches.
    fn selections_between(diff: &DiffState, from: usize, to: usize) -> Vec<HunkSelection> {
        let (start, end) = if from <= to { (from, to) } else { (to, from) };
        let mut hunks: Vec<(usize, usize, usize)> = Vec::new();
        for row in diff.model.rows.iter().take(end + 1).skip(start) {
            let DiffRow::Line { left, right } = row else {
                continue;
            };
            for side in [left, right].into_iter().flatten() {
                if side.kind == LineKind::NoNewline {
                    continue;
                }
                let (hunk, line) = side.source;
                match hunks.iter_mut().find(|(index, ..)| *index == hunk) {
                    Some(entry) => {
                        entry.1 = entry.1.min(line);
                        entry.2 = entry.2.max(line);
                    }
                    None => hunks.push((hunk, line, line)),
                }
            }
        }
        hunks
            .into_iter()
            .map(|(hunk, first, last)| HunkSelection {
                hunk,
                lines: Some(first..=last),
            })
            .collect()
    }

    /// Stage (or unstage) the hunk under the cursor.
    pub fn stage_hunk(&mut self) {
        let Some(hunk) = self.hunk_at_cursor() else {
            self.notice = Some("the cursor is not on a hunk".to_owned());
            return;
        };
        self.apply_selections(&[HunkSelection { hunk, lines: None }]);
    }

    pub fn toggle_visual(&mut self) {
        let Some(diff) = self.diff.as_mut() else {
            return;
        };
        diff.visual = if diff.visual.is_some() {
            None
        } else {
            Some(diff.row)
        };
    }

    /// Stage/unstage exactly the lines of the active line selection.
    pub fn stage_visual(&mut self) {
        let Some(diff) = self.diff.as_ref() else {
            return;
        };
        let Some(anchor) = diff.visual else {
            self.notice = Some("press v first to select lines".to_owned());
            return;
        };
        let selections = Self::selections_between(diff, anchor, diff.row);
        if selections.is_empty() {
            self.notice = Some("no lines selected".to_owned());
            return;
        }
        self.apply_selections(&selections);
    }

    fn apply_selections(&mut self, selections: &[HunkSelection]) {
        let Some(diff) = self.diff.as_ref() else {
            return;
        };
        let (patch_text, reverse, label) = match crate::diff::patch::build(&diff.patch, selections)
        {
            Ok(text) => (
                text,
                diff.staged,
                if diff.staged { "unstage" } else { "stage" },
            ),
            Err(err) => {
                self.notice = Some(err.to_string());
                return;
            }
        };
        if let Some(diff) = self.diff.as_mut() {
            diff.visual = None;
        }
        // Set before submitting: in headless mode the write already ran and
        // reported its own result by the time `submit` returns.
        self.notice = Some(format!("{label}d the selection"));
        self.submit(Op::ApplyCached {
            patch: patch_text,
            reverse,
        });
    }

    /// Discard the selected lines from the working tree. Two presses, because
    /// the edit is gone for good.
    pub fn discard_visual(&mut self) {
        let Some(diff) = self.diff.as_ref() else {
            return;
        };
        if diff.staged {
            self.notice = Some("open the working-tree side to discard changes".to_owned());
            return;
        }
        let Some(anchor) = diff.visual else {
            self.notice = Some("press v first to select lines".to_owned());
            return;
        };
        let selections = Self::selections_between(diff, anchor, diff.row);
        if selections.is_empty() {
            self.notice = Some("no lines selected".to_owned());
            return;
        }
        let patch_text = match crate::diff::patch::build(&diff.patch, &selections) {
            Ok(text) => text,
            Err(err) => {
                self.notice = Some(err.to_string());
                return;
            }
        };
        let pending = Pending::DiscardPatch { patch: patch_text };
        self.overlay = Some(Overlay::Confirm(
            self.confirm_for(pending, KeyCode::Char('d')),
        ));
    }

    fn move_selection(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let mut index = self.selected as isize;
        loop {
            index += delta;
            if index < 0 || index as usize >= self.rows.len() {
                // Walking off the end lands on the nearest entry instead of
                // pretending the key did nothing.
                let edge = if delta < 0 { 0 } else { self.rows.len() - 1 };
                let found = if delta < 0 {
                    (0..=edge)
                        .rev()
                        .find(|row| matches!(self.rows[*row], Row::Entry { .. }))
                } else {
                    (edge..self.rows.len()).find(|row| matches!(self.rows[*row], Row::Entry { .. }))
                };
                if let Some(row) = found {
                    self.selected = row;
                    self.list_state.select(Some(row));
                }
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

    // ---- places --------------------------------------------------------

    /// Switch places. `Changes` refreshes the worktree on the way back, because
    /// a checkout or reset done from the history pane rewrites it.
    pub fn enter_place(&mut self, place: Place) {
        self.place = place;
        match place {
            Place::History => {
                self.overlay = None;
                // Always re-read: a commit made in the worktree pane changes
                // what the log should show, and `reload` keeps the cursor on
                // the same commit when it is still in the list.
                self.history.reload(&self.repo);
            }
            Place::Changes => {
                self.history.close_inspector();
                if let Err(err) = self.refresh_quiet() {
                    self.notice = Some(format!("refresh failed: {err}"));
                }
            }
        }
    }

    // ---- history -------------------------------------------------------

    fn handle_history_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        if self.history.inspector.is_some() {
            return self.handle_inspector_key(key, ctrl);
        }
        let height = self.history_height;
        let half = (height / 2).max(1) as isize;
        match key.code {
            KeyCode::Char('q') => self.request_quit(),
            KeyCode::Esc => {
                if self.history.filtered() {
                    self.history.clear_filters(&self.repo);
                } else {
                    self.enter_place(Place::Changes);
                }
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.history.move_selection(1, height);
                self.maybe_load_more();
            }
            KeyCode::Char('k') | KeyCode::Up => self.history.move_selection(-1, height),
            KeyCode::PageDown => {
                self.history.move_selection(height.max(1) as isize, height);
                self.maybe_load_more();
            }
            KeyCode::PageUp => self
                .history
                .move_selection(-(height.max(1) as isize), height),
            KeyCode::Char('d') if ctrl => {
                self.history.move_selection(half, height);
                self.maybe_load_more();
            }
            KeyCode::Char('u') if ctrl => self.history.move_selection(-half, height),
            KeyCode::Char('g') | KeyCode::Home => self.history.select_edge(false, height),
            KeyCode::Char('G') | KeyCode::End => {
                self.history.select_edge(true, height);
                self.maybe_load_more();
            }
            KeyCode::Enter => {
                let history = &mut self.history;
                history.open_inspector(&self.repo);
            }
            KeyCode::Char('r') => self.history.reload(&self.repo),
            KeyCode::Char('/') => self.start_prompt(PromptKind::Filter(FilterKind::Message)),
            KeyCode::Char('a') => self.start_prompt(PromptKind::Filter(FilterKind::Author)),
            KeyCode::Char('p') => self.start_prompt(PromptKind::Filter(FilterKind::Path)),
            KeyCode::Char('b') => {
                if let Some(oid) = self.history.selected_commit().map(|c| c.oid.clone()) {
                    self.start_prompt(PromptKind::Branch { at: oid });
                }
            }
            KeyCode::Char('t') => {
                if let Some(oid) = self.history.selected_commit().map(|c| c.oid.clone()) {
                    self.start_prompt(PromptKind::Tag { at: oid });
                }
            }
            KeyCode::Char('y') => self.copy_sha(),
            KeyCode::Char('w') => {
                let history = &mut self.history;
                history.open_inspector(&self.repo);
                history.open_file(&self.repo, true);
            }
            KeyCode::Char('o') => {
                if let Some(oid) = self.history.selected_commit().map(|c| c.oid.clone()) {
                    let pending = Pending::CheckoutCommit(oid);
                    self.overlay = Some(Overlay::Confirm(
                        self.confirm_for(pending, KeyCode::Char('o')),
                    ));
                }
            }
            KeyCode::Char('c') => {
                if let Some(oid) = self.history.selected_commit().map(|c| c.oid.clone()) {
                    let pending = Pending::CherryPick(oid);
                    self.overlay = Some(Overlay::Confirm(
                        self.confirm_for(pending, KeyCode::Char('c')),
                    ));
                }
            }
            KeyCode::Char('v') => {
                if let Some(oid) = self.history.selected_commit().map(|c| c.oid.clone()) {
                    let pending = Pending::Revert(oid);
                    self.overlay = Some(Overlay::Confirm(
                        self.confirm_for(pending, KeyCode::Char('v')),
                    ));
                }
            }
            KeyCode::Char('x') => {
                if let Some(oid) = self.history.selected_commit().map(|c| c.oid.clone()) {
                    self.overlay = Some(Overlay::Reset(ResetMenu { oid }));
                }
            }
            _ => return false,
        }
        true
    }

    fn handle_inspector_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        // A patch search owns the keyboard while it is open.
        if self
            .history
            .inspector
            .as_ref()
            .and_then(|inspector| inspector.patch.as_ref())
            .is_some_and(|patch| patch.searching)
        {
            return self.handle_inspector_search_key(key);
        }
        let height = self.history_height;
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.history.close_inspector(),
            KeyCode::Char('j') | KeyCode::Down => {
                self.history.inspector_select(1, height);
                self.open_inspector_file(false);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.history.inspector_select(-1, height);
                self.open_inspector_file(false);
            }
            KeyCode::Char('g') | KeyCode::Home => {
                self.history.inspector_select(-(height as isize), height);
                self.open_inspector_file(false);
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.history.inspector_select(height as isize, height);
                self.open_inspector_file(false);
            }
            KeyCode::Char('w') => self.toggle_inspector_side(),
            KeyCode::Char('|') => {
                self.diff_layout = self.diff_layout.next();
                self.open_inspector_file(false);
            }
            KeyCode::Char('/') => {
                if let Some(inspector) = self.history.inspector.as_mut()
                    && let Some(patch) = inspector.patch.as_mut()
                {
                    patch.searching = true;
                    patch.query = Some(String::new());
                }
            }
            KeyCode::Char('d') if ctrl => {
                self.history.inspector_select(height as isize, height);
                self.open_inspector_file(false);
            }
            KeyCode::Char('u') if ctrl => {
                self.history.inspector_select(-(height as isize), height);
                self.open_inspector_file(false);
            }
            _ => return false,
        }
        true
    }

    fn open_inspector_file(&mut self, worktree: bool) {
        let history = &mut self.history;
        history.open_file(&self.repo, worktree);
    }

    /// Flip between "what the commit changed" and "what applying it now would do".
    fn toggle_inspector_side(&mut self) {
        let worktree = self
            .history
            .inspector
            .as_ref()
            .and_then(|inspector| inspector.patch.as_ref())
            .and_then(|patch| patch.subtitle.as_ref())
            .is_some_and(|subtitle| subtitle.contains("vs worktree"));
        self.open_inspector_file(!worktree);
    }

    fn handle_inspector_search_key(&mut self, key: KeyEvent) -> bool {
        let Some(inspector) = self.history.inspector.as_mut() else {
            return false;
        };
        let Some(patch) = inspector.patch.as_mut() else {
            return false;
        };
        match key.code {
            KeyCode::Esc => {
                patch.searching = false;
                patch.query = None;
            }
            KeyCode::Enter => {
                patch.searching = false;
                if let Some(query) = patch.query.clone()
                    && let Some(row) = patch.model.find(&query, patch.row + 1)
                {
                    patch.jump_to(row);
                }
            }
            KeyCode::Backspace => {
                if let Some(query) = patch.query.as_mut() {
                    query.pop();
                }
            }
            KeyCode::Char(ch) => {
                if let Some(query) = patch.query.as_mut() {
                    query.push(ch);
                }
            }
            _ => return false,
        }
        true
    }

    /// Fetch the next page before the cursor reaches the last loaded commit.
    fn maybe_load_more(&mut self) {
        if self.history.exhausted || self.history.loading {
            return;
        }
        if self.history.selected + 10 >= self.history.commits.len() {
            self.history.load_more(&self.repo);
        }
    }

    fn start_prompt(&mut self, kind: PromptKind) {
        let (title, hint) = match &kind {
            PromptKind::Filter(filter) => (filter.title(), filter.hint()),
            PromptKind::Branch { .. } => ("new branch", " at the selected commit"),
            PromptKind::Tag { .. } => ("new tag", " at the selected commit"),
        };
        self.notice = None;
        self.overlay = Some(Overlay::Prompt(Prompt {
            kind,
            title,
            hint,
            value: String::new(),
        }));
    }

    fn handle_prompt_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        let Some(Overlay::Prompt(mut prompt)) = self.overlay.take() else {
            return false;
        };
        if ctrl && !matches!(key.code, KeyCode::Char('c')) {
            self.overlay = Some(Overlay::Prompt(prompt));
            return false;
        }
        match key.code {
            KeyCode::Esc => {}
            KeyCode::Enter => self.apply_prompt(prompt),
            KeyCode::Backspace => {
                prompt.value.pop();
                self.overlay = Some(Overlay::Prompt(prompt));
            }
            KeyCode::Char(ch) => {
                prompt.value.push(ch);
                self.overlay = Some(Overlay::Prompt(prompt));
            }
            _ => {
                self.overlay = Some(Overlay::Prompt(prompt));
                return false;
            }
        }
        true
    }

    fn apply_prompt(&mut self, prompt: Prompt) {
        let value = prompt.value.trim().to_owned();
        match prompt.kind {
            PromptKind::Filter(kind) => {
                self.history.set_filter(kind, &value, &self.repo);
            }
            PromptKind::Branch { at } => {
                if value.is_empty() {
                    self.notice = Some("a branch needs a name".to_owned());
                    return;
                }
                self.submit(Op::CreateBranch { name: value, at });
            }
            PromptKind::Tag { at } => {
                if value.is_empty() {
                    self.notice = Some("a tag needs a name".to_owned());
                    return;
                }
                self.submit(Op::CreateTag {
                    name: value,
                    at,
                    message: None,
                });
            }
        }
    }

    fn handle_reset_key(&mut self, key: KeyEvent) -> bool {
        let Some(Overlay::Reset(menu)) = self.overlay.take() else {
            return false;
        };
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {}
            KeyCode::Char('s') => self.request_reset(ResetMode::Soft, menu.oid),
            KeyCode::Char('m') => self.request_reset(ResetMode::Mixed, menu.oid),
            KeyCode::Char('h') => self.request_reset(ResetMode::Hard, menu.oid),
            _ => {
                self.overlay = Some(Overlay::Reset(menu));
                return false;
            }
        }
        true
    }

    /// Two steps: the menu chooses the mode, then the confirm repeats that
    /// mode's key (or asks for the sha, for `--hard`).
    fn request_reset(&mut self, mode: ResetMode, rev: String) {
        let key = KeyCode::Char(match mode {
            ResetMode::Soft => 's',
            ResetMode::Mixed => 'm',
            ResetMode::Hard => 'h',
        });
        let pending = Pending::Reset { mode, rev };
        self.overlay = Some(Overlay::Confirm(self.confirm_for(pending, key)));
    }

    /// Copy the selected sha with OSC 52, which every modern terminal turns into
    /// a clipboard write without needing a clipboard library or an X server.
    fn copy_sha(&mut self) {
        let Some(commit) = self.history.selected_commit() else {
            return;
        };
        let oid = commit.oid.clone();
        if self.synchronous {
            // A replayed frame writes nothing to the terminal but its own text.
            self.notice = Some(format!("copied {oid}"));
            return;
        }
        let sequence = crate::history::copy_sequence(&oid);
        {
            use std::io::Write as _;
            let mut out = std::io::stdout();
            if out
                .write_all(sequence.as_bytes())
                .and_then(|_| out.flush())
                .is_err()
            {
                self.notice = Some(oid);
                return;
            }
        }
        self.notice = Some("copied the commit id".to_owned());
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

/// `plural(1) == ""`, `plural(2) == "s"`.
fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}
