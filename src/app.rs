//! Application state and key handling.
//!
//! Deliberately a plain struct with plain methods: no global state, no interior
//! mutability, so the headless `--frame` path and the interactive loop drive
//! exactly the same code.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::branches::{Branches, Section};
use crate::cli::{Cli, Layout};
use crate::config::{self, Config, Setting};
use crate::diff::patch::HunkSelection;
use crate::diff::unified::{FilePatch, LineKind};
use crate::diff::view::{self, Layout as DiffLayout, Model, Row as DiffRow};
use crate::editor;
use crate::git::Repo;
use crate::git::actions::ResetMode;
use crate::git::jobs::{Jobs, Op, Outcome};
use crate::git::numstat::Stat;
use crate::git::repo::{Operation, RepoError};
use crate::git::stash::Scope;
use crate::git::status::{Counts, Entry, Kind, Snapshot};
use crate::git::sync::{self, Event as SyncEvent, Request as SyncRequest};
use crate::git::watch::Watcher;
use crate::history::{FilterKind, History};
use crate::merge::{self, Block, Choice, Conflict};
use crate::stash::Stash;
use crate::syntax::{self, PatchStyles};
use crate::term::theme::{self, Theme};
use crate::tree;
use crate::ui::commit::Composer;

/// Context lines around a hunk. The diff pane shows the whole file, like the VS
/// Code diff editor does, so it asks git for a context large enough to include
/// everything. Reading the file itself instead would give a second source of
/// truth for content, renames and line-ending normalisation.
const FULL_CONTEXT: u32 = 100_000;

/// Lines of context kept above a change block when a motion lands on it.
const HUNK_LEAD: usize = 2;

/// How long the cursor has to rest in the file list before its diff is read.
/// Reading one is a `git diff` (78 ms on a 100 000-line file), so running it
/// on every row of a held `j` would queue behind itself; 120 ms is under the
/// 150 ms poll of the event loop, so a single tap previews on the next tick.
const PREVIEW_DELAY: std::time::Duration = std::time::Duration::from_millis(120);

/// Which pane receives keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// The file list (or, in the history place, the commit list).
    Worktree,
    /// The patch pane.
    Diff,
    /// The commit inspector: its own pane, with its own keys, in the history place.
    Inspector,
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
    /// A branch or tag delete, a remote removal: each names what disappears.
    DeleteBranch {
        name: String,
        force: bool,
    },
    DeleteTag(String),
    RemoveRemote(String),
    /// A stash drop: the only stash action that loses data.
    DropStash(String),
    /// Merge or rebase another ref into the current branch.
    Merge(String),
    Rebase(String),
    /// Push with `--force-with-lease`: it can overwrite someone else's commits.
    ForcePush {
        remote: String,
        branch: String,
    },
    /// Abandon a merge/rebase/cherry-pick: the resolution work in it is lost.
    Abort,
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
            Self::DeleteBranch { name, force } => {
                if *force {
                    format!("force delete the branch {name} (unmerged commits go)")
                } else {
                    format!("delete the branch {name}")
                }
            }
            Self::DeleteTag(name) => format!("delete the tag {name}"),
            Self::RemoveRemote(name) => {
                format!("remove the remote {name} (its tracking branches go too)")
            }
            Self::DropStash(reference) => {
                format!("drop {reference} — the changes in it are not recoverable")
            }
            Self::Merge(rev) => format!("merge {rev} into the current branch"),
            Self::Rebase(rev) => format!("rebase the current branch onto {rev}"),
            Self::Abort => "abort the operation (the work in it is lost)".to_owned(),
            Self::ForcePush { remote, branch } => format!(
                "force-push {branch} to {remote} (--force-with-lease: commits only \
                 someone else pushed are protected)"
            ),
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
    Branch {
        at: String,
    },
    Tag {
        at: String,
    },
    /// Rename a branch, pre-filled with its current name.
    RenameBranch {
        from: String,
    },
    /// Point a branch at a new upstream (`origin/main`).
    Upstream {
        branch: String,
    },
    /// `git remote add <name> <url>`; the name is typed first, then the url.
    AddRemote {
        name: String,
    },
    /// Second half of `AddRemote`, once the name is known.
    AddRemoteUrl {
        name: String,
    },
    /// Change an existing remote's url (fetch or push).
    RemoteUrl {
        name: String,
        push: bool,
    },
    RenameRemote {
        from: String,
    },
}

/// The reset menu: one key chooses how much of the worktree survives.
pub struct ResetMenu {
    pub oid: String,
}

/// The stash scope menu: what a new stash takes with it.
pub struct ScopeMenu {
    pub scope: Scope,
}

/// Everything that takes over the screen or the key map.
pub enum Overlay {
    Composer(Composer),
    Confirm(Confirm),
    Jobs,
    Prompt(Prompt),
    Reset(ResetMenu),
    Scope(ScopeMenu),
    /// The key reference, with how far it has been scrolled.
    Help {
        offset: usize,
    },
    /// The settings screen, with the row under the cursor.
    Settings {
        selected: usize,
    },
}

/// Which place the app is showing: the two keys out of five that exist so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Changes,
    History,
    Branches,
    Stash,
    Merge,
}

impl Place {
    pub fn title(self) -> &'static str {
        match self {
            Self::Changes => "changes",
            Self::History => "history",
            Self::Branches => "branches",
            Self::Stash => "stash",
            Self::Merge => "merge",
        }
    }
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// Section heading with its entry count.
    Header { group: Group, count: usize },
    /// A directory row, only in the tree layout. Acting on it acts on every
    /// file beneath, which is the point of grouping them.
    Dir {
        group: Group,
        path: String,
        depth: usize,
        count: usize,
        open: bool,
    },
    /// An entry; `index` points into `Snapshot::entries`, `depth` is how far
    /// the tree layout indents it.
    Entry { index: usize, depth: usize },
}

/// One conflicted file being resolved.
///
/// The text comes from two places on purpose: the *worktree* file is what the
/// user's choices are written back to, and the *index* stages are the three
/// sides git kept, which are what the panes have to show — the worktree copy
/// is already a mash of all three with markers thrown in.
pub struct Resolver {
    pub path: String,
    /// The conflict blocks of the worktree file, in file order.
    pub file: merge::File,
    /// Index into the conflict blocks (not into `file.blocks`).
    pub selected: usize,
    /// Cleared on any choice: a file with decisions that are not on disk yet.
    pub saved: bool,
    pub error: Option<String>,
}

impl Resolver {
    pub fn load(repo: &Repo, path: &str) -> Result<Self, RepoError> {
        let full = repo.workdir().join(path);
        let text = std::fs::read_to_string(&full).unwrap_or_default();
        let mut file = merge::parse(&text);
        // git's default marker style has no base section, so the middle column
        // would be empty for the most ordinary merge there is. The stages in the
        // index still know the ancestor, so ask git to re-merge them in diff3
        // style and borrow only the missing base text: ours/theirs stay whatever
        // the user has on disk, edits included.
        if needs_base(&file)
            && let Some(diff3) = repo.diff3_content(path)?
        {
            let rebuilt = merge::parse(&diff3);
            if rebuilt.conflicts() == file.conflicts() {
                for (block, other) in file.blocks.iter_mut().zip(rebuilt.blocks) {
                    if let (merge::Block::Conflict(conflict), merge::Block::Conflict(base)) =
                        (block, other)
                        && !conflict.has_base
                        && base.has_base
                    {
                        conflict.base = base.base;
                        conflict.has_base = true;
                    }
                }
            }
        }
        Ok(Self {
            path: path.to_owned(),
            file,
            selected: 0,
            saved: true,
            error: None,
        })
    }

    pub fn conflicts(&self) -> usize {
        self.file.conflicts()
    }

    pub fn unresolved(&self) -> usize {
        self.file.unresolved()
    }

    pub fn selected_conflict(&self) -> Option<&Conflict> {
        self.conflicts_iter()
            .nth(self.selected)
            .map(|(_, conflict)| conflict)
    }

    /// The block index of the conflict under the cursor, for `File::choose`.
    fn selected_block(&self) -> Option<usize> {
        self.conflicts_iter()
            .nth(self.selected)
            .map(|(index, _)| index)
    }

    /// The file's blocks, common and conflicted, in order: the panes show the
    /// shared context lines around each block so a reader knows where they are.
    pub fn blocks(&self) -> &[merge::Block] {
        &self.file.blocks
    }

    /// Every conflict with its block index, in file order — the UI renders all
    /// of them and emphasises the one under the cursor.
    pub fn conflicts_iter(&self) -> impl Iterator<Item = (usize, &Conflict)> {
        self.file
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(index, block)| match block {
                Block::Conflict(conflict) => Some((index, conflict)),
                Block::Common(_) => None,
            })
    }

    pub fn move_selection(&mut self, delta: isize) {
        let count = self.conflicts();
        if count == 0 {
            return;
        }
        let next = self.selected as isize + delta;
        self.selected = next.clamp(0, count as isize - 1) as usize;
    }

    pub fn choose(&mut self, choice: Choice) {
        let Some(block) = self.selected_block() else {
            self.error = Some("no conflict under the cursor".to_owned());
            return;
        };
        if self.file.choose(block, choice) {
            self.saved = false;
            // Stay on the same block: the three columns redraw with the choice
            // marked, which is the feedback. Jumping ahead would hide it.
        }
    }

    /// Put the block back to unresolved — a choice is cheap to remove and
    /// expensive to get wrong.
    pub fn undo(&mut self) {
        self.choose(Choice::Unresolved);
    }

    pub fn render(&self) -> String {
        self.file.render()
    }

    pub fn title(&self) -> String {
        let dirty = if self.saved { "" } else { " *" };
        format!(
            " resolve {}{} — {} conflict{}, {} unresolved ",
            self.path,
            dirty,
            self.conflicts(),
            plural(self.conflicts()),
            self.unresolved()
        )
    }

    /// Write the choices to the worktree file. Staging is a separate job, so a
    /// user who wants to keep editing can save without touching the index.
    pub fn save(&mut self, repo: &Repo) -> Result<(), RepoError> {
        repo.write_worktree(&self.path, &self.file.render())?;
        self.saved = true;
        self.error = None;
        Ok(())
    }
}

/// Does any conflict lack the `|||||||` section that a base column needs?
fn needs_base(file: &merge::File) -> bool {
    file.blocks.iter().any(|block| match block {
        merge::Block::Conflict(conflict) => !conflict.has_base,
        merge::Block::Common(_) => false,
    })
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
    /// model; inline has different rows but the same invariant.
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
    /// Rebuild the rows for a different pane mode, keeping the cursor.
    pub fn relayout(&mut self, layout: DiffLayout) {
        self.model = view::build(&self.patch, layout);
        self.row = self.row.min(self.model.len().saturating_sub(1));
    }

    /// Throw away the cached syntax pass, or start a new one — what the
    /// `syntax colours` setting needs when it is flipped.
    pub fn refresh_styles(&mut self, enabled: bool) {
        self.styles = if enabled {
            PatchStyles::new(&self.patch, true)
        } else {
            PatchStyles::default()
        };
    }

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
        // The window may start at the last row: a motion that lands on a block
        // near the end of the file still puts it at the top, with blank space
        // under it, instead of pinning it to the bottom edge where it is
        // impossible to see where you are.
        self.offset = self.offset.min(self.model.len().saturating_sub(1));
    }

    pub fn visible_rows(&self, height: usize) -> std::ops::Range<usize> {
        let end = (self.offset + height).min(self.model.len());
        self.offset..end
    }

    /// The file line under the cursor, for handing to an editor. The new side
    /// wins when a row has one, because that is the file on disk; a deleted row
    /// keeps the old number so an editor still lands in the right place.
    pub fn cursor_line(&self) -> Option<u32> {
        match self.model.rows.get(self.row)? {
            view::Row::Line { left, right } => right
                .as_ref()
                .and_then(|side| side.no)
                .or_else(|| left.as_ref().and_then(|side| side.no)),
            view::Row::Note(_) => None,
        }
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
        // VS Code sizes the column to the file, not to a fixed minimum: a
        // four-line file gets one digit, a 12 000-line file gets five.
        widest.to_string().len().max(1)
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

    /// Move the cursor and the view together by whole screens, the way a page
    /// key behaves: `ensure_visible` alone would move the cursor inside the
    /// viewport and scroll nothing.
    pub fn page_by(&mut self, pages: isize, height: usize) {
        if self.model.is_empty() || height == 0 {
            return;
        }
        let step = (height as isize).saturating_mul(pages);
        let last = self.model.len().saturating_sub(1) as isize;
        let max_offset = self.model.len().saturating_sub(height) as isize;
        self.row = (self.row as isize + step).clamp(0, last) as usize;
        self.offset = (self.offset as isize + step).clamp(0, max_offset.max(0)) as usize;
        self.offset = self.offset.min(self.row);
    }

    /// Put a change block at the top of the pane with a couple of lines of
    /// context above it. Landing on the last visible row tells you nothing about
    /// where you are in the file; putting the block at the top does.
    pub fn jump_to_top(&mut self, row: usize, lead: usize) {
        if self.model.is_empty() {
            return;
        }
        self.row = row.min(self.model.len() - 1);
        self.offset = self.row.saturating_sub(lead);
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
    /// Directories the user closed in the tree layout, keyed by
    /// `"{group}\u{1f}{path}"` so the same directory can be open in one section
    /// and closed in another.
    pub collapsed: std::collections::BTreeSet<String>,
    pub counts: Counts,
    pub rows: Vec<Row>,
    pub selected: usize,
    /// First worktree row on screen, and how many fit: the list is drawn by
    /// hand so it can carry the same cursor bar the patch does, which means the
    /// scroll offset is ours to keep.
    /// A substring the file list is narrowed to; each whitespace-separated
    /// word must appear in the path (or in a rename's old path).
    pub filter: String,
    /// True while the filter is being typed: keys go to it, not to the list.
    pub filtering: bool,
    pub list_offset: usize,
    pub list_height: usize,
    pub focus: Focus,
    pub place: Place,
    pub history: History,
    /// Rows the history list can show, written by the renderer and read by the
    /// key handler: paging and cursor clamping both need it.
    pub history_height: usize,
    /// Height of the whole frame, so a full-screen overlay can clamp its own
    /// scrolling without asking the renderer for a number twice.
    pub screen_height: usize,
    pub branches: Branches,
    pub stash: Stash,
    /// The file being resolved, when the merge place has one open.
    pub resolver: Option<Resolver>,
    /// Visible rows of the branches and stash lists, written by the renderer.
    pub branches_height: usize,
    pub stash_height: usize,
    /// A fetch/pull/push in flight. Only one at a time: two would fight over
    /// the same refs and the progress line.
    pub sync: Option<sync::Sync>,
    /// The request that failed on authentication, kept so `p` can rerun it on
    /// the real terminal and let git prompt.
    pub auth: Option<SyncRequest>,
    /// The chosen pane takes the whole body, the way a zoomed tmux pane does.
    /// Only `z` changes it: the layout never moves on its own.
    pub zoomed: bool,
    /// `[` or `]` was pressed and is waiting for the key that names what to jump
    /// to (`]h` is the next change block), the way helix does it.
    pub pending_bracket: Option<char>,
    /// `g` was pressed and is waiting for its second key (`gg`, `ge`), the way
    /// helix's `g` is a prefix rather than a motion on its own.
    pending_g: bool,
    /// Set when the editor has to take the terminal over
    /// (`GIT_DIFF_EDITOR_SUSPEND`); otherwise it launches beside this app and
    /// nothing is queued here.
    pending_editor: Option<(String, Vec<String>)>,
    /// The request the in-flight job is running, so an auth failure can be
    /// retried and the header can name it.
    pub sync_request: Option<SyncRequest>,
    /// A force push waiting for its confirmation.
    force_push: Option<SyncRequest>,
    /// Set by `--no-syntax`; also implied by a build without the feature.
    pub no_syntax: bool,
    pub diff: Option<DiffState>,
    pub diff_layout: DiffLayout,
    /// Marked rows for a bulk action. A mark carries its group because the same
    /// path can appear twice with opposite meanings.
    /// Line counts per path, one map per side of the index: the `+3 −1` the
    /// sidebar shows next to a file. Refreshed with the status, never per frame.
    pub index_stats: std::collections::HashMap<String, Stat>,
    pub worktree_stats: std::collections::HashMap<String, Stat>,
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
    /// When the cursor last moved in the file list, while the preview that move
    /// implies has not been read yet. `None` means the pane already matches the
    /// cursor (or nothing is selected).
    preview_at: Option<std::time::Instant>,
    /// The live settings, as the settings screen shows them.
    pub config: Config,
    /// What the file itself says. Kept apart from `config` so a flag typed once
    /// (`--color never`) is not silently written into the file by an unrelated
    /// change made on the settings screen.
    stored: Config,
    /// Where those settings came from, so a save goes back to the same file.
    cli_config: Option<std::path::PathBuf>,
    /// Whether the settings file may be written (`--no-config` says no).
    pub can_save: bool,
    /// Row the settings screen was last left on, so reopening it continues
    /// where the last change was made.
    settings_row: usize,
}

impl App {
    pub fn new(repo: Repo, cli: &Cli) -> Result<Self, RepoError> {
        let snapshot = repo.status()?;
        // `--no-config` means exactly that: not "do not write", but "do not
        // read" — flags and defaults only.
        let (stored, config_warning) = if cli.no_config {
            (Config::default(), None)
        } else {
            config::load(cli.config.as_deref())
        };
        let config = stored.merge(cli);
        let depth = theme::detect(config.color);
        let (watch, watch_failed) = match config.watch.then(|| Watcher::new(repo.workdir())) {
            Some(Ok(watch)) => (Some(watch), false),
            Some(Err(_)) => (None, true),
            None => (None, false),
        };
        let jobs = Jobs::new(repo.clone());
        let mut app = Self {
            repo_name: repo.name(),
            operation: repo.operation(),
            repo,
            snapshot,
            depth,
            theme: Theme::new(depth),
            layout: config.layout,
            counts: Counts::default(),
            rows: Vec::new(),
            selected: 0,
            filter: String::new(),
            filtering: false,
            list_offset: 0,
            list_height: 1,
            focus: Focus::Worktree,
            place: Place::Changes,
            history: History::new(),
            history_height: 1,
            screen_height: 24,
            branches: Branches::new(),
            stash: Stash::new(),
            branches_height: 1,
            stash_height: 1,
            sync: None,
            auth: None,
            pending_editor: None,
            pending_g: false,
            zoomed: false,
            pending_bracket: None,
            sync_request: None,
            force_push: None,
            resolver: None,
            no_syntax: !config.syntax,
            diff: None,
            diff_layout: config.diff_layout,
            collapsed: std::collections::BTreeSet::new(),
            index_stats: std::collections::HashMap::new(),
            worktree_stats: std::collections::HashMap::new(),
            marked: Vec::new(),
            mark_anchor: None,
            jobs,
            watch,
            overlay: None,
            retry_composer: None,
            synchronous: cli.frame,
            should_quit: false,
            notice: None,
            preview_at: None,
            config,
            stored,
            cli_config: cli.config.clone(),
            // A headless replay must not edit the user's settings: `--frame`
            // is for screenshots and bug reports, and those should be read-only.
            can_save: !cli.no_config && !cli.frame,
            settings_row: 0,
        };
        app.refresh_stats();
        app.rebuild();
        if let Some(warning) = config_warning {
            app.notice = Some(warning);
        } else if watch_failed {
            app.notice = Some(
                "no filesystem watch — the list refreshes on r instead of by itself".to_owned(),
            );
        }
        Ok(app)
    }

    /// Re-read the worktree. Selection stays on the same path when it still
    /// exists, otherwise on the nearest row — a background refresh must not
    /// yank the cursor away from what the user is looking at.
    /// Re-read the per-file line counts the list shows. Two git calls cover the
    /// whole tree; untracked files are counted from the file itself because git
    /// reports no diff for something that is not in the index.
    pub fn refresh_stats(&mut self) {
        self.index_stats = self.repo.numstat(true).unwrap_or_default();
        self.worktree_stats = self.repo.numstat(false).unwrap_or_default();
        for entry in &self.snapshot.entries {
            // `unstaged()` is about tracked files; an untracked one is only ever
            // in the worktree, and the list shows it as `?`.
            if entry.kind != Kind::Untracked {
                continue;
            }
            if let Some(stat) =
                crate::git::numstat::count_file(&self.repo.workdir().join(&entry.path))
            {
                self.worktree_stats.insert(entry.path.clone(), stat);
            }
        }
    }

    /// The section total, so a folded tree still says how much is inside it.
    pub fn group_stat(&self, group: Group) -> Option<Stat> {
        let stats = match group {
            Group::Staged => &self.index_stats,
            Group::Changes | Group::Untracked | Group::Conflicts => &self.worktree_stats,
        };
        let mut total: Option<Stat> = None;
        for entry in &self.snapshot.entries {
            let belongs = match group {
                Group::Staged => entry.staged(),
                Group::Changes => entry.unstaged() && entry.kind == Kind::Tracked,
                Group::Conflicts => entry.kind == Kind::Unmerged,
                Group::Untracked => entry.kind == Kind::Untracked,
            };
            if !belongs {
                continue;
            }
            if let Some(stat) = stats
                .get(&entry.path)
                .copied()
                .filter(|stat| !stat.is_empty())
            {
                total = Some(total.map_or(stat, |sum: Stat| sum.merge(stat)));
            }
        }
        total
    }

    /// The `+n −m` for one row: a file's own count, or everything under a
    /// directory in the same section.
    pub fn stat_of(&self, path: &str, group: Group, directory: bool) -> Option<Stat> {
        let stats = match group {
            Group::Staged => &self.index_stats,
            Group::Changes | Group::Untracked | Group::Conflicts => &self.worktree_stats,
        };
        if !directory {
            return stats.get(path).copied().filter(|stat| !stat.is_empty());
        }
        let prefix = format!("{path}/");
        let mut total: Option<Stat> = None;
        for (name, stat) in stats {
            if name.starts_with(&prefix) && !stat.is_empty() {
                total = Some(total.map_or(*stat, |sum: Stat| sum.merge(*stat)));
            }
        }
        total
    }

    pub fn refresh(&mut self) -> Result<(), RepoError> {
        let previous = self.selected_path().map(str::to_owned);
        self.snapshot = self.repo.status()?;
        self.operation = self.repo.operation();
        self.refresh_stats();
        self.rebuild();
        if let Some(path) = previous {
            let found = self.rows.iter().position(|row| match row {
                Row::Entry { index, .. } => self.snapshot.entries[*index].path == path,
                Row::Dir { path: dir, .. } => *dir == path,
                Row::Header { .. } => false,
            });
            if let Some(index) = found {
                self.selected = index;
                self.keep_cursor_visible();
            }
        }
        // An open diff may be stale now; re-read it without moving the cursor
        // or the focus, because `r` is a refresh, not a navigation.
        if self.diff.is_some() {
            self.reload_diff();
        }
        self.prune_marks();
        self.queue_preview();
        Ok(())
    }

    /// Refresh without the side effects of a user-initiated one: no diff is
    /// opened or re-focused, and the cursor stays on a row that still exists.
    pub fn refresh_quiet(&mut self) -> Result<(), RepoError> {
        self.snapshot = self.repo.status()?;
        self.operation = self.repo.operation();
        self.refresh_stats();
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
        self.queue_preview();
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
    fn handle_help_key(&mut self, key: KeyEvent, offset: usize, height: usize) -> bool {
        let max = crate::ui::help::max_offset(self, height as u16) as isize;
        let next = match key.code {
            KeyCode::Char('j') | KeyCode::Down => Some(offset as isize + 1),
            KeyCode::Char('k') | KeyCode::Up => Some(offset as isize - 1),
            KeyCode::Char(' ') | KeyCode::PageDown => Some(offset as isize + 10),
            KeyCode::PageUp => Some(offset as isize - 10),
            KeyCode::Char('g') | KeyCode::Home => Some(0),
            KeyCode::Char('G') | KeyCode::End => Some(max),
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?') | KeyCode::F(2) => {
                self.overlay = None;
                return true;
            }
            _ => None,
        };
        if let Some(next) = next {
            self.overlay = Some(Overlay::Help {
                offset: next.clamp(0, max) as usize,
            });
            return true;
        }
        false
    }

    fn handle_settings_key(&mut self, key: KeyEvent) -> bool {
        let Some(Overlay::Settings { selected }) = self.overlay else {
            return false;
        };
        let last = Setting::ALL.len() - 1;
        let changed = match key.code {
            KeyCode::Char('j') | KeyCode::Down => {
                self.settings_row = (selected + 1).min(last);
                self.overlay = Some(Overlay::Settings {
                    selected: self.settings_row,
                });
                return true;
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.settings_row = selected.saturating_sub(1);
                self.overlay = Some(Overlay::Settings {
                    selected: self.settings_row,
                });
                return true;
            }
            KeyCode::Char('g') | KeyCode::Home => {
                self.settings_row = 0;
                self.overlay = Some(Overlay::Settings { selected: 0 });
                return true;
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.settings_row = last;
                self.overlay = Some(Overlay::Settings { selected: last });
                return true;
            }
            KeyCode::Char(' ') | KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                self.cycle_setting(selected, true)
            }
            KeyCode::Left | KeyCode::Char('h') => self.cycle_setting(selected, false),
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char(',') | KeyCode::F(1) => {
                self.overlay = None;
                return true;
            }
            _ => false,
        };
        if changed {
            self.overlay = Some(Overlay::Settings { selected });
            self.apply_settings();
            return true;
        }
        false
    }

    /// Move one setting forward or back, in both the live view and the file.
    fn cycle_setting(&mut self, index: usize, forward: bool) -> bool {
        let Some(setting) = Setting::ALL.get(index).copied() else {
            return false;
        };
        for target in [&mut self.config, &mut self.stored] {
            if forward {
                setting.next(target);
            } else {
                setting.previous(target);
            }
        }
        true
    }

    /// Push the settings that just changed into the running app. Everything
    /// here is cheap enough to do per keystroke — a layout rebuild is one pass
    /// over the open patch, not a `git` call.
    fn apply_settings(&mut self) {
        if self.layout != self.config.layout {
            self.layout = self.config.layout;
            self.rebuild();
        }
        if self.diff_layout != self.config.diff_layout {
            self.diff_layout = self.config.diff_layout;
            if let Some(diff) = &mut self.diff {
                diff.relayout(self.diff_layout);
            }
            if let Some(inspector) = &mut self.history.inspector
                && let Some(patch) = &mut inspector.patch
            {
                patch.relayout(self.diff_layout);
            }
            if let Some(peek) = &mut self.stash.peek
                && let Some(patch) = &mut peek.patch
            {
                patch.relayout(self.diff_layout);
            }
        }
        if self.no_syntax == self.config.syntax {
            self.no_syntax = !self.config.syntax;
            if let Some(diff) = &mut self.diff {
                diff.refresh_styles(self.config.syntax);
            }
            if let Some(inspector) = &mut self.history.inspector
                && let Some(patch) = &mut inspector.patch
            {
                patch.refresh_styles(self.config.syntax);
            }
            if let Some(peek) = &mut self.stash.peek
                && let Some(patch) = &mut peek.patch
            {
                patch.refresh_styles(self.config.syntax);
            }
        }
        let depth = theme::detect(self.config.color);
        if depth != self.depth {
            self.depth = depth;
            self.theme = Theme::new(depth);
        }
        match (self.config.watch, &self.watch) {
            (true, None) => match Watcher::new(self.repo.workdir()) {
                Ok(watch) => self.watch = Some(watch),
                Err(err) => {
                    self.notice = Some(format!("cannot watch this tree ({err}) — use r"));
                }
            },
            (false, Some(_)) => self.watch = None,
            _ => {}
        }
        self.save_settings();
    }

    fn save_settings(&mut self) {
        if !self.can_save {
            return;
        }
        match config::save(self.cli_config.as_deref(), &self.stored) {
            Ok(path) => self.notice = Some(format!("saved {}", path.display())),
            Err(err) => self.notice = Some(err),
        }
    }

    pub fn tick(&mut self) -> bool {
        let synced = self.poll_sync();
        let outcomes = self.jobs.pump();
        let finished = !outcomes.is_empty();
        self.after_jobs(outcomes);
        let busy = self.jobs.busy();
        let watched = self.watch.as_ref().is_some_and(|watch| watch.changed())
            && self.refresh_quiet().is_ok();
        // The preview is debounced with a clock, except in a headless replay:
        // there is no event loop there, and the frame must show what a person
        // would have seen.
        let preview = match self.preview_at {
            Some(_) if self.synchronous => {
                self.preview_at = None;
                self.preview_selected();
                true
            }
            Some(at) if at.elapsed() >= PREVIEW_DELAY => {
                self.preview_at = None;
                self.preview_selected();
                true
            }
            _ => false,
        };
        // `finished` matters on its own: a write that failed changes no file, so
        // without it the error would sit unpainted until the next keypress.
        finished || busy || watched || synced || preview
    }

    /// Drain the in-flight fetch/pull/push. Returns whether anything changed on
    /// screen, so an idle app still paints only when there is news.
    fn poll_sync(&mut self) -> bool {
        let Some(job) = &mut self.sync else {
            return false;
        };
        let events = job.poll();
        if events.is_empty() {
            return false;
        }
        let mut changed = true;
        for event in events {
            match event {
                SyncEvent::Progress(line) => self.notice = Some(line),
                SyncEvent::Message(line) => {
                    // "Everything up to date", `To …`, a rejection: real output
                    // replaces the progress line so the reason is never hidden
                    // behind a spinner.
                    if !line.trim().is_empty() {
                        self.notice = Some(line);
                    }
                }
                SyncEvent::Finished(result) => {
                    self.sync = None;
                    match result {
                        Ok(sentence) => {
                            self.notice = Some(sentence);
                            self.auth = None;
                        }
                        Err(err) => {
                            if let Some(hint) = err.strip_prefix("AUTH:") {
                                // The UI cannot answer a password prompt; offer
                                // the terminal instead of a dead error.
                                self.notice = Some(format!(
                                    "{} — press p to run it in the terminal",
                                    hint.trim()
                                ));
                                if let Some(request) = self.sync_request.take() {
                                    self.auth = Some(request);
                                }
                            } else {
                                self.notice = Some(err);
                            }
                        }
                    }
                    self.reload_places();
                }
                SyncEvent::Cancelled => {
                    self.sync = None;
                    self.notice = Some("cancelled".to_owned());
                    self.reload_places();
                }
            }
        }
        changed |= self.notice.is_some();
        changed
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
        // Every place reads the same repository: a commit, a checkout, a
        // branch delete or a stash pop changes what at least two of them show,
        // so they are all re-read rather than only the one on screen.
        let previous = self.notice.take();
        self.reload_places();
        self.notice = previous;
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

    /// Whether the list is narrowed right now.
    pub fn filtering_list(&self) -> bool {
        !self.filter.is_empty()
    }

    /// Whether a path belongs in the narrowed list.
    pub fn matches_filter(&self, entry: &crate::git::status::Entry) -> bool {
        matches_filter(&self.filter, entry)
    }

    fn start_filter(&mut self) {
        self.filtering = true;
        self.notice = None;
    }

    /// Keys while the filter is being typed. `enter` keeps the filter and hands
    /// the list back; `esc` throws it away; anything else edits it.
    fn handle_filter_key(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Enter => self.filtering = false,
            KeyCode::Esc => {
                self.filtering = false;
                self.filter.clear();
                self.rebuild();
                self.select_after_filter(None);
            }
            KeyCode::Backspace => {
                self.filter.pop();
                self.keep_selection();
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.filter.clear();
                self.keep_selection();
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.filter.push(c);
                self.keep_selection();
            }
            _ => {}
        }
        true
    }

    /// Rebuild after a filter edit and put the cursor back on the file it was
    /// on, or on the nearest survivor of that group.
    fn keep_selection(&mut self) {
        let before = self.selected_entry().map(|entry| entry.path.clone());
        self.rebuild();
        self.select_after_filter(before);
    }

    fn select_after_filter(&mut self, path: Option<String>) {
        if let Some(path) = path
            && let Some(index) = self.rows.iter().position(|row| match row {
                Row::Entry { index, .. } => self
                    .snapshot
                    .entries
                    .get(*index)
                    .is_some_and(|entry| entry.path == path),
                Row::Dir { .. } => false,
                Row::Header { .. } => false,
            })
        {
            self.selected = index;
        }
        self.keep_cursor_visible();
        self.queue_preview();
    }

    fn rebuild(&mut self) {
        self.counts = self.snapshot.counts();
        let mut rows = Vec::new();
        for group in Group::ALL {
            // A filter narrows the list itself: a group whose files all fall
            // out of the pattern disappears, and the header counts what is left.
            let entries: Vec<(usize, String)> = self
                .snapshot
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| belongs(entry, group) && self.matches_filter(entry))
                .map(|(index, entry)| (index, entry.path.clone()))
                .collect();
            let count = entries.len();
            if count == 0 {
                continue;
            }
            rows.push(Row::Header { group, count });
            if self.layout == Layout::Flat {
                for (index, _) in &entries {
                    rows.push(Row::Entry {
                        index: *index,
                        depth: 0,
                    });
                }
                continue;
            }
            for node in tree::build(&entries, &self.collapsed_in(group)) {
                rows.push(match node {
                    tree::Node::Dir {
                        path,
                        depth,
                        count,
                        open,
                    } => Row::Dir {
                        group,
                        path,
                        depth,
                        count,
                        open,
                    },
                    tree::Node::File { index, depth } => Row::Entry { index, depth },
                });
            }
        }
        self.rows = rows;

        // A filter that hides everything should not leave some other file's
        // patch on screen pretending to be the selection.
        if self.rows.is_empty() && self.filtering_list() {
            self.diff = None;
        }

        if self.rows.is_empty() {
            self.selected = 0;
            return;
        }
        let first_entry = self
            .rows
            .iter()
            .position(|row| !matches!(row, Row::Header { .. }))
            .unwrap_or(0);
        // The cursor must land on a file or a directory, never on a group
        // header: headers are not selectable, and starting on one makes
        // `k`/PageUp dead at the top.
        let on_entry = !matches!(
            self.rows.get(self.selected),
            None | Some(Row::Header { .. })
        );
        if !on_entry {
            self.selected = first_entry;
        }
        self.keep_cursor_visible();
    }

    /// Scroll the list the least it can while keeping the cursor on screen.
    pub fn keep_cursor_visible(&mut self) {
        let height = self.list_height.max(1);
        if self.selected < self.list_offset {
            self.list_offset = self.selected;
        } else if self.selected >= self.list_offset + height {
            self.list_offset = self.selected + 1 - height;
        }
        self.list_offset = self.list_offset.min(self.rows.len().saturating_sub(height));
    }

    /// The collapsed directories of one group, as plain paths: the tree builder
    /// is group-agnostic, so the group lives in the key.
    fn collapsed_in(&self, group: Group) -> std::collections::BTreeSet<String> {
        self.collapsed
            .iter()
            .filter_map(|key| key.strip_prefix(&format!("{}\u{1f}", group.title())))
            .map(str::to_owned)
            .collect()
    }

    fn collapse_key(group: Group, path: &str) -> String {
        format!("{}\u{1f}{path}", group.title())
    }

    /// Fold or unfold the directory under the cursor, keeping the cursor on it.
    fn toggle_directory(&mut self) {
        let Some(Row::Dir { group, path, .. }) = self.rows.get(self.selected).cloned() else {
            return;
        };
        let key = Self::collapse_key(group, &path);
        if !self.collapsed.remove(&key) {
            self.collapsed.insert(key);
        }
        self.rebuild();
        if let Some(index) = self
            .rows
            .iter()
            .position(|row| matches!(row, Row::Dir { path: dir, .. } if *dir == path))
        {
            self.selected = index;
            self.keep_cursor_visible();
        }
    }

    pub fn selected_entry(&self) -> Option<&Entry> {
        match self.rows.get(self.selected) {
            Some(Row::Entry { index, .. }) => self.snapshot.entries.get(*index),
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
        if matches!(self.rows.get(self.selected), Some(Row::Dir { .. })) {
            self.toggle_directory();
            return;
        }
        let Some(path) = self.selected_path().map(str::to_owned) else {
            self.notice = Some("nothing selected".to_owned());
            return;
        };
        let staged = self.selected_staged_side();
        // An unmerged file has no useful diff — it has three sides and a
        // decision to make, so a file editor is the wrong place to send the
        // user. Enter on one opens the resolver instead.
        if !staged && self.selected_is_unmerged() {
            self.open_resolver(&path);
            self.place = Place::Merge;
            return;
        }
        self.load_diff(path, staged);
    }

    pub fn load_diff(&mut self, path: String, staged: bool) {
        self.open_diff(path, staged, true);
    }

    /// Read a diff into the pane. `take_focus` is false for the automatic
    /// preview: the list keeps the keys, so `j` keeps walking the files.
    fn open_diff(&mut self, path: String, staged: bool, take_focus: bool) {
        match self.read_patch(&path, staged) {
            Ok(patch) => {
                let mut state = DiffState::new(path, staged, patch, self.diff_layout);
                if self.no_syntax {
                    state.styles = syntax::PatchStyles::default();
                }
                self.diff = Some(state);
                if take_focus {
                    self.focus = Focus::Diff;
                }
            }
            Err(err) => {
                self.notice = Some(format!("could not read diff: {err}"));
            }
        }
    }

    /// The patch for one file, from whichever side can answer: an untracked
    /// file has no index entry to diff against, so it is read from disk.
    fn read_patch(&self, path: &str, staged: bool) -> Result<FilePatch, RepoError> {
        let untracked = self
            .snapshot
            .entries
            .iter()
            .any(|entry| entry.path == path && entry.kind == Kind::Untracked);
        if untracked && !staged {
            self.repo.diff_untracked(path)
        } else {
            self.repo.diff(path, staged, FULL_CONTEXT)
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
        if let Ok(patch) = self.read_patch(&path, staged) {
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

    /// True when the pane already shows what the cursor is on, so a move needs
    /// no work. A cursor on a directory or a header counts as current: VS Code
    /// keeps the last file open when you select a folder, and so do we.
    fn preview_is_current(&self) -> bool {
        let Some(path) = self.selected_path() else {
            return true;
        };
        let staged = self.selected_staged_side();
        self.diff
            .as_ref()
            .is_some_and(|diff| diff.path == path && diff.staged == staged)
    }

    /// Note that the cursor moved. The read itself is deferred to `tick`, so a
    /// held `j` ends up running one `git diff` instead of one per row.
    fn queue_preview(&mut self) {
        if self.preview_is_current() {
            self.preview_at = None;
            return;
        }
        // A headless replay has no clock and no loop, so it reads right away.
        if self.synchronous {
            self.preview_at = None;
            self.preview_selected();
        } else {
            self.preview_at = Some(std::time::Instant::now());
        }
    }

    /// Read the selected file into the pane without taking the keys. Never
    /// moves focus: the user is still walking the list.
    fn preview_selected(&mut self) {
        if self.place != Place::Changes || self.preview_is_current() {
            return;
        }
        let Some(path) = self.selected_path().map(str::to_owned) else {
            return;
        };
        let staged = self.selected_staged_side();
        self.open_diff(path, staged, false);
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

        // While the list's filter is being typed it owns every key, including
        // `z`, the digits and `f1`: a letter is a letter before it is a
        // shortcut.
        if self.filtering {
            return self.handle_filter_key(key);
        }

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

        // A running fetch can be stopped from anywhere, and a failed one can
        // be retried on the real terminal — both are global, like ctrl-c.
        if ctrl && matches!(key.code, KeyCode::Char('k')) && self.sync.is_some() {
            self.cancel_sync();
            return true;
        }
        if self.auth.is_some() && matches!(key.code, KeyCode::Char('p')) {
            // The notice already says "press p"; taking it consumes the offer so
            // a second press does not re-run a command that already succeeded.
            return true;
        }

        // Function keys can never be text, so they work even inside the
        // composer, where `?` and `,` are characters the user wants to type.
        // F1 settings, F2 the key reference — the pair every desktop app has.
        if key.code == KeyCode::F(1) && !matches!(self.overlay, Some(Overlay::Settings { .. })) {
            self.overlay = Some(Overlay::Settings {
                selected: self.settings_row.min(Setting::ALL.len() - 1),
            });
            return true;
        }
        if key.code == KeyCode::F(2) && !matches!(self.overlay, Some(Overlay::Help { .. })) {
            self.overlay = Some(Overlay::Help { offset: 0 });
            return true;
        }

        if self.overlay.is_some() {
            return match self.overlay {
                Some(Overlay::Composer(_)) => self.handle_composer_key(key),
                Some(Overlay::Confirm(_)) => self.handle_confirm_key(key),
                Some(Overlay::Jobs) => self.handle_jobs_key(key, ctrl),
                Some(Overlay::Prompt(_)) => self.handle_prompt_key(key, ctrl),
                Some(Overlay::Reset(_)) => self.handle_reset_key(key),
                Some(Overlay::Scope(_)) => self.handle_scope_key(key),
                Some(Overlay::Help { offset }) => {
                    let height = self.screen_height;
                    self.handle_help_key(key, offset, height)
                }
                Some(Overlay::Settings { .. }) => self.handle_settings_key(key),
                None => false,
            };
        }

        // Settings sit beside the reference for the same reason: `,` is the
        // editor's muscle memory (Ctrl+,) and there is nothing else to bind it
        // to once the overlay is open.
        if matches!(key.code, KeyCode::Char(','))
            && !(self.place == Place::Changes && self.diff.as_ref().is_some_and(|d| d.searching))
        {
            self.overlay = Some(Overlay::Settings {
                selected: self.settings_row.min(Setting::ALL.len() - 1),
            });
            return true;
        }

        // The reference is reachable from every surface, including from inside
        // a search box, because "which key was it" is exactly what a user asks
        // while stuck.
        if matches!(key.code, KeyCode::Char('?')) || key.code == KeyCode::F(2) {
            self.overlay = Some(Overlay::Help { offset: 0 });
            return true;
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
            KeyCode::Char('3') => {
                self.enter_place(Place::Branches);
                return true;
            }
            KeyCode::Char('4') => {
                self.enter_place(Place::Stash);
                return true;
            }
            KeyCode::Char('5') => {
                self.enter_place(Place::Merge);
                return true;
            }
            _ => {}
        }

        // `z` zooms the pane you are in (tmux's key for the same idea). Nothing
        // resizes by itself: the layout only moves when asked.
        if key.code == KeyCode::Char('z') && !ctrl && !self.pending_g {
            let has_pane = match self.place {
                Place::Changes => true,
                Place::History => self.history.inspector.is_some(),
                Place::Stash => self.stash.peek.is_some(),
                Place::Branches | Place::Merge => false,
            };
            if has_pane {
                self.zoomed = !self.zoomed;
                return true;
            }
        }

        // `[` and `]` are prefixes in helix: they take one more key and name a
        // direction. `]h` / `[h` are the next and previous change block, the
        // motion that matters in a long patch.
        if let Some(direction) = self.pending_bracket.take() {
            let forward = direction == ']';
            match key.code {
                KeyCode::Char('h') => {
                    if forward {
                        self.diff_next();
                    } else {
                        self.diff_previous_hunk();
                    }
                    return true;
                }
                KeyCode::Char('s') => {
                    self.jump_group(forward);
                    return true;
                }
                KeyCode::Esc => return true,
                _ => {}
            }
        }
        if matches!(key.code, KeyCode::Char('[') | KeyCode::Char(']')) && !ctrl {
            if let KeyCode::Char(direction) = key.code {
                self.pending_bracket = Some(direction);
            }
            return true;
        }

        // `gg` is top and `ge` is bottom, so a lone `g` is a prefix: it waits
        // for one more key and does nothing by itself, like helix.
        if self.pending_g {
            self.pending_g = false;
            match key.code {
                KeyCode::Char('g') => {
                    self.jump_edge(false);
                    return true;
                }
                KeyCode::Char('e') => {
                    self.jump_edge(true);
                    return true;
                }
                KeyCode::Esc => return true,
                _ => {}
            }
        }
        if key.code == KeyCode::Char('g') && !ctrl {
            self.pending_g = true;
            return true;
        }

        match self.place {
            Place::History => {
                // The inspector is a pane with its own keys, so `Tab` moves
                // between it and the list instead of guessing from what is open.
                if self.history.inspector.is_some() && self.focus == Focus::Inspector {
                    return self.handle_inspector_key(key, ctrl);
                }
                return self.handle_history_key(key, ctrl);
            }
            Place::Branches => return self.handle_branches_key(key, ctrl),
            Place::Stash => return self.handle_stash_key(key, ctrl),
            Place::Merge => return self.handle_merge_key(key, ctrl),
            Place::Changes => {}
        }

        match self.focus {
            Focus::Worktree => self.handle_worktree_key(key, ctrl),
            Focus::Diff => self.handle_diff_key(key, ctrl),
            Focus::Inspector => self.handle_inspector_key(key, ctrl),
        }
    }

    fn handle_worktree_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        // The filter is a small text box in the footer; while it has the keys,
        // nothing else sees them.
        if self.filtering {
            return self.handle_filter_key(key);
        }
        match key.code {
            // `/` narrows the list, like `/` in the patch searches what is on
            // the right. It keeps whatever was typed so it can be amended.
            KeyCode::Char('/') => self.start_filter(),
            // Control combinations first: `ctrl-k` must not fall through to the
            // plain `k` arm below.
            KeyCode::Char('k') if ctrl => self.cancel_jobs(),
            KeyCode::Char('z') if ctrl => self.request_undo_commit(),
            KeyCode::Char('f') if ctrl => {
                let page = self.page_height() as isize;
                self.move_selection(page);
            }
            KeyCode::Char('b') if ctrl => {
                let page = self.page_height() as isize;
                self.move_selection(-page);
            }
            // Sections, by the same four keys the patch uses for change blocks.
            KeyCode::Char('j') | KeyCode::Char('l') | KeyCode::Enter | KeyCode::Right if ctrl => {
                self.jump_group(true)
            }
            KeyCode::Char('k') | KeyCode::Char('h') | KeyCode::Backspace | KeyCode::Left
                if ctrl =>
            {
                self.jump_group(false)
            }
            KeyCode::F(3) => self.overlay = Some(Overlay::Jobs),
            // `esc` takes the filter off before it means anything else: a
            // narrowed list is the only thing on this screen `esc` can undo.
            KeyCode::Esc if self.filtering_list() => {
                self.filter.clear();
                self.keep_selection();
                self.select_after_filter(None);
            }
            KeyCode::Char('q') | KeyCode::Esc => self.request_quit(),
            KeyCode::Char('e') => self.open_in_editor(),
            KeyCode::Char('j') | KeyCode::Down => self.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_selection(-1),
            KeyCode::Char('g') | KeyCode::Home => self.select_edge(false),
            KeyCode::Char('G') | KeyCode::End => self.select_edge(true),
            KeyCode::PageDown => self.move_selection(10),
            KeyCode::PageUp => self.move_selection(-10),
            // `Tab` moves the keys to the other pane, the way lazygit does, and
            // opens the selected patch first when there is nothing to move to.
            KeyCode::Tab | KeyCode::BackTab => {
                if self.diff.is_some() {
                    self.focus = Focus::Diff;
                } else {
                    self.open_selected();
                }
            }
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => {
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
                let on = if self.layout == Layout::Tree {
                    "tree"
                } else {
                    "flat"
                };
                // Rebuild before saying anything: a notice about a layout that
                // is not on screen yet reads as a lie in a headless frame.
                self.rebuild();
                self.notice = Some(format!("{on} view"));
            }
            KeyCode::Char(' ') => self.stage_selection(),
            KeyCode::Char('m') => self.toggle_mark(),
            // Shift-J/K extends the mark range; plain j/k only moves.
            KeyCode::Char('J') => self.extend_marks(1),
            KeyCode::Char('K') => self.extend_marks(-1),
            KeyCode::Char('x') => self.discard_selection(),
            KeyCode::Char('c') => self.open_composer(false),
            KeyCode::Char('a') => self.open_composer(true),
            _ => return false,
        }
        true
    }

    /// The top or the bottom of whatever list the cursor is in.
    fn jump_edge(&mut self, end: bool) {
        let last = |len: usize| len.saturating_sub(1);
        match self.place {
            Place::Changes => {
                if self.focus == Focus::Diff {
                    let last = self.diff.as_ref().map_or(0, |diff| last(diff.model.len()));
                    self.diff_jump(if end { last } else { 0 });
                } else {
                    self.select_edge(end);
                }
            }
            Place::History => {
                if self.history.inspector.is_some() {
                    let height = self.history_height;
                    let delta = if end {
                        height as isize
                    } else {
                        -(height as isize)
                    };
                    self.history.inspector_select(delta, height);
                    self.open_inspector_file(false);
                } else {
                    self.history.select_edge(end, self.history_height);
                }
            }
            Place::Branches => self.branches.select_edge(end, self.branches_height),
            Place::Stash => {
                if self.stash.peek.is_some() {
                    let height = self.stash_height;
                    let delta = if end {
                        height as isize
                    } else {
                        -(height as isize)
                    };
                    self.stash.peek_move(delta, height, self.diff_layout);
                } else {
                    let height = self.stash_height;
                    self.stash.selected = if end { last(self.stash.len()) } else { 0 };
                    self.stash.ensure_visible(height);
                }
            }
            Place::Merge => {}
        }
    }

    fn handle_diff_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        if self.diff.is_none() {
            self.focus = Focus::Worktree;
            return true;
        }
        match key.code {
            // `Ctrl+hjkl` moves by change block, the way the arrows would move by
            // line. Terminals without the kitty keyboard protocol send `Ctrl+j`
            // as Enter and `Ctrl+h` as Backspace, so both spellings are accepted.
            KeyCode::Char('j') | KeyCode::Char('l') | KeyCode::Enter | KeyCode::Right if ctrl => {
                self.diff_next()
            }
            KeyCode::Char('k') | KeyCode::Char('h') | KeyCode::Backspace | KeyCode::Left
                if ctrl =>
            {
                self.diff_previous_hunk()
            }
            KeyCode::Char('q') => self.request_quit(),
            KeyCode::Tab | KeyCode::BackTab => self.focus = Focus::Worktree,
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
            KeyCode::Char('e') => self.open_in_editor(),
            KeyCode::Char('j') | KeyCode::Down => self.diff_move(1),
            KeyCode::Char('k') | KeyCode::Up => self.diff_move(-1),
            KeyCode::PageDown => self.diff_page(1),
            KeyCode::PageUp => self.diff_page(-1),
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
            KeyCode::Char('f') if ctrl => self.diff_page(1),
            KeyCode::Char('b') if ctrl => self.diff_page(-1),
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

    /// One screen of patch rows, or one screen of file rows.
    fn page_height(&self) -> usize {
        self.screen_height.saturating_sub(5).max(3)
    }

    fn diff_page(&mut self, pages: isize) {
        let height = self.page_height();
        if let Some(diff) = self.active_diff_mut() {
            diff.page_by(pages, height);
        }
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

    /// The patch the keys are driving: the worktree diff in Changes, the commit
    /// patch while the history inspector has the keys.
    fn active_diff_mut(&mut self) -> Option<&mut DiffState> {
        match self.place {
            Place::Changes => self.diff.as_mut(),
            Place::History => self
                .history
                .inspector
                .as_mut()
                .and_then(|inspector| inspector.patch.as_mut()),
            Place::Branches | Place::Stash | Place::Merge => None,
        }
    }

    fn diff_next(&mut self) {
        let Some(diff) = self.active_diff_mut() else {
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
                    diff.jump_to_top(row, HUNK_LEAD);
                }
            }
        }
    }

    fn diff_previous_hunk(&mut self) {
        let Some(diff) = self.active_diff_mut() else {
            return;
        };
        if let Some(row) = diff.model.previous_hunk(diff.row.saturating_sub(1)) {
            diff.jump_to_top(row, HUNK_LEAD);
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
        self.cursor_marks()
    }

    /// Which section a row belongs to: the nearest header above it.
    pub fn group_at(&self, row: usize) -> Option<Group> {
        if self.rows.is_empty() {
            return None;
        }
        let row = row.min(self.rows.len() - 1);
        self.rows[..=row].iter().rev().find_map(|row| match row {
            Row::Header { group, .. } => Some(*group),
            Row::Dir { group, .. } => Some(*group),
            Row::Entry { .. } => None,
        })
    }

    /// Mark or unmark every file the cursor covers. On a directory that is
    /// everything beneath it, so `m` on `src/` then `space` stages the lot.
    pub fn toggle_mark(&mut self) {
        let marks = self.cursor_marks();
        if marks.is_empty() {
            return;
        }
        let all_marked = marks.iter().all(|mark| self.marked.contains(mark));
        if all_marked {
            self.marked.retain(|existing| !marks.contains(existing));
            if self.marked.is_empty() {
                self.mark_anchor = None;
            }
        } else {
            for mark in marks {
                if !self.marked.contains(&mark) {
                    self.marked.push(mark);
                }
            }
            self.mark_anchor = Some(self.selected);
        }
    }

    /// The (path, group) pairs the row under the cursor covers.
    fn cursor_marks(&self) -> Vec<Mark> {
        let group = self.group_at(self.selected);
        match self.rows.get(self.selected) {
            Some(Row::Entry { index, .. }) => {
                let Some(entry) = self.snapshot.entries.get(*index) else {
                    return Vec::new();
                };
                group
                    .map(|group| Mark {
                        path: entry.path.clone(),
                        group,
                    })
                    .into_iter()
                    .collect()
            }
            Some(Row::Dir { group, path, .. }) => {
                let prefix = format!("{path}/");
                self.snapshot
                    .entries
                    .iter()
                    .filter(|entry| entry.path.starts_with(&prefix) && belongs(entry, *group))
                    .map(|entry| Mark {
                        path: entry.path.clone(),
                        group: *group,
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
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
        // Deleting a branch, a tag or a remote references it by name: the name
        // is short, unique and impossible to type by accident.
        let named = match &pending {
            Pending::DeleteBranch { name, .. }
            | Pending::DeleteTag(name)
            | Pending::RemoveRemote(name) => Some(name.clone()),
            Pending::DropStash(reference) => Some(reference.clone()),
            _ => None,
        };
        if let Some(name) = named {
            return Confirm::Typed {
                pending,
                expected: name,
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
            let Some(Row::Entry { index, .. }) = self.rows.get(row) else {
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
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::F(3) => self.overlay = None,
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
            Pending::DeleteBranch { name, force } => {
                self.submit(Op::DeleteBranch { name, force });
            }
            Pending::DeleteTag(name) => self.submit(Op::DeleteTag(name)),
            Pending::RemoveRemote(name) => self.submit(Op::RemoveRemote(name)),
            Pending::DropStash(reference) => self.submit(Op::StashDrop(reference)),
            Pending::Merge(rev) => self.submit(Op::Merge(rev)),
            Pending::Rebase(rev) => self.submit(Op::Rebase(rev)),
            Pending::ForcePush { .. } => {
                if let Some(request) = self.force_push.take() {
                    self.start_sync(request);
                }
            }
            Pending::Abort => {
                self.resolver = None;
                self.submit(Op::Abort);
            }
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
                        .find(|row| !matches!(self.rows[*row], Row::Header { .. }))
                } else {
                    (edge..self.rows.len())
                        .find(|row| !matches!(self.rows[*row], Row::Header { .. }))
                };
                if let Some(row) = found {
                    self.selected = row;
                    self.keep_cursor_visible();
                    self.queue_preview();
                }
                return;
            }
            if !matches!(self.rows[index as usize], Row::Header { .. }) {
                self.selected = index as usize;
                self.keep_cursor_visible();
                self.queue_preview();
                return;
            }
        }
    }

    /// Move the cursor to the first entry of the next (or previous) group.
    fn jump_group(&mut self, forward: bool) {
        let groups = [
            Group::Staged,
            Group::Changes,
            Group::Conflicts,
            Group::Untracked,
        ];
        let current = self.group_at(self.selected);
        let target = if forward {
            groups
                .iter()
                .copied()
                .skip_while(|group| Some(*group) != current)
                .skip(1)
                .find(|group| self.has_entries(*group))
        } else {
            groups
                .iter()
                .rev()
                .copied()
                .skip_while(|group| Some(*group) != current)
                .skip(1)
                .find(|group| self.has_entries(*group))
        };
        let Some(group) = target else {
            return;
        };
        if let Some(index) = self.rows.iter().position(|row| match row {
            Row::Header { .. } => false,
            _ => self.group_at_row(row) == Some(group),
        }) {
            self.selected = index;
            self.keep_cursor_visible();
            self.queue_preview();
        }
    }

    fn has_entries(&self, group: Group) -> bool {
        self.rows
            .iter()
            .any(|row| !matches!(row, Row::Header { .. }) && self.group_at_row(row) == Some(group))
    }

    /// Which group a row belongs to, without needing its index.
    fn group_at_row(&self, row: &Row) -> Option<Group> {
        let position = self.rows.iter().position(|candidate| candidate == row)?;
        self.group_at(position)
    }

    fn select_edge(&mut self, last: bool) {
        let position = if last {
            self.rows
                .iter()
                .rposition(|row| !matches!(row, Row::Header { .. }))
        } else {
            self.rows
                .iter()
                .position(|row| !matches!(row, Row::Header { .. }))
        };
        if let Some(index) = position {
            self.selected = index;
            self.keep_cursor_visible();
            self.queue_preview();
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
                self.focus = Focus::Worktree;
                // Always re-read: a commit made in the worktree pane changes
                // what the log should show, and `reload` keeps the cursor on
                // the same commit when it is still in the list.
                self.history.reload(&self.repo);
            }
            Place::Branches => {
                self.overlay = None;
                self.branches.reload(&self.repo);
            }
            Place::Stash => {
                self.overlay = None;
                self.stash.reload(&self.repo);
                self.stash.load_stats(&self.repo);
            }
            Place::Merge => {
                self.overlay = None;
                // Entering the place is how a user says "show me the conflicts";
                // the first one is the only sensible default, and an already
                // open file is kept so a detour through another place does not
                // throw the choices away.
                let still = self
                    .resolver
                    .as_ref()
                    .map(|resolver| resolver.path.clone())
                    .filter(|path| !path.is_empty());
                let path = still.or_else(|| self.first_conflict());
                match path {
                    Some(path) => self.open_resolver(&path),
                    None => {
                        self.resolver = None;
                        self.notice = Some("no conflicted files".to_owned());
                    }
                }
            }
            Place::Changes => {
                self.history.close_inspector();
                self.stash.close_peek();
                if let Err(err) = self.refresh_quiet() {
                    self.notice = Some(format!("refresh failed: {err}"));
                }
            }
        }
    }

    /// Re-read whichever place is on screen after something changed the
    /// repository. Cheap: each place reads only what it shows.
    fn reload_places(&mut self) {
        if let Err(err) = self.refresh_quiet() {
            self.notice = Some(format!("refresh failed: {err}"));
        }
        self.history.reload(&self.repo);
        self.branches.reload(&self.repo);
        self.stash.reload(&self.repo);
        // A finished continue/abort leaves the resolver stale: reload the file
        // that is open, and drop it when it is no longer conflicted at all.
        if let Some(path) = self.resolver.as_ref().map(|resolver| resolver.path.clone()) {
            let still = self
                .snapshot
                .entries
                .iter()
                .any(|entry| entry.kind == Kind::Unmerged && entry.path == path);
            if still {
                self.open_resolver(&path);
            } else {
                self.resolver = None;
            }
        }
    }

    // ---- branches, remotes, tags ---------------------------------------

    fn handle_branches_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        let height = self.branches_height;
        let half = (height / 2).max(1) as isize;
        match key.code {
            KeyCode::Char('q') => self.request_quit(),
            KeyCode::Esc => self.enter_place(Place::Changes),
            KeyCode::Tab => {
                let next = self.branches.section.next();
                self.branches.switch(next);
            }
            KeyCode::BackTab => {
                let previous = self.branches.section.previous();
                self.branches.switch(previous);
            }
            KeyCode::Char('j') | KeyCode::Down => self.branches.move_selection(1, height),
            KeyCode::Char('k') | KeyCode::Up => self.branches.move_selection(-1, height),
            KeyCode::Char('d') if ctrl => self.branches.move_selection(half, height),
            KeyCode::Char('u') if ctrl => self.branches.move_selection(-half, height),
            KeyCode::Char('g') | KeyCode::Home => self.branches.select_edge(false, height),
            KeyCode::Char('G') | KeyCode::End => self.branches.select_edge(true, height),
            KeyCode::Char('r') => self.branches.reload(&self.repo),
            KeyCode::Char('f') => self.start_sync(SyncRequest::new(sync::Kind::Fetch)),
            KeyCode::Char('p') => self.push_current(),
            KeyCode::Char('P') => self.push_current_force(),
            KeyCode::Char('l') => self.start_sync(SyncRequest::new(sync::Kind::Pull)),
            KeyCode::Char('n') => self.new_ref_prompt(),
            KeyCode::Char('R') => self.start_prompt(PromptKind::RenameBranch {
                from: self.branches.selected_name().unwrap_or_default().to_owned(),
            }),
            KeyCode::Char('d') => self.delete_selected_ref(),
            KeyCode::Char('u') => self.start_prompt(PromptKind::Upstream {
                branch: self.branches.selected_name().unwrap_or_default().to_owned(),
            }),
            KeyCode::Char('U') => {
                if let Some(name) = self.branches.selected_remote().map(|r| r.name.clone()) {
                    self.start_prompt(PromptKind::RemoteUrl { name, push: false });
                }
            }
            KeyCode::Char('m') => self.merge_selected(),
            KeyCode::Char('b') => self.rebase_onto_selected(),
            KeyCode::Enter => self.checkout_selected(),
            _ => return false,
        }
        true
    }

    /// `n` does the natural thing for the section: a branch, a remote, or a tag.
    fn new_ref_prompt(&mut self) {
        match self.branches.section {
            Section::Local => self.start_prompt(PromptKind::Branch {
                at: "HEAD".to_owned(),
            }),
            Section::Remotes => self.start_prompt(PromptKind::AddRemote {
                name: String::new(),
            }),
            Section::Tags => {
                let at = self.branches.selected_oid().unwrap_or("HEAD").to_owned();
                self.start_prompt(PromptKind::Tag { at });
            }
        }
    }

    fn delete_selected_ref(&mut self) {
        match self.branches.section {
            Section::Local => {
                let Some(branch) = self.branches.selected_branch() else {
                    return;
                };
                if branch.head {
                    self.notice = Some("that is the current branch — switch first".to_owned());
                    return;
                }
                let pending = Pending::DeleteBranch {
                    name: branch.name.clone(),
                    // An unmerged branch needs `-D`; ask git first, so the user
                    // is not told "not fully merged" after confirming.
                    force: branch.ahead > 0,
                };
                self.ask(pending, KeyCode::Char('d'));
            }
            Section::Remotes => {
                let Some(remote) = self.branches.selected_remote() else {
                    return;
                };
                if remote.is_head {
                    self.notice = Some("that is a symbolic ref, not a branch".to_owned());
                    return;
                }
                self.notice = Some(
                    "delete a remote-tracking branch with `git fetch --prune` on the remote"
                        .to_owned(),
                );
            }
            Section::Tags => {
                let Some(tag) = self.branches.selected_tag() else {
                    return;
                };
                let pending = Pending::DeleteTag(tag.name.clone());
                self.ask(pending, KeyCode::Char('d'));
            }
        }
    }

    fn checkout_selected(&mut self) {
        match self.branches.section {
            Section::Local => {
                let Some(branch) = self.branches.selected_branch() else {
                    return;
                };
                if branch.head {
                    self.notice = Some("already on that branch".to_owned());
                    return;
                }
                let name = branch.name.clone();
                match self.repo.blockers_for_checkout(&name) {
                    Ok(paths) if !paths.is_empty() => {
                        self.notice = Some(format!(
                            "{} would be overwritten — commit or stash it first",
                            paths.join(", ")
                        ));
                    }
                    Ok(_) => self.submit(Op::CheckoutBranch(name)),
                    Err(err) => self.notice = Some(err.to_string()),
                }
            }
            Section::Remotes => {
                let Some(remote) = self.branches.selected_remote() else {
                    return;
                };
                if remote.is_head {
                    return;
                }
                // `origin/feature` → a local branch `feature` that tracks it, the
                // same gesture VS Code offers for a remote branch.
                self.start_prompt(PromptKind::Branch {
                    at: remote.name.clone(),
                });
            }
            Section::Tags => {
                self.notice =
                    Some("tags are immutable — check out the commit they name".to_owned());
            }
        }
    }

    fn merge_selected(&mut self) {
        let Some(rev) = self.branches.selected_name().map(str::to_owned) else {
            return;
        };
        self.ask(Pending::Merge(rev), KeyCode::Char('m'));
    }

    fn rebase_onto_selected(&mut self) {
        let Some(rev) = self.branches.selected_name().map(str::to_owned) else {
            return;
        };
        self.ask(Pending::Rebase(rev), KeyCode::Char('b'));
    }

    // ---- stash ---------------------------------------------------------

    fn handle_stash_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        if self.stash.peek.is_some() {
            return self.handle_peek_key(key, ctrl);
        }
        let height = self.stash_height;
        let half = (height / 2).max(1) as isize;
        match key.code {
            KeyCode::Char('q') => self.request_quit(),
            KeyCode::Esc => self.enter_place(Place::Changes),
            KeyCode::Char('j') | KeyCode::Down => self.stash.move_selection(1, height),
            KeyCode::Char('k') | KeyCode::Up => self.stash.move_selection(-1, height),
            KeyCode::Char('d') if ctrl => self.stash.move_selection(half, height),
            KeyCode::Char('u') if ctrl => self.stash.move_selection(-half, height),
            KeyCode::Char('g') | KeyCode::Home => {
                self.stash.selected = 0;
                self.stash.ensure_visible(height);
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.stash.selected = self.stash.len().saturating_sub(1);
                self.stash.ensure_visible(height);
            }
            KeyCode::Char('r') => {
                self.stash.reload(&self.repo);
                self.stash.load_stats(&self.repo);
            }
            KeyCode::Char('s') => {
                self.overlay = Some(Overlay::Scope(ScopeMenu {
                    scope: self.stash.scope,
                }))
            }
            KeyCode::Char('a') => {
                if let Some(reference) = self.stash.selected_reference() {
                    self.submit(Op::StashApply(Some(reference.to_owned())));
                }
            }
            KeyCode::Char('p') => {
                if let Some(reference) = self.stash.selected_reference() {
                    self.submit(Op::StashPop(Some(reference.to_owned())));
                }
            }
            KeyCode::Char('d') => {
                if let Some(reference) = self.stash.selected_reference() {
                    let pending = Pending::DropStash(reference.to_owned());
                    self.ask(pending, KeyCode::Char('d'));
                }
            }
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => {
                self.stash.open_peek(&self.repo, self.diff_layout);
            }
            _ => return false,
        }
        true
    }

    fn handle_peek_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        let height = self.stash_height;
        match key.code {
            KeyCode::Char('q') => self.request_quit(),
            KeyCode::Esc | KeyCode::Char('h') | KeyCode::Left | KeyCode::Backspace => {
                self.stash.close_peek();
            }
            KeyCode::Char('j') | KeyCode::Down => self.stash.peek_move(1, height, self.diff_layout),
            KeyCode::Char('k') | KeyCode::Up => self.stash.peek_move(-1, height, self.diff_layout),
            KeyCode::Char('d') if ctrl => self.stash.peek_move(10, height, self.diff_layout),
            KeyCode::Char('u') if ctrl => self.stash.peek_move(-10, height, self.diff_layout),
            KeyCode::Char('|') => {
                self.diff_layout = self.diff_layout.next();
                self.stash.open_selected_file(self.diff_layout);
            }
            KeyCode::Char('g') | KeyCode::Home => {
                if let Some(peek) = &mut self.stash.peek {
                    peek.selected = 0;
                    peek.offset = 0;
                }
                self.stash.open_selected_file(self.diff_layout);
            }
            KeyCode::Char('G') | KeyCode::End => {
                let last = self
                    .stash
                    .peek
                    .as_ref()
                    .map(|peek| peek.files.len().saturating_sub(1))
                    .unwrap_or(0);
                if let Some(peek) = &mut self.stash.peek {
                    peek.selected = last;
                }
                self.stash.open_selected_file(self.diff_layout);
            }
            _ => return false,
        }
        true
    }

    fn handle_scope_key(&mut self, key: KeyEvent) -> bool {
        let Some(Overlay::Scope(mut menu)) = self.overlay.take() else {
            return false;
        };
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {}
            // Choosing moves the marker; `enter` is the commit of that choice,
            // so a wrong key is still cheap to undo. The overlay goes back so
            // the frame shows which scope is picked.
            KeyCode::Char('s') | KeyCode::Char('t') | KeyCode::Char('u') => {
                menu.scope = match key.code {
                    KeyCode::Char('s') => Scope::Staged,
                    KeyCode::Char('t') => Scope::Tracked,
                    _ => Scope::Untracked,
                };
                self.overlay = Some(Overlay::Scope(menu));
                return true;
            }
            KeyCode::Enter => {
                self.stash.scope = menu.scope;
                self.submit(Op::StashPush {
                    scope: menu.scope,
                    message: None,
                });
            }
            _ => {
                self.overlay = Some(Overlay::Scope(menu));
                return false;
            }
        }
        true
    }

    // ---- merge / conflict resolver -------------------------------------

    /// The first unmerged path the status knows about, in list order, so the
    /// merge place opens on the same file the Changes list shows first.
    fn selected_is_unmerged(&self) -> bool {
        match self.rows.get(self.selected) {
            Some(Row::Entry { index, .. }) => self
                .snapshot
                .entries
                .get(*index)
                .is_some_and(|entry| entry.kind == Kind::Unmerged),
            _ => false,
        }
    }

    fn first_conflict(&self) -> Option<String> {
        self.snapshot
            .entries
            .iter()
            .find(|entry| entry.kind == Kind::Unmerged)
            .map(|entry| entry.path.clone())
    }

    fn open_resolver(&mut self, path: &str) {
        match Resolver::load(&self.repo, path) {
            Ok(resolver) => {
                self.resolver = Some(resolver);
                self.notice = None;
            }
            Err(err) => {
                self.resolver = None;
                self.notice = Some(format!("could not read {path}: {err}"));
            }
        }
    }

    fn handle_merge_key(&mut self, key: KeyEvent, _ctrl: bool) -> bool {
        let Some(resolver) = self.resolver.as_mut() else {
            // Nothing to resolve: `esc` leaves, anything else explains why the
            // keys do nothing instead of failing silently.
            if matches!(key.code, KeyCode::Esc | KeyCode::Char('q')) {
                self.enter_place(Place::Changes);
            } else if key.code == KeyCode::Char('r') {
                self.enter_place(Place::Merge);
            }
            return true;
        };
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => {
                self.overlay = None;
                self.request_quit();
            }
            KeyCode::Char('j') | KeyCode::Down => resolver.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => resolver.move_selection(-1),
            KeyCode::Char('g') | KeyCode::Home => {
                resolver.selected = 0;
            }
            KeyCode::Char('G') | KeyCode::End => {
                resolver.selected = resolver.conflicts().saturating_sub(1);
            }
            KeyCode::Char('o') => resolver.choose(Choice::Ours),
            KeyCode::Char('t') => resolver.choose(Choice::Theirs),
            KeyCode::Char('b') => resolver.choose(Choice::Both),
            KeyCode::Char('x') => resolver.choose(Choice::Neither),
            KeyCode::Char('r') => resolver.choose(Choice::Base),
            KeyCode::Char('u') => resolver.undo(),
            KeyCode::Char('s') => match resolver.save(&self.repo) {
                Ok(()) => self.notice = Some(format!("saved {}", resolver.path)),
                Err(err) => self.notice = Some(format!("save failed: {err}")),
            },
            KeyCode::Char('m') => {
                let path = resolver.path.clone();
                match resolver.save(&self.repo) {
                    Ok(()) => {
                        self.notice = Some(format!("saved and staged {path}"));
                        // Staging clears the unmerged index entries, which is
                        // what makes the file count as resolved downstream.
                        self.submit(Op::Stage(vec![path]));
                        self.advance_resolver();
                    }
                    Err(err) => self.notice = Some(format!("save failed: {err}")),
                }
            }
            KeyCode::Char('c') => self.request_continue(),
            KeyCode::Char('a') => self.request_abort(),
            KeyCode::Char('n') => self.advance_resolver(),
            _ => return false,
        }
        true
    }

    /// Move to the next conflicted file, or say the list is done.
    fn advance_resolver(&mut self) {
        let current = self.resolver.as_ref().map(|resolver| resolver.path.clone());
        let next = self
            .snapshot
            .entries
            .iter()
            .filter(|entry| entry.kind == Kind::Unmerged)
            .map(|entry| entry.path.clone())
            .find(|path| Some(path) != current.as_ref());
        match next {
            Some(path) => self.open_resolver(&path),
            None => {
                self.resolver = None;
                self.notice = Some("every conflict is resolved — c continues".to_owned());
            }
        }
    }

    fn request_continue(&mut self) {
        let Some(resolver) = self.resolver.as_ref() else {
            self.notice = Some("no conflicted file is open".to_owned());
            return;
        };
        // Continuing with markers still in the tree is how a broken merge gets
        // committed; the count is the reason, so name it.
        if resolver.unresolved() > 0 {
            self.notice = Some(format!(
                "{} conflict{} still unresolved — resolve them, then s to save and m to stage",
                resolver.unresolved(),
                plural(resolver.unresolved())
            ));
            return;
        }
        self.submit(Op::Continue);
    }

    fn request_abort(&mut self) {
        self.overlay = Some(Overlay::Confirm(Confirm::Again {
            pending: Pending::Abort,
            key: KeyCode::Char('a'),
            ctrl: false,
            hint: "press a again to abort the operation — the work in it is lost".to_owned(),
        }));
    }

    // ---- sync ----------------------------------------------------------

    /// Start a fetch/pull/push. Only one runs at a time; a second request while
    /// one is in flight is refused with a sentence rather than silently queued,
    /// because two syncs on the same refs is never what the user meant.
    pub fn start_sync(&mut self, request: SyncRequest) {
        if self.sync.is_some() {
            self.notice = Some("a fetch or push is already running — ctrl-k cancels it".to_owned());
            return;
        }
        self.notice = Some(format!("{} …", request.label()));
        self.auth = None;
        match sync::Sync::start(&self.repo, request.clone()) {
            Ok(mut job) => {
                if self.synchronous {
                    // No event loop to pump in a replayed frame: run it to the
                    // end so the printed frame shows the result.
                    let events = job.wait(std::time::Duration::from_secs(120));
                    self.sync = Some(job);
                    self.sync_request = Some(request);
                    self.apply_sync_events(events);
                    self.sync = None;
                    self.sync_request = None;
                } else {
                    self.sync_request = Some(request);
                    self.sync = Some(job);
                }
            }
            Err(err) => self.notice = Some(format!("could not start git: {err}")),
        }
    }

    /// Apply events drained by [`App::poll_sync`]. Split out so the synchronous
    /// path can reuse it without a second thread.
    fn apply_sync_events(&mut self, events: Vec<SyncEvent>) {
        if events.is_empty() {
            return;
        }
        for event in events {
            match event {
                SyncEvent::Progress(line) => self.notice = Some(line),
                SyncEvent::Message(line) => {
                    if !line.trim().is_empty() {
                        self.notice = Some(line);
                    }
                }
                SyncEvent::Finished(result) => match result {
                    Ok(sentence) => {
                        self.notice = Some(sentence);
                        self.auth = None;
                    }
                    Err(err) => {
                        if let Some(hint) = err.strip_prefix("AUTH:") {
                            self.notice = Some(format!(
                                "{} — press p to run it in the terminal",
                                hint.trim()
                            ));
                            self.auth = self.sync_request.clone();
                        } else {
                            self.notice = Some(err);
                        }
                    }
                },
                SyncEvent::Cancelled => self.notice = Some("cancelled".to_owned()),
            }
        }
        self.reload_places();
    }

    fn push_current(&mut self) {
        let Some(remote) = self.branches.default_remote().map(str::to_owned) else {
            self.notice = Some("no remote configured".to_owned());
            return;
        };
        let branch = self
            .snapshot
            .head
            .branch_name()
            .map(str::to_owned)
            .unwrap_or_default();
        let mut request = SyncRequest::new(sync::Kind::Push).with_remote(remote);
        if !branch.is_empty() {
            request = request.with_branch(branch);
        }
        self.start_sync(request);
    }

    fn push_current_force(&mut self) {
        let Some(remote) = self.branches.default_remote().map(str::to_owned) else {
            self.notice = Some("no remote configured".to_owned());
            return;
        };
        let branch = self
            .snapshot
            .head
            .branch_name()
            .map(str::to_owned)
            .unwrap_or_default();
        let pending = Pending::ForcePush {
            remote: remote.clone(),
            branch: branch.clone(),
        };
        let request = {
            let mut request = SyncRequest::new(sync::Kind::Push).with_remote(remote);
            if !branch.is_empty() {
                request = request.with_branch(branch);
            }
            request.force_lease = true;
            request
        };
        self.force_push = Some(request);
        self.ask(pending, KeyCode::Char('P'));
    }

    /// Run the failed request on the real terminal: the app leaves the alternate
    /// screen, git owns the tty and can ask for a password or a host-key
    /// confirmation, and the UI comes back with the result.
    pub fn take_passthrough(&mut self) -> Option<SyncRequest> {
        self.auth.take()
    }

    /// The editor waiting for the terminal, if the user asked for the handover.
    pub fn take_editor(&mut self) -> Option<(String, Vec<String>)> {
        self.pending_editor.take()
    }

    pub fn after_editor(&mut self, result: Result<String, String>) {
        match result {
            Ok(_) => {
                let _ = self.refresh_quiet();
            }
            Err(err) => self.notice = Some(err),
        }
    }

    /// `e`: open the file under the cursor in the user's editor.
    ///
    /// The line is the one the cursor is on when the patch is open for that
    /// file, so `e` inside a diff lands where you were reading. On a tiling
    /// window manager this must not take the screen away, so the editor is
    /// launched beside this app by default and the watcher refreshes the list
    /// when the file is saved; `GIT_DIFF_EDITOR_SUSPEND=1` opts into the
    /// handover instead.
    fn open_in_editor(&mut self) {
        let Some(path) = self.selected_path() else {
            self.notice = Some(match self.rows.get(self.selected) {
                Some(Row::Dir { .. }) => "a folder is not a file — pick one inside it".to_owned(),
                _ => "nothing to open".to_owned(),
            });
            return;
        };
        let line = self
            .diff
            .as_ref()
            .filter(|diff| diff.path == path)
            .and_then(|diff| diff.cursor_line());
        let editor = editor::editor();
        let argv = editor::argv(&editor, path, line);
        let name = editor::name(&editor);
        let where_ = match line {
            Some(line) => format!("{path} at line {line}"),
            None => path.to_string(),
        };

        if self.synchronous {
            // A frame replay must not leave windows behind.
            self.notice = Some(format!("would open {where_} in {name}"));
            return;
        }

        if editor::suspend_requested() {
            if let Some((program, args)) = argv.split_first() {
                self.pending_editor = Some((program.clone(), args.to_vec()));
            }
            return;
        }

        match editor::spawn(&argv) {
            Ok(()) => self.notice = Some(format!("opened {where_} in {name}")),
            Err(err) => self.notice = Some(err),
        }
    }

    fn cancel_sync(&mut self) {
        if let Some(job) = &mut self.sync {
            job.cancel();
            // `poll_sync` turns the resulting event into a notice; the flag here
            // only makes the frame repaint immediately.
            self.notice = Some("cancelling…".to_owned());
        }
    }

    pub fn after_passthrough(&mut self, result: Result<String, String>) {
        match result {
            Ok(sentence) => self.notice = Some(sentence),
            Err(err) => self.notice = Some(err),
        }
        self.reload_places();
    }

    // ---- confirms ------------------------------------------------------

    /// Ask once (or twice, for the actions that can lose work).
    fn ask(&mut self, pending: Pending, key: KeyCode) {
        self.overlay = Some(Overlay::Confirm(self.confirm_for(pending, key)));
    }

    // ---- history -------------------------------------------------------

    fn handle_history_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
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
                if history.inspector.is_some() {
                    self.focus = Focus::Inspector;
                }
            }
            // `Tab` moves into an inspector that is already open, so a glance
            // back at the list does not mean reopening and refetching it.
            KeyCode::Tab | KeyCode::BackTab => {
                if self.history.inspector.is_some() {
                    self.focus = Focus::Inspector;
                } else {
                    let history = &mut self.history;
                    history.open_inspector(&self.repo);
                    if history.inspector.is_some() {
                        self.focus = Focus::Inspector;
                    }
                }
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
                if history.inspector.is_some() {
                    self.focus = Focus::Inspector;
                }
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
            KeyCode::Char('q') => self.request_quit(),
            // `tab` moves the keys to the file column and keeps the inspector
            // open (a glance, not a reload); `esc` closes it, one level back up.
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Char('h') | KeyCode::Left => {
                self.focus = Focus::Worktree;
            }
            KeyCode::Esc => {
                self.history.close_inspector();
                self.focus = Focus::Worktree;
            }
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
            PromptKind::RenameBranch { .. } => ("rename branch", "  esc keeps the old name"),
            PromptKind::Upstream { .. } => (
                "set upstream",
                "  as remote/branch, e.g. origin/main; empty clears it",
            ),
            PromptKind::AddRemote { .. } => ("add remote", "  name, then the url"),
            PromptKind::AddRemoteUrl { .. } => ("add remote", "  now the url"),
            PromptKind::RemoteUrl { push, .. } => (
                if *push { "push url" } else { "remote url" },
                "  empty leaves it unchanged",
            ),
            PromptKind::RenameRemote { .. } => ("rename remote", "  tracking branches follow"),
        };
        // Renaming starts from the current name: editing it is the common case,
        // and retyping a long branch name is not.
        let value = match &kind {
            PromptKind::RenameBranch { from } | PromptKind::RenameRemote { from } => from.clone(),
            _ => String::new(),
        };
        self.notice = None;
        self.overlay = Some(Overlay::Prompt(Prompt {
            kind,
            title,
            hint,
            value,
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
            PromptKind::RenameBranch { from } => {
                if value.is_empty() {
                    self.notice = Some("a branch needs a name".to_owned());
                } else if value != from {
                    self.submit(Op::RenameBranch { from, to: value });
                }
            }
            PromptKind::Upstream { branch } => {
                // An empty answer is how you stop tracking: it is the only way
                // to undo a wrong `set-upstream`, so it must not be a no-op.
                if value.is_empty() {
                    self.submit(Op::UnsetUpstream(branch));
                } else {
                    self.submit(Op::SetUpstream {
                        branch,
                        upstream: value,
                    });
                }
            }
            PromptKind::AddRemote { name } => {
                if name.is_empty() {
                    if value.is_empty() {
                        self.notice = Some("a remote needs a name".to_owned());
                    } else {
                        self.start_prompt(PromptKind::AddRemoteUrl { name: value });
                    }
                } else {
                    self.apply_remote_url(&name, &value, false);
                }
            }
            PromptKind::AddRemoteUrl { name } => {
                if value.is_empty() {
                    self.notice = Some("a remote needs a url".to_owned());
                } else {
                    self.submit(Op::AddRemote { name, url: value });
                }
            }
            PromptKind::RemoteUrl { name, push } => {
                if value.is_empty() {
                    self.notice = Some("the url is unchanged".to_owned());
                } else {
                    self.apply_remote_url(&name, &value, push);
                }
            }
            PromptKind::RenameRemote { from } => {
                if value.is_empty() {
                    self.notice = Some("a remote needs a name".to_owned());
                } else if value != from {
                    self.submit(Op::RenameRemote { from, to: value });
                }
            }
        }
    }

    fn apply_remote_url(&mut self, name: &str, url: &str, push: bool) {
        self.submit(Op::SetRemoteUrl {
            name: name.to_owned(),
            url: url.to_owned(),
            push,
        });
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

/// Every whitespace-separated word must appear in the path, in the old path of
/// a rename, or in the file name, ignoring case. Empty pattern matches all.
fn matches_filter(pattern: &str, entry: &Entry) -> bool {
    if pattern.trim().is_empty() {
        return true;
    }
    let path = entry.path.to_lowercase();
    let old = entry
        .orig_path
        .as_deref()
        .unwrap_or_default()
        .to_lowercase();
    pattern
        .split_whitespace()
        .all(|word| path.contains(word) || old.contains(word))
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
