//! Application state and key handling.
//!
//! Deliberately a plain struct with plain methods: no global state, no interior
//! mutability, so the headless `--frame` path and the interactive loop drive
//! exactly the same code.

use std::collections::BTreeSet;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::{Deserialize, Serialize};

use crate::branches::{Branches, Section};
use crate::cli::Cli;
use crate::config::{self, Config, Setting};
use crate::diff::patch::HunkSelection;
use crate::diff::unified::{Change, FilePatch, LineKind};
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
use crate::term::input::key_from_token;
use crate::term::theme::{self, Theme};
use crate::ui::commit::Composer;
use crate::ui::palette;

/// The command-line overrides that can change a setting. Kept as a copy so a
/// cycling key can rebuild the effective config without borrowing the `Cli`.
#[derive(Debug, Clone, Copy)]
struct CliOverrides {
    color: Option<crate::cli::ColorMode>,
    no_syntax: bool,
}

impl CliOverrides {
    fn from_cli(cli: &Cli) -> Self {
        Self {
            color: cli.color,
            no_syntax: cli.no_syntax,
        }
    }

    /// The same overlay as `Config::merge`, applied to a config that has been
    /// changed through the settings screen.
    fn apply(self, mut config: Config) -> Config {
        if let Some(color) = self.color {
            config.color = color;
        }
        if self.no_syntax {
            config.syntax = false;
        }
        config
    }
}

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

/// Scroll window of one file pane, written by the renderer and read by the key
/// handler so each pane keeps its own place in a long list.
#[derive(Debug, Clone, Copy, Default)]
pub struct PaneScroll {
    pub offset: usize,
    pub height: usize,
}

/// Where a file pane was drawn and which visible line maps to which `app.rows`
/// index. A click is a `(column, row)` pair, so the draw pass records what the
/// last frame put where. Unlike the old single area, a structure can have
/// several file panes on screen at once.
#[derive(Debug, Clone)]
pub struct HitArea {
    pub area: ratatui::layout::Rect,
    pub rows: Vec<(u16, usize)>,
}

/// One clickable region recorded by the renderer for panels, overlays, diff
/// lines and merge controls. The draw pass owns the geometry; the app owns
/// what each hit means, so keyboard and mouse paths stay in sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    CloseOverlay,
    OverlayRow(usize),
    OverlayActivate(usize),
    SettingRow(usize),
    SettingValue(usize, bool),
    HiddenRow(usize),
    HiddenToggle(usize),
    ConfirmYes,
    ConfirmNo,
    ComposerField(crate::ui::commit::Field),
    ComposerSubmit,
    ComposerCancel,
    ComposerSignoff,
    CommitButton,
    CommitMenu,
    BranchSection(crate::branches::Section),
    InspectorFileRow(usize),
    PeekFileRow(usize),
    InspectorDiffRow(usize),
    PeekDiffRow(usize),
    MergeBlock(usize),
    MergeChoice(crate::merge::Choice),
    MergeSave,
    MergeStage,
    MergeContinue,
    MergeAbort,
    MergeUndo,
    MergeAdvance,
    DiffRow(usize),
    DiffStage,
    DiffDiscard,
    DiffFold,
    DiffWrap,
    DiffNext,
    DiffPrevious,
    DiffToggleVisual,
    DiffRelayout,
    StartFilter,
    StartSearch,
    StartOverlaySearch,
    PlaceAction(PlaceAction),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceAction {
    BranchCheckout,
    BranchNew,
    BranchRename,
    BranchDelete,
    BranchUndo,
    BranchUpstream,
    BranchPush,
    BranchFetch,
    BranchPull,
    BranchPrune,
    BranchRemoteUrl,
    StashNew,
    StashApply,
    StashPop,
    StashDrop,
    StashRefresh,
    StashPeek,
    HistoryInspect,
    HistoryAuthor,
    HistoryMessage,
    HistoryPath,
    HistoryBranch,
    HistoryTag,
    HistoryCheckout,
    HistoryCherryPick,
    HistoryRevert,
    HistoryReset,
    HistoryCopySha,
    GraphRefresh,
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
        /// Rows from the Staged section: discard resets both index and
        /// worktree for these, unlike a worktree-only discard above.
        staged: Vec<String>,
    },
    /// Discard one hunk or line range: the patch is applied in reverse to the
    /// working tree, so it is built here and only *applied* on confirmation.
    /// The path is kept so an undo copy can be taken from the file itself —
    /// re-applying the reverse patch forward is not reliable when the patch
    /// left unselected changes in place.
    DiscardPatch {
        path: String,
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
    /// Remove files from disk. A tracked deletion comes back with
    /// `git restore`; an untracked one has no other copy, like a discard.
    DeleteFiles {
        tracked: Vec<String>,
        untracked: Vec<String>,
    },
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
            Self::Discard {
                tracked,
                untracked,
                staged,
            } => {
                let count = tracked.len() + untracked.len() + staged.len();
                if count == 0 {
                    "discard changes".to_owned()
                } else {
                    format!("discard {count} file{}", plural(count))
                }
            }
            Self::DiscardPatch { .. } => "discard this change".to_owned(),
            Self::DeleteFiles { tracked, untracked } => {
                let count = tracked.len() + untracked.len();
                format!("delete {count} file{}", plural(count))
            }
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
                format!("drop {reference} — u puts it back with its message")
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
    /// Everything that can be undone or redone from what is already on disk:
    /// one letter, one answer. Asking twice with a second key press makes the
    /// user memorise which key started the action; `y` and `n` do not.
    YesNo { pending: Pending, hint: String },
    /// Untracked files have no copy anywhere: deleting them is the one action
    /// that cannot be undone, so the name must be typed. The same goes for
    /// actions that reference one name (a branch, tag, remote, stash) and for
    /// `reset --hard`, where typing the sha is the last guard.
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
        /// `Some(remote_ref)` when the branch is created from a remote row and
        /// should track it (and check it out).
        track: Option<String>,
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
    /// Rename a file in the changes list, pre-filled with its path.
    RenameFile {
        from: String,
    },
    /// Append a pattern to `.gitignore`, pre-filled with the row's path.
    IgnoreFile {
        path: String,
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

/// The `F4` popup: the paths git hides from `status`.
pub struct HiddenList {
    pub entries: Vec<crate::git::write::Hidden>,
    pub selected: usize,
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
    /// The files git has been told to ignore (`H`/`W`), with the row under the
    /// cursor: the only place a flag can be taken back off.
    Hidden {
        selected: usize,
    },
    /// `git blame` for the file under the cursor, with how far it is scrolled.
    Blame {
        offset: usize,
    },
    /// The command palette: what to search for and which row is highlighted.
    Palette {
        query: String,
        selected: usize,
    },
    /// `Ctrl+P` fuzzy jump: files, commits, refs and commands.
    Jump {
        query: String,
        selected: usize,
    },
    /// `Ctrl+O`: recently opened repositories.
    Repos {
        selected: usize,
    },
    /// The Commit split-button's dropdown: Commit / Amend / Commit and Push.
    CommitMenu {
        selected: usize,
    },
}

/// Which place the app is showing: the two keys out of five that exist so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    Changes,
    History,
    Graph,
    Branches,
    Stash,
    Merge,
}

impl Place {
    pub fn title(self) -> &'static str {
        match self {
            Self::Changes => "changes",
            Self::History => "history",
            Self::Graph => "graph",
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
    /// An entry; `index` points into `Snapshot::entries`.
    Entry { index: usize },
}

/// Identity of one conflict block, captured before a resolver is reopened.
///
/// A decision is only replayed when the block at the same index is still the
/// same conflict: same three sides, same base presence, same marker labels.
/// Otherwise the file changed under us and applying the choice by index would
/// resolve the wrong block.
#[derive(Clone)]
struct BlockIdentity {
    ours: Vec<String>,
    base: Vec<String>,
    theirs: Vec<String>,
    has_base: bool,
    ours_label: String,
    base_label: String,
    theirs_label: String,
}

impl BlockIdentity {
    fn capture(resolver: &Resolver, index: usize) -> Option<Self> {
        let Block::Conflict(conflict) = resolver.file.blocks.get(index)? else {
            return None;
        };
        Some(Self {
            ours: conflict.ours.clone(),
            base: conflict.base.clone(),
            theirs: conflict.theirs.clone(),
            has_base: conflict.has_base,
            ours_label: resolver.file.ours_label.clone(),
            base_label: resolver.file.base_label.clone(),
            theirs_label: resolver.file.theirs_label.clone(),
        })
    }

    fn matches(&self, resolver: &Resolver, index: usize) -> bool {
        let Some(Block::Conflict(conflict)) = resolver.file.blocks.get(index) else {
            return false;
        };
        conflict.ours == self.ours
            && conflict.base == self.base
            && conflict.theirs == self.theirs
            && conflict.has_base == self.has_base
            && resolver.file.ours_label == self.ours_label
            && resolver.file.base_label == self.base_label
            && resolver.file.theirs_label == self.theirs_label
    }
}

/// One conflicted file being resolved.
///
/// The text comes from two places on purpose: the *worktree* file is what the
/// user's choices are written back to, and the *index* stages are the three
/// sides git kept, which are what the panes have to show — the worktree copy
/// is already a mash of all three with markers thrown in.
#[derive(Debug, Clone)]
pub struct Resolver {
    pub path: String,
    /// The conflict blocks of the worktree file, in file order.
    pub file: merge::File,
    /// Index into the conflict blocks (not into `file.blocks`).
    pub selected: usize,
    /// Cleared on any choice: a file with decisions that are not on disk yet.
    pub saved: bool,
    pub error: Option<String>,
    /// True for a modify/delete conflict synthesised from the index stages:
    /// resolving to an empty result deletes the file instead of writing a
    /// zero-byte one.
    pub delete_conflict: bool,
}

impl Resolver {
    pub fn load(repo: &Repo, path: &str) -> Result<Self, RepoError> {
        let full = repo.path(path);
        let bytes = match std::fs::read(&full) {
            Ok(bytes) => bytes,
            // A modify/delete conflict where this side deleted the file has no
            // worktree copy; the index stages still describe the whole conflict.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(source) => {
                return Err(RepoError::Git(crate::git::exec::GitError::Spawn {
                    argv: vec!["read".into(), path.into()],
                    source,
                }));
            }
        };
        let text = String::from_utf8(bytes).map_err(|err| {
            RepoError::Git(crate::git::exec::GitError::Spawn {
                argv: vec!["read".into(), path.into()],
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("{path} is not valid UTF-8: {err}"),
                ),
            })
        })?;
        let mut file = merge::parse(&text);
        let mut delete_conflict = false;
        // git leaves no markers in a modify/delete conflict. Rebuild a block
        // from the index stages so o (ours) / t (theirs) can choose the
        // surviving side, including the deletion.
        if file.conflicts() == 0 {
            let ours = repo.stage_content(path, 2)?;
            let theirs = repo.stage_content(path, 3)?;
            if ours.is_none() != theirs.is_none() {
                let base = repo.stage_content(path, 1)?;
                let synthetic =
                    stage_conflict_text(ours.as_deref(), base.as_deref(), theirs.as_deref());
                file = merge::parse(&synthetic);
                delete_conflict = true;
            }
        }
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
            delete_conflict,
        })
    }

    pub fn conflicts(&self) -> usize {
        self.file.conflicts()
    }

    pub fn unresolved(&self) -> usize {
        self.file.unresolved()
    }

    /// Decided blocks with the identity they were decided against, so a
    /// reopened resolver can replay them only where the block still matches.
    fn decisions(&self) -> Vec<(usize, Choice, BlockIdentity)> {
        self.file
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(index, block)| {
                let Block::Conflict(conflict) = block else {
                    return None;
                };
                if conflict.choice == Choice::Unresolved {
                    return None;
                }
                BlockIdentity::capture(self, index)
                    .map(|identity| (index, conflict.choice, identity))
            })
            .collect()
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
        if self.delete_conflict && self.file.render().trim().is_empty() {
            repo.remove_worktree(&self.path)?;
        } else {
            repo.write_worktree(&self.path, &self.file.render())?;
        }
        self.saved = true;
        self.error = None;
        Ok(())
    }
}

/// Render a conflict block from the three index stages when git left no
/// markers in the worktree (modify/delete). An absent stage is an empty side.
fn stage_conflict_text(ours: Option<&str>, base: Option<&str>, theirs: Option<&str>) -> String {
    fn push_content(out: &mut String, content: Option<&str>) {
        if let Some(content) = content
            && !content.is_empty()
        {
            out.push_str(content);
            if !content.ends_with('\n') {
                out.push('\n');
            }
        }
    }
    let mut out = String::new();
    out.push_str("<<<<<<< ours\n");
    push_content(&mut out, ours);
    out.push_str("||||||| base\n");
    push_content(&mut out, base);
    out.push_str("=======\n");
    push_content(&mut out, theirs);
    out.push_str(">>>>>>> theirs\n");
    out
}

/// Does any conflict lack the `|||||||` section that a base column needs?
fn needs_base(file: &merge::File) -> bool {
    file.blocks.iter().any(|block| match block {
        merge::Block::Conflict(conflict) => !conflict.has_base,
        merge::Block::Common(_) => false,
    })
}

/// One editor tab: a file whose diff was previewed (following the list
/// cursor) or pinned (opened with Enter). At most one tab is a preview;
/// moving the cursor replaces it in place, the way VS Code's preview tab
/// behaves, so walking the list never accumulates tabs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorTab {
    pub path: String,
    pub staged: bool,
    pub preview: bool,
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
    /// Full pre/post image used to seed the parser. Kept so a settings change
    /// can rebuild the styles without another git call.
    pub syntax_source: syntax::SyntaxSource,
    /// Which palette the cached syntax styles were built for (`None` until the
    /// first themed draw), so a theme switch can rebuild them exactly once.
    style_state: Option<(syntax::SyntaxPalette, bool)>,
    /// Cursor row inside `model`.
    pub row: usize,
    /// First visible row. Shared by split and aligned because they are one
    /// model; inline has different rows but the same invariant.
    pub offset: usize,
    /// First visible column (characters, not bytes).
    pub pan: usize,
    /// Text columns the renderer had room for on the last draw. Sideways
    /// scrolling needs it to know where the right edge is, and only the
    /// renderer can measure the panes.
    pub text_room: usize,
    pub query: Option<String>,
    pub searching: bool,
    /// Row the line selection was anchored at (`v`), while it is active.
    pub visual: Option<usize>,
    pub added: usize,
    pub deleted: usize,
    /// When true, unchanged regions outside a few context lines are folded
    /// into note rows (GitLab-style compact diff).
    pub context_folded: bool,
    /// True when the patch was read with `git diff -w` (view-only).
    pub ignore_whitespace: bool,
    /// Wrap long lines inside each pane instead of panning sideways.
    pub wrap_lines: bool,
}

impl DiffState {
    fn build_model(patch: &FilePatch, layout: DiffLayout, folded: bool) -> Model {
        let mut model = view::build(patch, layout);
        if folded {
            view::fold_context(&mut model, view::FOLD_CONTEXT);
        }
        model
    }

    /// Rebuild the rows for a different pane mode, keeping the cursor.
    pub fn relayout(&mut self, layout: DiffLayout) {
        self.model = Self::build_model(&self.patch, layout, self.context_folded);
        self.row = self.row.min(self.model.len().saturating_sub(1));
    }

    /// Toggle compact context folding, keeping the cursor on the same line
    /// when it was on one (or clamping when it was on a fold note).
    pub fn toggle_fold(&mut self) {
        let anchor = self.model.rows.get(self.row).and_then(|row| match row {
            view::Row::Line { left, right } => {
                right.as_ref().or(left.as_ref()).map(|side| side.source)
            }
            view::Row::Note(_) => None,
        });
        let layout = self.model.layout;
        self.context_folded = !self.context_folded;
        self.model = Self::build_model(&self.patch, layout, self.context_folded);
        if let Some(anchor) = anchor
            && let Some(index) = self.model.rows.iter().position(|row| match row {
                view::Row::Line { left, right } => [left, right]
                    .into_iter()
                    .flatten()
                    .any(|side| side.source == anchor),
                view::Row::Note(_) => false,
            })
        {
            self.row = index;
        } else {
            self.row = self.row.min(self.model.len().saturating_sub(1));
        }
    }

    /// Throw away the cached syntax pass, or start a new one. Keeps the last
    /// palette used; the app calls `apply_style` when the theme changes too.
    pub fn refresh_styles(&mut self, enabled: bool) {
        let palette = self
            .style_state
            .map(|(palette, _)| palette)
            .unwrap_or_else(|| syntax::SyntaxPalette::gruvbox(true));
        self.apply_style(enabled, palette);
    }

    /// Rebuild the syntax styles when either syntax highlighting or the active
    /// theme palette changed. No-op when neither moved.
    pub fn apply_style(&mut self, enabled: bool, palette: syntax::SyntaxPalette) {
        if self.style_state == Some((palette, enabled)) {
            return;
        }
        self.style_state = Some((palette, enabled));
        self.styles = if enabled {
            PatchStyles::with_palette(&self.patch, &self.syntax_source, palette)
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
        let source = syntax::SyntaxSource::from_patch(&patch);
        Self::with_source(path, staged, patch, source, layout)
    }

    pub fn with_source(
        path: String,
        staged: bool,
        patch: FilePatch,
        syntax_source: syntax::SyntaxSource,
        layout: DiffLayout,
    ) -> Self {
        let model = Self::build_model(&patch, layout, true);
        let palette = syntax::SyntaxPalette::gruvbox(true);
        let styles = PatchStyles::with_palette(&patch, &syntax_source, palette);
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
        let row = model
            .hunks
            .first()
            .copied()
            .unwrap_or_else(|| model.first_content_row());
        Self {
            path,
            staged,
            subtitle: None,
            patch,
            model,
            styles,
            syntax_source,
            style_state: Some((palette, true)),
            row,
            offset: 0,
            pan: 0,
            text_room: 0,
            query: None,
            searching: false,
            visual: None,
            added,
            deleted,
            context_folded: true,
            ignore_whitespace: false,
            wrap_lines: false,
        }
    }

    /// Scroll sideways by `delta` columns, stopping at the end of the longest
    /// line: there is nothing to the right of it, and a view that can scroll
    /// into blank space looks broken.
    pub fn pan_by(&mut self, delta: isize) {
        let max = self.model.width.saturating_sub(self.text_room);
        self.pan = (self.pan as isize + delta).clamp(0, max as isize) as usize;
    }

    /// Keep the pan inside the pane after a resize or a layout switch.
    pub fn clamp_pan(&mut self) {
        let max = self.model.width.saturating_sub(self.text_room);
        self.pan = self.pan.min(max);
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
        self.scroll_by((height as isize).saturating_mul(pages), height);
    }

    /// Scroll by a number of rows, cursor and text moving together — what
    /// `Ctrl+D` does in a pager. A cursor that walks quietly inside a tall
    /// viewport looks like the key did nothing.
    pub fn scroll_by(&mut self, rows: isize, height: usize) {
        if self.model.is_empty() || height == 0 {
            return;
        }
        let last = self.model.len().saturating_sub(1) as isize;
        let max_offset = self.model.len().saturating_sub(height) as isize;
        self.row = (self.row as isize + rows).clamp(0, last) as usize;
        self.offset = (self.offset as isize + rows).clamp(0, max_offset.max(0)) as usize;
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

    /// Where the cursor sits: its 1-based line in the file, how many lines the
    /// side has, and the nearest declaration above it. The header pins this
    /// so a long whole-file diff keeps its bearings.
    pub fn cursor_context(&self) -> Option<(u32, u32, Option<String>)> {
        let row = self.model.rows.get(self.row)?;
        let (old_side, line_no) = match row {
            DiffRow::Line {
                right: Some(side), ..
            } => (false, side.no?),
            DiffRow::Line {
                left: Some(side), ..
            } => (true, side.no?),
            _ => return None,
        };
        let mut total = 0u32;
        let mut symbol: Option<String> = None;
        for hunk in &self.patch.hunks {
            for line in &hunk.lines {
                let number = match (old_side, line.kind) {
                    (false, LineKind::Context | LineKind::Add) => line.new_no,
                    (true, LineKind::Context | LineKind::Del) => line.old_no,
                    _ => None,
                };
                let Some(number) = number else {
                    continue;
                };
                total = total.max(number);
                if number <= line_no && is_declaration(&line.text) {
                    let collapsed = line.text.split_whitespace().collect::<Vec<_>>().join(" ");
                    let trimmed = collapsed.trim_end_matches('{').trim_end();
                    if !trimmed.is_empty() {
                        symbol = Some(trimmed.to_owned());
                    }
                }
            }
        }
        if total == 0 {
            return None;
        }
        Some((line_no, total, symbol))
    }
}

/// Cheap language-agnostic guess at whether a source line opens a declaration.
/// Used only for the diff header's context label, so it favours obvious
/// shapes over completeness.
fn is_declaration(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
        || trimmed.starts_with('#')
    {
        return false;
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.iter().any(|word| {
        matches!(
            *word,
            "fn" | "def"
                | "func"
                | "function"
                | "class"
                | "struct"
                | "enum"
                | "impl"
                | "trait"
                | "interface"
                | "namespace"
                | "module"
        ) || word.starts_with("impl<")
    }) {
        return true;
    }
    let Some(first) = words.first() else {
        return false;
    };
    let first = first.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '_');
    if trimmed.contains("=>")
        && matches!(
            first,
            "const" | "let" | "var" | "export" | "public" | "private" | "protected"
        )
    {
        return true;
    }
    const CONTROL: &[&str] = &[
        "if", "for", "while", "switch", "catch", "match", "return", "else", "do", "try", "loop",
        "select", "with", "when", "unless", "until", "let", "const", "var", "new", "await",
        "throw", "assert", "pub", "async", "unsafe", "defer", "go",
    ];
    if CONTROL.contains(&first) {
        return false;
    }
    // C-family function and shell function definitions: a signature that opens
    // a block. Arrow callbacks and calls do not end in `{`.
    trimmed.ends_with('{')
        && trimmed.contains('(')
        && !trimmed.contains("=>")
        && !trimmed.contains('=')
        && !first.contains('.')
        && !trimmed.starts_with('.')
}

/// A background read (history/branches/stash reload, blame, checkout check)
/// sent from a worker thread back to the UI thread.
enum ReadDone {
    History {
        anchor: Option<String>,
        page: crate::history::HistoryPage,
    },
    Branches(Result<crate::git::refs::Refs, String>),
    Stash(Result<Vec<crate::git::stash::Entry>, String>),
    Blame {
        path: String,
        result: Result<Vec<crate::git::log::BlameLine>, String>,
    },
    CheckoutBlockers {
        name: String,
        result: Result<Vec<String>, String>,
    },
}

pub struct App {
    pub repo: Repo,
    pub repo_name: String,
    pub snapshot: Snapshot,
    pub operation: Option<Operation>,
    pub depth: theme::ColorDepth,
    pub theme: Theme,
    /// What `git ls-files -v` says is hidden, when the popup is open.
    pub hidden: Option<HiddenList>,
    /// The blame of the file under the cursor, when the popup is open.
    pub blame: Option<Vec<crate::git::log::BlameLine>>,
    /// The path the blame above belongs to, for the popup title.
    pub blame_path: String,
    /// File panes drawn in the last frame, each with its own click map.
    pub hit_lists: Vec<HitArea>,
    /// Editor tabs opened in the Changes place, in tab-bar order.
    pub open_tabs: Vec<EditorTab>,
    /// Tab segments drawn in the last frame: `(area, tab index)`.
    pub hit_tabs: Vec<(ratatui::layout::Rect, usize)>,
    /// Close glyphs drawn in the last frame: `(area, tab index)`.
    pub hit_tab_close: Vec<(ratatui::layout::Rect, usize)>,
    /// Section-header action glyphs in the sidebar (`+`/`−` at the edge):
    /// `(area, group)`, for click-to-stage/unstage the section.
    pub hit_section_actions: Vec<(ratatui::layout::Rect, Group)>,
    /// The selected row's `+` (stage) and `×` (discard) glyphs, last frame.
    pub hit_row_stage: Option<ratatui::layout::Rect>,
    pub hit_row_discard: Option<ratatui::layout::Rect>,
    /// The Commit split-button's chevron segment, last frame.
    pub hit_commit_menu: Option<ratatui::layout::Rect>,
    /// Menu item rows while the Commit menu is open: `(area, item index)`.
    pub hit_commit_items: Vec<(ratatui::layout::Rect, usize)>,
    /// Set by "Commit and Push": the next successful commit pushes.
    pub push_after_commit: bool,
    /// Click targets recorded by the renderer for overlays, diff rows and
    /// merge controls. Cleared at the start of every draw pass.
    pub mouse_hits: Vec<(ratatui::layout::Rect, MouseAction)>,
    /// Where the patch pane was drawn, for click-to-focus.
    pub hit_diff: Option<ratatui::layout::Rect>,
    /// Where each place glyph was drawn on the activity bar.
    pub hit_places: Vec<(ratatui::layout::Rect, Place)>,
    /// The settings gear at the bottom of the activity bar, last frame.
    pub hit_settings: Option<ratatui::layout::Rect>,
    /// The refresh glyph in the sidebar head, for click-to-refresh.
    pub hit_refresh: Option<ratatui::layout::Rect>,
    pub hit_command: Option<ratatui::layout::Rect>,
    pub welcome: bool,
    pub tour: Option<usize>,
    /// Rows of the non-worktree lists, for click-to-select: `(area, place, row)`.
    pub hit_rows: Vec<(ratatui::layout::Rect, Place, usize)>,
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
    pub screen_width: usize,
    pub branches: Branches,
    pub stash: Stash,
    /// The file being resolved, when the merge place has one open.
    pub resolver: Option<Resolver>,
    /// Set when `m` queues the stage of a resolved file. The resolver must stay
    /// open until that write lands, or the last conflict is announced as done
    /// while `git add` is still in the queue.
    pending_resolver_stage: Option<usize>,
    /// Visible rows of the branches and stash lists, written by the renderer.
    pub branches_height: usize,
    pub stash_height: usize,
    /// A fetch/pull/push in flight. Only one at a time: two would fight over
    /// the same refs and the progress line.
    pub sync: Option<sync::Sync>,
    /// The request that failed on authentication, kept so `p` can rerun it on
    /// the real terminal and let git prompt.
    pub auth: Option<SyncRequest>,
    /// `p` was pressed on an auth failure; the event loop picks this up once,
    /// instead of running the failed request by itself.
    passthrough_requested: bool,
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
    /// Line counts per path, one map per side of the index: the `+3 −1` the
    /// sidebar shows next to a file. Refreshed with the status, never per frame.
    pub index_stats: std::collections::HashMap<String, Stat>,
    pub worktree_stats: std::collections::HashMap<String, Stat>,
    /// Untracked file counts keyed by path, reused while mtime and size are
    /// unchanged so a watcher refresh does not re-read every scratch file.
    untracked_cache:
        std::collections::HashMap<String, (Option<std::time::SystemTime>, u64, Option<Stat>)>,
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
    /// First ctrl-c during a running write only arms the force path; a second
    /// one is required before the process may leave the child behind.
    pub force_quit_armed: bool,
    /// Channel for expensive git reads that must not block the UI thread.
    read_tx: std::sync::mpsc::Sender<ReadDone>,
    read_rx: std::sync::mpsc::Receiver<ReadDone>,
    /// Background reads still in flight; drives the GUI's repaint timer.
    pending_reads: usize,
    pub notice: Option<String>,
    /// Set by the watcher when files changed on disk; cleared by `r`, which
    /// refreshes instead of silently redrawing.
    pub external_notice: Option<String>,
    /// Diff view options kept across opened files.
    pub ignore_whitespace: bool,
    /// Recently opened repository paths, most recent first.
    pub recent_repos: Vec<std::path::PathBuf>,
    /// Canonical path of the open repository, cached once per repo switch.
    pub current_repo: std::path::PathBuf,
    /// Clickable values in the Graph detail pane: `(area, text, what)`.
    pub hit_copy: Vec<(ratatui::layout::Rect, String, &'static str)>,
    /// Double-click memory and divider-drag state for the mouse.
    pub last_click: Option<(u16, u16, std::time::Instant)>,
    pub sidebar_dragging: bool,
    /// Left-drag selection inside a diff pane.
    pub diff_dragging: bool,
    pub diff_drag_anchor: Option<usize>,
    /// Help overlay search box and its query.
    pub help_query: String,
    pub help_searching: bool,
    /// Settings overlay search query and input state.
    pub settings_query: String,
    pub settings_searching: bool,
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
    /// The flag overrides, so the effective config can be recomputed after a
    /// setting is cycled: `stored` merged with these must stay equal to what
    /// the screen shows. `Cli` itself lacks `Clone` and lives outside this file.
    flags: CliOverrides,
    /// Where those settings came from, so a save goes back to the same file.
    cli_config: Option<std::path::PathBuf>,
    /// Whether the settings file may be written (`--no-config` says no).
    pub can_save: bool,
    /// Row the settings screen was last left on, so reopening it continues
    /// where the last change was made.
    settings_row: usize,
    /// What the last discard removed, captured just before it was queued.
    /// Tracked changes come back as a worktree patch, untracked files as their
    /// bytes: neither exists anywhere else once the discard has run.
    undo_discard: Option<UndoDiscard>,
    /// `(name, oid)` of the branch the last `d` removed. The name is gone but
    /// the commit is not: naming it again is all that a restore needs.
    undo_branch: Option<(String, String)>,
    /// what the last `d` dropped: its name, its commit and its message.
    /// Dropping moves no object, so the commit is still there to be stored
    /// back on the stack — with the message it was dropped with.
    undo_stash: Option<UndoStash>,
    /// Undo tokens waiting on a delete outcome, keyed by the job label so a
    /// queued delete never installs its token on the wrong outcome.
    pending_undo_branch: std::collections::HashMap<String, (String, String)>,
    pending_undo_stash: std::collections::HashMap<String, UndoStash>,
}

/// The reverse of one stash drop, held in memory for a single `u`.
#[derive(Debug, Clone)]
struct UndoStash {
    reference: String,
    oid: String,
    /// `stash store` replaces the message, so the old one has to be carried
    /// from the entry that was dropped.
    subject: String,
}

/// The reverse of one discard, held in memory for a single `u`.
#[derive(Debug, Clone)]
struct UndoDiscard {
    /// `git diff` of the worktree against the index, binary included.
    patch: String,
    /// Whole files that were untracked, with the bytes they had.
    files: Vec<(String, Vec<u8>)>,
    /// `git diff --cached` for staged rows: re-applied with `--cached` to put
    /// the index back.
    staged_patch: String,
    /// Files that did not exist in the worktree before a staged discard; undo
    /// removes them again.
    remove: Vec<String>,
}

impl App {
    pub fn new(repo: Repo, cli: &Cli) -> Result<Self, RepoError> {
        let snapshot = repo.status()?;
        // `--no-config` means exactly that: not "do not write", but "do not
        // read" — flags and defaults only.
        let (stored, config_warning) = if cli.no_config || cli.frame {
            (Config::default(), None)
        } else {
            config::load(cli.config.as_deref())
        };
        let config = stored.merge(cli);
        let depth = theme::detect(config.color);
        let (watch, watch_failed) =
            match (!cli.frame && config.watch).then(|| Watcher::new(repo.workdir())) {
                Some(Ok(watch)) => (Some(watch), false),
                Some(Err(_)) => (None, true),
                None => (None, false),
            };
        let jobs = Jobs::new(repo.clone());
        let (read_tx, read_rx) = std::sync::mpsc::channel();
        let repo_key = repo.workdir().to_string_lossy().into_owned();
        let mut theme = Theme::with_theme(depth, config.theme, config.mode);
        theme.colorblind = config.colorblind;
        let mut app = Self {
            repo_name: repo.name(),
            operation: repo.operation(),
            repo,
            snapshot,
            depth,
            theme,
            hidden: None,
            blame: None,
            blame_path: String::new(),
            hit_lists: Vec::new(),
            open_tabs: Vec::new(),
            hit_tabs: Vec::new(),
            hit_tab_close: Vec::new(),
            hit_section_actions: Vec::new(),
            hit_row_stage: None,
            hit_row_discard: None,
            hit_commit_menu: None,
            hit_commit_items: Vec::new(),
            push_after_commit: false,
            mouse_hits: Vec::new(),
            hit_diff: None,
            hit_places: Vec::new(),
            hit_settings: None,
            hit_refresh: None,
            hit_command: None,
            welcome: false,
            tour: None,
            hit_rows: Vec::new(),
            counts: Counts::default(),
            rows: Vec::new(),
            selected: 0,
            filter: String::new(),
            filtering: false,
            list_offset: 0,
            list_height: 1,
            focus: Focus::Worktree,
            place: Place::Changes,
            history: {
                let mut history = History::new();
                history.layout = config.diff_layout;
                history
            },
            history_height: 1,
            // A headless replay has no renderer to set the height: pick the
            // frame size so `--frame` output is stable and tall enough to show
            // the whole overlay. Interactive frames are overwritten by `draw`.
            screen_height: if cli.frame { 40 } else { 24 },
            screen_width: if cli.frame { 120 } else { 80 },
            branches: Branches::new(),
            stash: Stash::new(),
            branches_height: 1,
            stash_height: 1,
            sync: None,
            auth: None,
            passthrough_requested: false,
            read_tx,
            read_rx,
            pending_reads: 0,
            pending_editor: None,
            pending_g: false,
            zoomed: false,
            pending_bracket: None,
            sync_request: None,
            force_push: None,
            resolver: None,
            pending_resolver_stage: None,
            no_syntax: !config.syntax,
            diff: None,
            diff_layout: config.diff_layout,
            index_stats: std::collections::HashMap::new(),
            worktree_stats: std::collections::HashMap::new(),
            untracked_cache: std::collections::HashMap::new(),
            marked: Vec::new(),
            mark_anchor: None,
            jobs,
            watch,
            overlay: None,
            retry_composer: None,
            synchronous: cli.frame,
            should_quit: false,
            force_quit_armed: false,
            notice: None,
            external_notice: None,
            ignore_whitespace: false,
            recent_repos: Vec::new(),
            current_repo: std::path::PathBuf::new(),
            hit_copy: Vec::new(),
            last_click: None,
            sidebar_dragging: false,
            diff_dragging: false,
            diff_drag_anchor: None,
            help_query: String::new(),
            help_searching: false,
            settings_query: String::new(),
            settings_searching: false,
            preview_at: None,
            config,
            stored,
            flags: CliOverrides::from_cli(cli),
            cli_config: cli.config.clone(),
            // A headless replay must not edit the user's settings: `--frame`
            // is for screenshots and bug reports, and those should be read-only.
            can_save: !cli.no_config && !cli.frame,
            settings_row: 0,
            undo_discard: None,
            undo_branch: None,
            undo_stash: None,
            pending_undo_branch: std::collections::HashMap::new(),
            pending_undo_stash: std::collections::HashMap::new(),
        };
        let first_visit = crate::session::load_for(cli.config.as_deref(), &repo_key)
            .repo
            .is_empty();
        app.refresh_stats();
        app.rebuild();
        // The header tabs carry every place's count from the first frame, so
        // the other places load their lists now instead of on first visit.
        // Entering a place still reloads it, so nothing can go stale.
        app.history.reload(&app.repo);
        app.branches.reload(&app.repo);
        app.stash.reload(&app.repo);
        if app.can_save {
            app.restore_session();
        }
        if !cli.frame && app.diff.is_none() {
            // First start: the cursor rests on the first row, so show its diff
            // after the same short debounce a move uses.
            app.queue_preview();
        }
        let root = std::fs::canonicalize(app.repo.workdir())
            .unwrap_or_else(|_| app.repo.workdir().to_path_buf());
        app.current_repo = root.clone();
        if app.can_save {
            let mut recent = crate::session::load_recent(cli.config.as_deref());
            crate::session::remember_recent(&mut recent, root);
            let _ = crate::session::save_recent(cli.config.as_deref(), &recent);
            app.recent_repos = recent;
        } else {
            app.recent_repos = vec![root];
        }
        if let Some(warning) = config_warning {
            app.notice = Some(warning);
        } else if watch_failed {
            app.notice = Some(
                "no filesystem watch — the list refreshes on r instead of by itself".to_owned(),
            );
        } else if app.can_save && first_visit {
            app.welcome = true;
        }
        Ok(app)
    }

    /// Put the cursor and open file back where they were on the last visit.
    /// A path is used rather than a row index because a refresh renumbers rows.
    pub fn restore_session(&mut self) {
        let repo_key = self.repo.workdir().to_string_lossy().into_owned();
        let session = crate::session::load_for(self.cli_config.as_deref(), &repo_key);
        if session.repo != self.repo.workdir().to_string_lossy() {
            return;
        }
        self.filter = session.filter;
        self.rebuild();
        if let Some(path) = session.selected_path.as_deref() {
            let found = self.rows.iter().enumerate().find_map(|(position, row)| {
                let matches = match row {
                    Row::Entry { index } => {
                        self.snapshot
                            .entries
                            .get(*index)
                            .is_some_and(|entry| entry.path == path)
                            && session
                                .selected_group
                                .is_none_or(|group| self.group_at(position) == Some(group))
                    }
                    Row::Header { .. } => false,
                };
                matches.then_some(position)
            });
            if let Some(index) = found {
                self.selected = index;
            }
        }
        self.keep_cursor_visible();
        if let Some(place) = session.place {
            self.enter_place(place);
        }
        if self.place == Place::Changes
            && let Some(path) = session.open_diff
            && self.snapshot.entries.iter().any(|entry| entry.path == path)
        {
            self.open_diff(path, session.staged, false);
            if let Some(diff) = self.diff.as_mut() {
                diff.row = session.diff_row.min(diff.model.len().saturating_sub(1));
                diff.offset = diff.offset.min(diff.row);
            }
        }
    }

    /// Written once on quit. Failure is silent: a read-only home must not stop
    /// the app from closing.
    pub fn save_session(&self) {
        if !self.can_save {
            return;
        }
        let session = crate::session::Session {
            repo: self.repo.workdir().to_string_lossy().into_owned(),
            place: Some(self.place),
            selected_path: self.selected_target().map(|(_, path)| path),
            selected_group: self.selected_target().map(|(group, _)| group),
            filter: self.filter.clone(),
            open_diff: self.diff.as_ref().map(|diff| diff.path.clone()),
            staged: self.diff.as_ref().is_some_and(|diff| diff.staged),
            diff_row: self.diff.as_ref().map_or(0, |diff| diff.row),
        };
        let repo_key = self.repo.workdir().to_string_lossy().into_owned();
        let _ = crate::session::save_for(self.cli_config.as_deref(), &repo_key, &session);
    }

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
            let full = self.repo.path(&entry.path);
            let meta = std::fs::metadata(&full).ok();
            let signature = meta.as_ref().map(|meta| (meta.modified().ok(), meta.len()));
            let cached = self
                .untracked_cache
                .get(&entry.path)
                .and_then(|(mtime, len, stat)| {
                    signature
                        .as_ref()
                        .filter(|(now, size)| now == mtime && size == len)
                        .map(|_| *stat)
                });
            let stat = match cached {
                Some(stat) => stat,
                None => {
                    let stat = crate::git::numstat::count_file(&full);
                    if let Some((mtime, len)) = signature {
                        self.untracked_cache
                            .insert(entry.path.clone(), (mtime, len, stat));
                    }
                    stat
                }
            };
            if let Some(stat) = stat {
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
    pub fn stat_of(&self, path: &str, group: Group) -> Option<Stat> {
        let stats = match group {
            Group::Staged => &self.index_stats,
            Group::Changes | Group::Untracked | Group::Conflicts => &self.worktree_stats,
        };
        stats.get(path).copied().filter(|stat| !stat.is_empty())
    }

    /// Re-read status and keep the cursor on the same (group, path) when it
    /// survived, otherwise on the nearest row of its old section.
    fn reload_snapshot(
        &mut self,
        previous: Option<(Group, String)>,
        previous_row: usize,
    ) -> Result<(), RepoError> {
        self.snapshot = self.repo.status()?;
        self.operation = self.repo.operation();
        self.refresh_stats();
        self.rebuild();
        if let Some((group, path)) = previous {
            let found = self.rows.iter().enumerate().find_map(|(position, row)| {
                let matches = match row {
                    Row::Entry { index } => {
                        self.snapshot
                            .entries
                            .get(*index)
                            .is_some_and(|entry| entry.path == path)
                            && self.group_at(position) == Some(group)
                    }
                    Row::Header { .. } => false,
                };
                matches.then_some(position)
            });
            if let Some(index) = found {
                self.selected = index;
            } else {
                self.select_near_group(group, previous_row);
            }
            self.keep_cursor_visible();
        }
        Ok(())
    }

    pub fn refresh(&mut self) -> Result<(), RepoError> {
        let previous = self.selected_target();
        let previous_row = self.selected;
        self.reload_snapshot(previous, previous_row)?;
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
        let previous = self.selected_target();
        let previous_row = self.selected;
        let previous_mark_anchor = self.mark_anchor.and_then(|anchor| {
            self.rows.get(anchor).and_then(|row| match row {
                Row::Entry { index } => self
                    .snapshot
                    .entries
                    .get(*index)
                    .map(|entry| (self.group_at(anchor), entry.path.clone())),
                Row::Header { .. } => None,
            })
        });
        self.reload_snapshot(previous, previous_row)?;
        self.mark_anchor = previous_mark_anchor.and_then(|(group, path)| {
            self.rows.iter().enumerate().find_map(|(position, row)| {
                let matches = match row {
                    Row::Entry { index } => {
                        self.snapshot
                            .entries
                            .get(*index)
                            .is_some_and(|entry| entry.path == path)
                            && group.is_none_or(|group| self.group_at(position) == Some(group))
                    }
                    Row::Header { .. } => false,
                };
                matches.then_some(position)
            })
        });
        self.keep_cursor_visible();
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

    /// Put the cursor on the nearest surviving row of `group` after the old
    /// selected row vanished: prefer the next row at or below its old slot,
    /// then the last row in the section, then the nearest selectable row.
    fn select_near_group(&mut self, group: Group, previous_row: usize) {
        let candidates: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(position, row)| {
                !matches!(row, Row::Header { .. }) && self.group_at(*position) == Some(group)
            })
            .map(|(position, _)| position)
            .collect();
        if let Some(index) = candidates
            .iter()
            .copied()
            .find(|row| *row >= previous_row)
            .or_else(|| candidates.last().copied())
        {
            self.selected = index;
            return;
        }
        let entries: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !matches!(row, Row::Header { .. }))
            .map(|(position, _)| position)
            .collect();
        if let Some(index) = entries
            .iter()
            .copied()
            .find(|row| *row >= previous_row)
            .or_else(|| entries.last().copied())
        {
            self.selected = index;
        }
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
        if self.help_searching {
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            match key.code {
                KeyCode::Esc => {
                    self.help_searching = false;
                    self.help_query.clear();
                    self.set_overlay(Overlay::Help { offset: 0 });
                }
                KeyCode::Enter => {
                    self.help_searching = false;
                }
                KeyCode::Backspace => {
                    self.help_query.pop();
                    self.set_overlay(Overlay::Help { offset: 0 });
                }
                KeyCode::Char('u') if ctrl => {
                    self.help_query.clear();
                    self.set_overlay(Overlay::Help { offset: 0 });
                }
                KeyCode::Char(ch) if !ctrl => {
                    self.help_query.push(ch);
                    self.set_overlay(Overlay::Help { offset: 0 });
                }
                _ => {}
            }
            return true;
        }
        let max = crate::ui::help::max_offset(self, height as u16) as isize;
        let next = match key.code {
            KeyCode::Char('/') => {
                self.help_searching = true;
                self.help_query.clear();
                self.set_overlay(Overlay::Help { offset: 0 });
                return true;
            }
            KeyCode::Char('y') => {
                let text = crate::ui::help::plain_text(self);
                self.copy_text(&text, "the key reference");
                return true;
            }
            KeyCode::Esc if !self.help_query.is_empty() => {
                self.help_query.clear();
                self.set_overlay(Overlay::Help { offset: 0 });
                return true;
            }
            KeyCode::Char('j') | KeyCode::Down => Some(offset as isize + 1),
            KeyCode::Char('k') | KeyCode::Up => Some(offset as isize - 1),
            KeyCode::Char(' ') | KeyCode::PageDown => Some(offset as isize + 10),
            KeyCode::PageUp => Some(offset as isize - 10),
            KeyCode::Home => Some(0),
            KeyCode::Char('G') | KeyCode::End => Some(max),
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?') | KeyCode::F(2) => {
                self.overlay = None;
                self.help_searching = false;
                self.help_query.clear();
                return true;
            }
            _ => None,
        };
        if let Some(next) = next {
            self.set_overlay(Overlay::Help {
                offset: next.clamp(0, max) as usize,
            });
            return true;
        }
        false
    }

    fn open_settings(&mut self) {
        self.settings_query.clear();
        self.settings_searching = false;
        self.set_overlay(Overlay::Settings {
            selected: self.settings_row.min(Setting::ALL.len() - 1),
        });
    }

    fn select_first_setting(&mut self) {
        let visible = crate::ui::settings::visible_indices(&self.settings_query, &self.config);
        if let Some(first) = visible.first().copied() {
            self.settings_row = first;
        }
    }

    fn handle_settings_key(&mut self, key: KeyEvent) -> bool {
        let Some(Overlay::Settings { selected }) = self.overlay else {
            return false;
        };
        if self.settings_searching {
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            match key.code {
                KeyCode::Esc => {
                    self.settings_searching = false;
                    self.settings_query.clear();
                }
                KeyCode::Enter => {
                    self.settings_searching = false;
                }
                KeyCode::Backspace => {
                    self.settings_query.pop();
                    self.select_first_setting();
                }
                KeyCode::Char('u') if ctrl => {
                    self.settings_query.clear();
                    self.select_first_setting();
                }
                KeyCode::Char(ch) if !ctrl => {
                    self.settings_query.push(ch);
                    self.select_first_setting();
                }
                _ => {}
            }
            let selected = self.settings_row.min(Setting::ALL.len().saturating_sub(1));
            self.set_overlay(Overlay::Settings { selected });
            return true;
        }
        let visible = crate::ui::settings::visible_indices(&self.settings_query, &self.config);
        let changed = match key.code {
            KeyCode::Char('/') => {
                self.settings_searching = true;
                self.settings_query.clear();
                self.select_first_setting();
                return true;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.settings_row = visible
                    .iter()
                    .copied()
                    .find(|index| *index > selected)
                    .unwrap_or(selected);
                self.set_overlay(Overlay::Settings {
                    selected: self.settings_row,
                });
                return true;
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.settings_row = visible
                    .iter()
                    .copied()
                    .rev()
                    .find(|index| *index < selected)
                    .unwrap_or(selected);
                self.set_overlay(Overlay::Settings {
                    selected: self.settings_row,
                });
                return true;
            }
            KeyCode::Home => {
                self.settings_row = visible.first().copied().unwrap_or(0);
                self.set_overlay(Overlay::Settings {
                    selected: self.settings_row,
                });
                return true;
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.settings_row = visible.last().copied().unwrap_or(0);
                self.set_overlay(Overlay::Settings {
                    selected: self.settings_row,
                });
                return true;
            }
            KeyCode::Char(' ') | KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                self.cycle_setting(selected, true)
            }
            KeyCode::Left | KeyCode::Char('h') => self.cycle_setting(selected, false),
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char(',') | KeyCode::F(1) => {
                self.overlay = None;
                self.settings_query.clear();
                self.settings_searching = false;
                return true;
            }
            KeyCode::Char('?') | KeyCode::F(2) => {
                self.help_query.clear();
                self.help_searching = false;
                self.set_overlay(Overlay::Help { offset: 0 });
                return true;
            }
            _ => false,
        };
        if changed {
            self.set_overlay(Overlay::Settings { selected });
            self.apply_settings();
            return true;
        }
        false
    }

    /// Move one setting forward or back, in the file and the live view.
    /// Only `stored` cycles: the effective config is then rebuilt from the
    /// flags so a one-off `--no-syntax` keeps winning and the value shown on
    /// the settings screen matches what gets saved.
    fn cycle_setting(&mut self, index: usize, forward: bool) -> bool {
        let Some(setting) = Setting::ALL.get(index).copied() else {
            return false;
        };
        if forward {
            setting.next(&mut self.stored);
        } else {
            setting.previous(&mut self.stored);
        }
        self.config = self.flags.apply(self.stored);
        true
    }

    /// Cycle one setting from the desktop GUI, applying and saving it at once.
    pub fn change_setting(&mut self, setting: Setting, forward: bool) -> bool {
        let Some(index) = Setting::ALL
            .iter()
            .position(|candidate| *candidate == setting)
        else {
            return false;
        };
        if !self.cycle_setting(index, forward) {
            return false;
        }
        self.apply_settings();
        true
    }

    /// Push the settings that just changed into the running app. Everything
    /// here is cheap enough to do per keystroke — a layout rebuild is one pass
    /// over the open patch, not a `git` call.
    fn apply_settings(&mut self) {
        if self.diff_layout != self.config.diff_layout {
            self.set_diff_layout(self.config.diff_layout);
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
        self.depth = depth;
        self.theme = Theme::with_theme(depth, self.config.theme, self.config.mode);
        self.theme.colorblind = self.config.colorblind;
        self.restyle_diffs();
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

    /// Apply results from background read threads. Returns whether anything on
    /// screen changed.
    fn poll_reads(&mut self) -> bool {
        let mut changed = false;
        while let Ok(done) = self.read_rx.try_recv() {
            changed = true;
            self.pending_reads = self.pending_reads.saturating_sub(1);
            match done {
                ReadDone::History { anchor, page } => {
                    self.history.apply_page0(page, anchor);
                }
                ReadDone::Branches(result) => self.branches.apply_refs(result),
                ReadDone::Stash(result) => self.stash.apply_entries(result),
                ReadDone::Blame { path, result } => match result {
                    Ok(lines) if lines.is_empty() => {
                        self.notice = Some(format!("no blame for {path}"));
                    }
                    Ok(lines) => {
                        self.blame = Some(lines);
                        self.blame_path = path;
                        self.set_overlay(Overlay::Blame { offset: 0 });
                    }
                    Err(err) => self.notice = Some(crate::diagnostics::action_failed("blame", &err)),
                },
                ReadDone::CheckoutBlockers { name, result } => match result {
                    Ok(paths) if !paths.is_empty() => {
                        self.notice = Some(format!(
                            "{} would be overwritten — commit or stash it first",
                            paths.join(", ")
                        ));
                    }
                    Ok(_) => self.submit(Op::CheckoutBranch(name)),
                    Err(err) => self.notice = Some(err),
                },
            }
        }
        changed
    }

    fn spawn_history_reload(&mut self) {
        if self.synchronous {
            self.history.reload(&self.repo);
            return;
        }
        let repo = self.repo.clone();
        let filter = self.history.filter.clone();
        let anchor = self.history.reload_anchor();
        let tx = self.read_tx.clone();
        self.pending_reads += 1;
        std::thread::spawn(move || {
            let page = History::fetch_page0(&repo, &filter);
            let _ = tx.send(ReadDone::History { anchor, page });
        });
    }

    fn spawn_branches_reload(&mut self) {
        if self.synchronous {
            self.branches.reload(&self.repo);
            return;
        }
        let repo = self.repo.clone();
        let tx = self.read_tx.clone();
        self.pending_reads += 1;
        std::thread::spawn(move || {
            let result = Branches::fetch_refs(&repo);
            let _ = tx.send(ReadDone::Branches(result));
        });
    }

    fn spawn_stash_reload(&mut self) {
        if self.synchronous {
            self.stash.reload(&self.repo);
            return;
        }
        let repo = self.repo.clone();
        let tx = self.read_tx.clone();
        self.pending_reads += 1;
        std::thread::spawn(move || {
            let result = Stash::fetch_entries(&repo);
            let _ = tx.send(ReadDone::Stash(result));
        });
    }

    /// Whether the desktop shell should keep scheduling ticks: a background
    /// read, sync, write queue or debounced preview is still in flight.
    pub fn has_pending_work(&self) -> bool {
        self.pending_reads > 0
            || self.sync.is_some()
            || self.jobs.busy()
            || self.preview_at.is_some()
            || self.diff.is_none()
    }

    pub fn tick(&mut self) -> bool {
        crate::editor::reap();
        let synced = self.poll_sync();
        let read = self.poll_reads();
        let outcomes = self.jobs.pump();
        let finished = !outcomes.is_empty();
        self.after_jobs(outcomes);
        let busy = self.jobs.busy();
        let changes = self
            .watch
            .as_ref()
            .map(|watch| watch.take_changes())
            .unwrap_or_default();
        let watched = if changes.is_empty() {
            false
        } else {
            let workdir = self.repo.workdir();
            let mut names: Vec<String> = changes
                .iter()
                .filter_map(|path| path.strip_prefix(workdir).ok())
                .map(|path| path.to_string_lossy().into_owned())
                .filter(|path| !path.is_empty() && !path.starts_with(".git/"))
                .collect();
            names.sort();
            names.dedup();
            let total = names.len();
            names.truncate(2);
            let list = if names.is_empty() {
                "repository".to_owned()
            } else {
                let mut text = names.join(", ");
                if total > 2 {
                    text.push_str(&format!(" +{}", total - 2));
                }
                text
            };
            self.external_notice = Some(format!(" {list} changed on disk — r refreshes"));
            true
        };
        let stash_stats = self.place == Place::Stash
            && self.stash.peek.is_none()
            && self.stash.load_visible_stats(&self.repo, self.stash_height);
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
        finished || busy || watched || synced || preview || stash_stats || read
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
                                self.auth = None;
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
        // The write that needed a second ctrl-c is over; a later stuck write
        // must be armed by a fresh press, not inherit this one's consent.
        self.force_quit_armed = false;
        let mut message = None;
        let mut push_after = false;
        // Only the exact stage job queued by `m` may advance the resolver. A
        // label match would let a later "stage hunk" trip a stale request.
        let mut resolver_staged = false;
        for outcome in outcomes {
            if self.pending_resolver_stage == Some(outcome.id) {
                resolver_staged = outcome.result.is_ok();
                self.pending_resolver_stage = None;
            }
            if outcome.label.starts_with("commit") || outcome.label.starts_with("amend") {
                // A commit (or amend) outcome decides whether the draft is
                // still needed. `Op::label` prefixes amends with "amend:".
                if outcome.result.is_ok() {
                    self.retry_composer = None;
                    if self.push_after_commit {
                        push_after = true;
                    }
                } else if let Some(draft) = self.retry_composer.take() {
                    self.set_overlay(Overlay::Composer(draft));
                }
            }
            match outcome.result {
                Ok(detail) => {
                    // Marks survive a rejected write: an op that did not run
                    // must not quietly lose the selection it was built from.
                    if is_mark_clearing_label(&outcome.label) {
                        self.clear_marks();
                    }
                    if let Some(token) = self.pending_undo_branch.remove(&outcome.label) {
                        self.undo_branch = Some(token);
                    }
                    if let Some(token) = self.pending_undo_stash.remove(&outcome.label) {
                        self.undo_stash = Some(token);
                    }
                    message = Some(detail);
                }
                Err(err) => {
                    // A failed delete must not leave the token waiting to be
                    // installed by a later, unrelated outcome with the same
                    // label.
                    self.pending_undo_branch.remove(&outcome.label);
                    self.pending_undo_stash.remove(&outcome.label);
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
        if resolver_staged {
            self.advance_resolver();
        }
        if push_after {
            // "Commit and Push" lands here: the commit is in, so the push the
            // split-button promised starts now. Its own notice (progress or
            // "no remote configured") replaces the commit sentence when it
            // has something to say.
            self.push_after_commit = false;
            self.push_current();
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

    /// Apply a worktree file filter from the desktop GUI.
    pub fn set_filter_text(&mut self, text: &str) {
        let before = self.selected_target();
        self.filter = text.to_owned();
        self.rebuild();
        self.select_after_filter(before);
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
        // `filtering` is checked before the global ctrl-c in `handle_key`, so
        // this handler has to own it: without an arm here ctrl-c is swallowed.
        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
            return self.ctrl_c();
        }
        // The ref places filter names, not paths, so they edit their own copy:
        // one pattern must not silently narrow a list it was never typed in.
        match self.place {
            Place::Branches => return self.handle_name_filter_key(key, false),
            Place::Stash => return self.handle_name_filter_key(key, true),
            _ => {}
        }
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

    /// The same rules for the branch and stash lists, whose filter matches a
    /// name instead of a path.
    fn handle_name_filter_key(&mut self, key: KeyEvent, stash: bool) -> bool {
        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
            return self.ctrl_c();
        }
        let mut text = if stash {
            self.stash.filter.clone()
        } else {
            self.branches.filter.clone()
        };
        match key.code {
            KeyCode::Enter => self.filtering = false,
            KeyCode::Esc => {
                self.filtering = false;
                text.clear();
            }
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => text.clear(),
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => text.push(c),
            _ => {}
        }
        if stash {
            self.stash.set_filter(text);
            self.stash.clamp_offset_to(self.stash_height);
        } else {
            self.branches.set_filter(text);
            self.branches.clamp_offset_to(self.branches_height);
        }
        true
    }

    /// Rebuild after a filter edit and put the cursor back on the file it was
    /// on, or on the nearest survivor of that group.
    fn keep_selection(&mut self) {
        let before = self.selected_target();
        self.rebuild();
        self.select_after_filter(before);
    }

    fn select_after_filter(&mut self, target: Option<(Group, String)>) {
        if let Some((group, path)) = target
            && let Some(index) = self.rows.iter().enumerate().find_map(|(position, row)| {
                let matches = match row {
                    Row::Entry { index } => {
                        self.snapshot
                            .entries
                            .get(*index)
                            .is_some_and(|entry| entry.path == path)
                            && self.group_at(position) == Some(group)
                    }
                    Row::Header { .. } => false,
                };
                matches.then_some(position)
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
            let entries: Vec<usize> = self
                .snapshot
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| belongs(entry, group) && self.matches_filter(entry))
                .map(|(index, _)| index)
                .collect();
            let count = entries.len();
            if count == 0 {
                continue;
            }
            rows.push(Row::Header { group, count });
            for index in entries {
                rows.push(Row::Entry { index });
            }
        }
        self.rows = rows;
        // Tabs for files that left the snapshot (discarded, committed away)
        // close themselves; a tab must never open a file that is not there.
        self.open_tabs
            .retain(|tab| self.snapshot.entries.iter().any(|e| e.path == tab.path));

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
    /// A whole page of the changes list. `keep_cursor_visible` only scrolls
    /// when the cursor leaves the viewport, so a page-sized move would leave
    /// the screen looking unchanged; this steps the window too.
    fn page_selection(&mut self, pages: isize) {
        let height = self.list_height.max(1);
        let step = ((height - 1).max(1) as isize) * pages;
        self.move_selection(step);
        let max_offset = self.rows.len().saturating_sub(height) as isize;
        self.list_offset = (self.list_offset as isize + step).clamp(0, max_offset.max(0)) as usize;
        self.list_offset = self.list_offset.min(self.selected);
    }

    /// Keep the cursor on screen in whichever pane currently owns it.
    pub fn keep_cursor_visible(&mut self) {
        let height = self.list_height.max(1);
        if self.selected < self.list_offset {
            self.list_offset = self.selected;
        } else if self.selected >= self.list_offset + height {
            self.list_offset = self.selected + 1 - height;
        }
        self.list_offset = self.list_offset.min(self.rows.len().saturating_sub(height));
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
        // An unmerged file has no useful diff — it has three sides and a
        // decision to make, so a file editor is the wrong place to send the
        // user. Enter on one opens the resolver instead.
        if !staged && self.selected_is_unmerged() {
            self.open_resolver(&path);
            self.place = Place::Merge;
            return;
        }
        self.load_diff(path.clone(), staged);
        if self
            .diff
            .as_ref()
            .is_some_and(|diff| diff.path == path && diff.staged == staged)
        {
            self.pin_tab(&path, staged);
        }
    }

    pub fn load_diff(&mut self, path: String, staged: bool) {
        self.open_diff(path, staged, true);
    }

    /// Read a diff into the pane. `take_focus` is false for the automatic
    /// preview: the list keeps the keys, so `j` keeps walking the files.
    fn open_diff(&mut self, path: String, staged: bool, take_focus: bool) {
        match self.read_patch(&path, staged, self.ignore_whitespace) {
            Ok((patch, source, truncated)) => {
                let mut state =
                    DiffState::with_source(path, staged, patch, source, self.diff_layout);
                state.ignore_whitespace = self.ignore_whitespace;
                state.apply_style(!self.no_syntax, self.theme.syntax_palette);
                self.diff = Some(state);
                if truncated {
                    self.notice = Some(
                        "diff is larger than 2 MB or 200k lines — showing a truncated view"
                            .to_owned(),
                    );
                }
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
    fn read_patch(
        &self,
        path: &str,
        staged: bool,
        ignore_whitespace: bool,
    ) -> Result<(FilePatch, syntax::SyntaxSource, bool), RepoError> {
        let untracked = self
            .snapshot
            .entries
            .iter()
            .any(|entry| entry.path == path && entry.kind == Kind::Untracked);
        let patch = if untracked && !staged {
            self.repo.diff_untracked(path)?
        } else {
            self.repo
                .diff_with_whitespace(path, staged, FULL_CONTEXT, ignore_whitespace)?
        };
        let truncated = patch.truncated;
        let source = syntax::SyntaxSource::from_patch(&patch);
        // A file longer than FULL_CONTEXT has holes between its hunks. Re-read
        // it with enough context to cover every line; the patch on screen keeps
        // its original shape. With syntax off, or a truncated patch, skip the
        // second diff entirely.
        let source =
            if truncated || self.no_syntax || source.is_complete() || (untracked && !staged) {
                source
            } else {
                syntax::SyntaxSource::from_patch(&self.repo.diff_full(path, staged)?)
            };
        Ok((patch, source, truncated))
    }

    /// Re-read the open diff with the current layout, keeping the cursor row.
    fn reload_diff(&mut self) {
        let Some((path, staged, row, offset, pan, query, searching, visual, folded, wrap)) =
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
                    diff.context_folded,
                    diff.wrap_lines,
                )
            })
        else {
            return;
        };
        if let Ok((patch, source, _truncated)) =
            self.read_patch(&path, staged, self.ignore_whitespace)
        {
            let mut state = DiffState::with_source(path, staged, patch, source, self.diff_layout);
            state.ignore_whitespace = self.ignore_whitespace;
            state.wrap_lines = wrap;
            if !folded {
                state.context_folded = false;
                state.model = DiffState::build_model(&state.patch, self.diff_layout, false);
            }
            state.apply_style(!self.no_syntax, self.theme.syntax_palette);
            let last = state.model.len().saturating_sub(1);
            state.row = row.min(last);
            // A shorter diff must not leave the view scrolled past its new
            // bottom. Only on reload: interactive navigation keeps its own
            // `ensure_visible` clamp semantics.
            let height = self.page_height();
            state.offset = offset
                .min(state.row)
                .min(state.model.len().saturating_sub(height));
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
        // An unmerged entry has three sides in the index, not a diff: parsing
        // git's combined diff would fail. Show a pointer to the resolver.
        if self.selected_is_unmerged() {
            let patch = FilePatch::default();
            let source = syntax::SyntaxSource::from_patch(&patch);
            let mut state =
                DiffState::with_source(path.clone(), false, patch, source, self.diff_layout);
            state.apply_style(!self.no_syntax, self.theme.syntax_palette);
            state.set_note(&format!(
                "{path} is unmerged — open the resolver to choose sides"
            ));
            self.diff = Some(state);
            self.note_preview_tab(&path, false);
            return;
        }
        let staged = self.selected_staged_side();
        self.open_diff(path.clone(), staged, false);
        if self
            .diff
            .as_ref()
            .is_some_and(|diff| diff.path == path && diff.staged == staged)
        {
            self.note_preview_tab(&path, staged);
        }
    }

    /// Record the preview tab for the file the cursor just landed on. A
    /// pinned tab for the same file absorbs the preview; otherwise the one
    /// preview tab is replaced in place (or appended when there is none).
    fn note_preview_tab(&mut self, path: &str, staged: bool) {
        if self
            .open_tabs
            .iter()
            .any(|tab| !tab.preview && tab.path == path && tab.staged == staged)
        {
            self.open_tabs.retain(|tab| !tab.preview);
            return;
        }
        if let Some(tab) = self.open_tabs.iter_mut().find(|tab| tab.preview) {
            tab.path = path.to_owned();
            tab.staged = staged;
        } else {
            self.open_tabs.push(EditorTab {
                path: path.to_owned(),
                staged,
                preview: true,
            });
        }
    }

    /// Pin the tab for `path`: Enter turns a preview into a kept tab.
    fn pin_tab(&mut self, path: &str, staged: bool) {
        if let Some(tab) = self
            .open_tabs
            .iter_mut()
            .find(|tab| tab.path == path && tab.staged == staged)
        {
            tab.preview = false;
        } else {
            self.open_tabs.push(EditorTab {
                path: path.to_owned(),
                staged,
                preview: false,
            });
        }
    }

    /// Open the tab at `index`: move the list cursor to its file (on the
    /// tab's side) and load its diff with the keys.
    pub fn activate_tab(&mut self, index: usize) {
        let Some(tab) = self.open_tabs.get(index).cloned() else {
            return;
        };
        let row = self.rows.iter().enumerate().find_map(|(position, row)| {
            let Row::Entry { index: entry, .. } = row else {
                return None;
            };
            let entry = self.snapshot.entries.get(*entry)?;
            let staged_side = self.group_at(position) == Some(Group::Staged);
            (entry.path == tab.path && staged_side == tab.staged).then_some(position)
        });
        let Some(row) = row else {
            // The file moved sides or left the snapshot: drop the stale tab
            // instead of opening nothing with a confident click.
            self.close_tab(index);
            return;
        };
        self.selected = row;
        self.load_diff(tab.path, tab.staged);
    }

    /// Close the tab at `index`. Closing the file on show activates its
    /// neighbour; closing the last tab empties the editor.
    pub fn close_tab(&mut self, index: usize) {
        if index >= self.open_tabs.len() {
            return;
        }
        let closed = self.open_tabs.remove(index);
        let was_active = self
            .diff
            .as_ref()
            .is_some_and(|diff| diff.path == closed.path && diff.staged == closed.staged);
        if !was_active {
            return;
        }
        if self.open_tabs.is_empty() {
            self.diff = None;
            self.focus = Focus::Worktree;
        } else {
            self.activate_tab(index.min(self.open_tabs.len() - 1));
        }
    }

    /// Refuse to leave while a write is *running*: the process exiting under a
    /// `git apply` is how an index ends up half-written. Only ctrl-c can force
    /// that, and only on a second press. Queued-only work is cancelled here —
    /// it has not been handed to the worker, so nothing is left behind.
    fn request_quit(&mut self) {
        if self.jobs.running().is_some() {
            self.notice =
                Some("a write is running — wait for it, or ctrl-k cancels what is queued".into());
            return;
        }
        if self.jobs.busy() {
            self.cancel_jobs();
            if self.jobs.busy() {
                return;
            }
        }
        self.should_quit = true;
    }

    /// One place for ctrl-c so the global handler and the text-field handlers
    /// agree. A modal is always a cancel rather than an exit; on the bare
    /// screen a running write needs two presses before it may be forced.
    fn ctrl_c(&mut self) -> bool {
        if let Some(overlay) = self.overlay.take() {
            match overlay {
                // Dropping a draft is not a request to leave the app.
                Overlay::Composer(_) | Overlay::CommitMenu { .. } => {}
                Overlay::Confirm(_) | Overlay::Prompt(_) => {
                    self.notice = Some("cancelled".to_owned());
                }
                // Any other modal is a cancel too: never fall through to quit.
                _ => {}
            }
            return true;
        }
        if self.filtering {
            self.filtering = false;
            self.filter.clear();
            self.rebuild();
            self.select_after_filter(None);
            return true;
        }
        if self.jobs.running().is_some() && !self.force_quit_armed {
            self.force_quit_armed = true;
            self.notice = Some("a write is in flight — ctrl-c again to force".into());
            return true;
        }
        self.force_quit_armed = false;
        if self.jobs.busy() {
            self.cancel_jobs();
        }
        self.should_quit = true;
        true
    }

    /// Open an overlay. A key prefix is only meaningful on the place that
    /// started it: carrying `g` or `]` into a text field would eat its next key.
    fn set_overlay(&mut self, overlay: Overlay) {
        self.pending_g = false;
        self.pending_bracket = None;
        self.overlay = Some(overlay);
    }

    /// Overlays that own the screen to the exclusion of global shortcuts.
    fn modal_overlay(&self) -> bool {
        matches!(
            self.overlay,
            Some(
                Overlay::Confirm(_)
                    | Overlay::Prompt(_)
                    | Overlay::Palette { .. }
                    | Overlay::Jump { .. }
                    | Overlay::Repos { .. }
                    | Overlay::Jobs
            )
        )
    }

    /// Keys that only move inside an overlay. They must not erase a notice —
    /// the frame replay has no clock, so a keypress is the only way it could
    /// disappear.
    fn overlay_navigation(&self, key: &KeyEvent) -> bool {
        let movement = matches!(
            key.code,
            KeyCode::Char('j' | 'k' | 'g' | 'G')
                | KeyCode::Down
                | KeyCode::Up
                | KeyCode::Home
                | KeyCode::End
                | KeyCode::PageDown
                | KeyCode::PageUp
        );
        let paging = matches!(
            key.code,
            KeyCode::Char(' ') | KeyCode::PageDown | KeyCode::PageUp
        );
        match self.overlay {
            Some(Overlay::Help { .. } | Overlay::Blame { .. }) => movement || paging,
            Some(Overlay::Settings { .. }) => movement,
            Some(Overlay::Hidden { .. }) => {
                matches!(
                    key.code,
                    KeyCode::Char('j' | 'k') | KeyCode::Down | KeyCode::Up
                )
            }
            Some(Overlay::CommitMenu { .. } | Overlay::Repos { .. }) => {
                matches!(
                    key.code,
                    KeyCode::Char('j' | 'k') | KeyCode::Down | KeyCode::Up
                )
            }
            _ => false,
        }
    }

    /// Handle one key press. Returns `true` if the screen needs a redraw.
    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        let key = if matches!(self.config.keymap, crate::config::KeymapPreset::Emacs)
            && key.modifiers.contains(KeyModifiers::CONTROL)
        {
            match key.code {
                KeyCode::Char('n') => KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
                KeyCode::Char('p') => KeyEvent::new(KeyCode::Up, KeyModifiers::NONE),
                _ => key,
            }
        } else {
            key
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if self.welcome {
            if ctrl && matches!(key.code, KeyCode::Char('c')) {
                return self.ctrl_c();
            }
            if matches!(key.code, KeyCode::Esc | KeyCode::Enter) {
                self.welcome = false;
            }
            return true;
        }
        if let Some(step) = self.tour {
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => self.tour = None,
                KeyCode::Char('n') | KeyCode::Enter | KeyCode::Right => {
                    self.tour = if step + 1 >= 4 { None } else { Some(step + 1) };
                }
                KeyCode::Char('p') | KeyCode::Left => {
                    self.tour = Some(step.saturating_sub(1));
                }
                _ => {}
            }
            return true;
        }
        if !self.overlay_navigation(&key) {
            self.notice = None;
        }

        // While the list's filter is being typed it owns every letter, but a
        // function key is never text: F1, F2 and F3 still work there.
        if ctrl && matches!(key.code, KeyCode::Char('c')) {
            return self.ctrl_c();
        }
        // Undo last commit works from any place, not only while the worktree
        // list owns the keys.
        if ctrl && matches!(key.code, KeyCode::Char('z')) {
            self.request_undo_commit();
            return true;
        }

        // A running fetch can be stopped from anywhere, and a failed one can
        // be retried on the real terminal — both are global, like ctrl-c.
        if ctrl && matches!(key.code, KeyCode::Char('k')) && self.sync.is_some() {
            self.cancel_sync();
            return true;
        }
        // Function keys can never be text, so they work even inside the
        // composer, where `?` and `,` are characters the user wants to type.
        // F1 settings, F2 the key reference, F3 the job log — the row every
        // desktop app has.
        if key.code == KeyCode::F(1)
            && !self.modal_overlay()
            && !matches!(self.overlay, Some(Overlay::Settings { .. }))
        {
            self.open_settings();
            return true;
        }
        if key.code == KeyCode::F(2)
            && !self.modal_overlay()
            && !matches!(self.overlay, Some(Overlay::Help { .. }))
        {
            self.help_query.clear();
            self.help_searching = false;
            self.set_overlay(Overlay::Help { offset: 0 });
            return true;
        }
        if key.code == KeyCode::F(3)
            && !self.modal_overlay()
            && !matches!(self.overlay, Some(Overlay::Jobs))
        {
            self.set_overlay(Overlay::Jobs);
            return true;
        }
        if key.code == KeyCode::F(7) && !self.modal_overlay() {
            self.tour = Some(0);
            return true;
        }

        if !self.overlay.is_some()
            && !self.filtering
            && ctrl
            && matches!(key.code, KeyCode::Char('p'))
        {
            self.open_jump();
            return true;
        }
        if !self.overlay.is_some()
            && !self.filtering
            && ctrl
            && matches!(key.code, KeyCode::Char('o'))
        {
            self.open_repos();
            return true;
        }

        if self.filtering {
            return self.handle_filter_key(key);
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
                Some(Overlay::Blame { offset }) => {
                    let height = self.screen_height;
                    self.handle_blame_key(key, offset, height)
                }
                Some(Overlay::Hidden { .. }) => self.handle_hidden_key(key),
                Some(Overlay::Palette { .. }) => self.handle_palette_key(key, ctrl),
                Some(Overlay::Jump { .. }) => self.handle_jump_key(key, ctrl),
                Some(Overlay::Repos { .. }) => self.handle_repos_key(key, ctrl),
                Some(Overlay::CommitMenu { .. }) => self.handle_commit_menu_key(key),
                None => false,
            };
        }

        // A search box is a text field and owns printable keys, except `:`
        // on an empty query: the palette stays reachable there while a user
        // can still type punctuation into a real query.
        let diff_searching =
            self.place == Place::Changes && self.diff.as_ref().is_some_and(|d| d.searching);
        let inspector_searching = matches!(self.place, Place::History | Place::Graph)
            && self
                .history
                .inspector
                .as_ref()
                .and_then(|inspector| inspector.patch.as_ref())
                .is_some_and(|patch| patch.searching);
        if matches!(key.code, KeyCode::Char(':')) && !self.filtering {
            let empty_query = if diff_searching {
                self.diff
                    .as_ref()
                    .and_then(|diff| diff.query.as_deref())
                    .is_none_or(str::is_empty)
            } else if inspector_searching {
                self.history
                    .inspector
                    .as_ref()
                    .and_then(|inspector| inspector.patch.as_ref())
                    .and_then(|patch| patch.query.as_deref())
                    .is_none_or(str::is_empty)
            } else {
                true
            };
            if empty_query {
                self.set_overlay(Overlay::Palette {
                    query: String::new(),
                    selected: 0,
                });
                return true;
            }
        }
        if diff_searching {
            return self.handle_search_key(key);
        }
        if inspector_searching {
            return self.handle_inspector_search_key(key);
        }

        // An auth failure leaves a notice waiting for `p`; plain letter
        // shortcuts must not fire behind it (push/pop/previous-hunk/etc).
        if self.auth.is_some()
            && !ctrl
            && matches!(key.code, KeyCode::Char(c) if c.is_ascii_alphabetic())
        {
            if key.code == KeyCode::Char('p') {
                self.passthrough_requested = true;
            }
            return true;
        }

        // Settings sit beside the reference for the same reason: `,` is the
        // editor's muscle memory (Ctrl+,) and there is nothing else to bind it
        // to once the overlay is open.
        if matches!(key.code, KeyCode::Char(',')) {
            self.open_settings();
            return true;
        }

        // `?` asks for the key reference; F2 does the same even inside a text
        // field because a function key is never text.
        if matches!(key.code, KeyCode::Char('?')) && !self.modal_overlay() {
            self.help_query.clear();
            self.help_searching = false;
            self.set_overlay(Overlay::Help { offset: 0 });
            return true;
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
            KeyCode::Char('6') => {
                self.enter_place(Place::Graph);
                return true;
            }
            _ => {}
        }

        // `z` zooms the pane you are in (tmux's key for the same idea). Nothing
        // resizes by itself: the layout only moves when asked.
        if key.code == KeyCode::Char('z') && !ctrl && !self.pending_g {
            let has_pane = match self.place {
                Place::Changes => true,
                Place::History | Place::Graph => self.history.inspector.is_some(),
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

        if !ctrl && key.code == KeyCode::Char('r') && self.external_notice.is_some() {
            self.reload_places();
            return true;
        }
        if !ctrl && matches!(key.code, KeyCode::Char('{') | KeyCode::Char('}')) {
            let delta = if key.code == KeyCode::Char('}') {
                2
            } else {
                -2
            };
            self.adjust_sidebar(delta);
            return true;
        }

        match self.place {
            Place::History | Place::Graph => {
                // While the inspector is open the commit list is not drawn, so
                // its keys must never go there: `Worktree` drives the file
                // column, `Inspector` the patch.
                if self.history.inspector.is_some() {
                    match self.focus {
                        Focus::Worktree => self.handle_inspector_files_key(key, ctrl),
                        Focus::Inspector | Focus::Diff => self.handle_inspector_key(key, ctrl),
                    }
                } else {
                    self.handle_history_key(key, ctrl)
                }
            }
            Place::Branches => self.handle_branches_key(key, ctrl),
            Place::Stash => self.handle_stash_key(key, ctrl),
            Place::Merge => self.handle_merge_key(key, ctrl),
            Place::Changes => match self.focus {
                Focus::Worktree => self.handle_worktree_key(key, ctrl),
                Focus::Diff => self.handle_diff_key(key, ctrl),
                Focus::Inspector => self.handle_inspector_key(key, ctrl),
            },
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
            // Ctrl+K cancels queued writes when there are any; otherwise it is
            // the backward section jump. Shadowing it unconditionally made it
            // impossible to walk back to Staged in the stacked workbench.
            KeyCode::Char('k') if ctrl && self.jobs.busy() => self.cancel_jobs(),
            KeyCode::Char('z') if ctrl => self.request_undo_commit(),
            KeyCode::Char('f') if ctrl => self.page_selection(1),
            KeyCode::Char('b') if ctrl => self.page_selection(-1),
            // Sections, by the same four keys the patch uses for change blocks.
            KeyCode::Char('j') | KeyCode::Char('l') | KeyCode::Enter | KeyCode::Right if ctrl => {
                self.jump_group(true)
            }
            KeyCode::Char('k') | KeyCode::Char('h') | KeyCode::Backspace | KeyCode::Left
                if ctrl =>
            {
                self.jump_group(false)
            }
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
            KeyCode::Home => self.select_edge(false),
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
                    self.notice = Some(crate::diagnostics::failure("refresh", &err, crate::diagnostics::REFRESH_HINT));
                }
            }
            KeyCode::Char(' ') => self.stage_selection(),
            KeyCode::Char('m') => self.toggle_mark(),
            // The patch on the right scrolls without taking the focus: `>`/`<`
            // and `0` have no meaning in the list, so they reach the preview.
            KeyCode::Char('>') => self.diff_scroll(8),
            KeyCode::Char('<') => self.diff_scroll(-8),
            KeyCode::Char('0') => self.diff_scroll_start(),
            // Shift-J/K extends the mark range while something is being marked;
            // with no mark to extend it is the pane's half page, so the keys
            // read the same in the list and in the patch.
            KeyCode::Char('J') if self.mark_anchor.is_none() => self.diff_half(1),
            KeyCode::Char('K') if self.mark_anchor.is_none() => self.diff_half(-1),
            KeyCode::Char('J') => self.extend_marks(1),
            KeyCode::Char('K') => self.extend_marks(-1),
            KeyCode::Char('x') => self.discard_selection(),
            KeyCode::Char('u') => self.restore_discarded(),
            KeyCode::Char('S') => self.stage_section(),
            KeyCode::Char('X') => self.discard_section(),
            KeyCode::Char('y') => self.copy_path(),
            KeyCode::Char('R') => self.rename_selected(),
            KeyCode::Char('D') => self.delete_selection(),
            KeyCode::Char('i') => self.ignore_selected(),
            KeyCode::Char('B') => self.show_blame(),
            KeyCode::Char('H') => self.hide_selected(false),
            KeyCode::Char('W') => self.hide_selected(true),
            KeyCode::F(4) => self.open_hidden(),
            KeyCode::Char('c') => self.open_composer(false),
            KeyCode::Char('C') if !ctrl => self.open_commit_menu(),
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
            Place::History | Place::Graph => {
                if self.history.inspector.is_some() {
                    let height = self.history_height;
                    if self.focus == Focus::Worktree {
                        self.history.inspector_edge(end, height);
                        self.open_inspector_file(false);
                    } else if let Some(diff) = self.active_diff_mut() {
                        let last = diff.model.len().saturating_sub(1);
                        self.diff_jump(if end { last } else { 0 });
                    }
                } else {
                    self.history.select_edge(end, self.history_height);
                }
            }
            Place::Branches => self.branches.select_edge(end, self.branches_height),
            Place::Stash => {
                if self.stash.peek.is_some() {
                    let height = self.stash_height;
                    if self.focus == Focus::Diff {
                        let last = self
                            .active_diff()
                            .map_or(0, |diff| diff.model.len().saturating_sub(1));
                        self.diff_jump(if end { last } else { 0 });
                    } else {
                        self.stash.peek_edge(end, height, self.diff_layout);
                    }
                } else {
                    let height = self.stash_height;
                    self.stash.selected = if end { last(self.stash.len()) } else { 0 };
                    self.stash.ensure_visible(height);
                }
            }
            Place::Merge => {
                if let Some(resolver) = &mut self.resolver {
                    resolver.selected = if end {
                        resolver.conflicts().saturating_sub(1)
                    } else {
                        0
                    };
                }
            }
        }
    }

    fn toggle_diff_fold(&mut self) {
        if let Some(diff) = self.active_diff_mut() {
            diff.toggle_fold();
        }
    }

    fn toggle_diff_wrap(&mut self) {
        if let Some(diff) = self.active_diff_mut() {
            diff.wrap_lines = !diff.wrap_lines;
            diff.pan = 0;
        }
    }

    fn handle_diff_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        if self.diff.is_none() {
            self.focus = Focus::Worktree;
            return true;
        }
        if self
            .diff
            .as_ref()
            .is_some_and(|diff| diff.ignore_whitespace)
            && matches!(key.code, KeyCode::Char(' ' | 'v' | 'd'))
        {
            self.notice = Some("ignore-whitespace view is read-only — W turns it off".to_owned());
            return true;
        }
        match key.code {
            KeyCode::Char('W') => {
                self.ignore_whitespace = !self.ignore_whitespace;
                self.reload_diff();
            }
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
            KeyCode::Tab | KeyCode::BackTab => {
                self.focus = Focus::Worktree;
            }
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
            KeyCode::Home => self.diff_jump(0),
            KeyCode::Char('G') | KeyCode::End => {
                let last = self
                    .diff
                    .as_ref()
                    .map_or(0, |diff| diff.model.len().saturating_sub(1));
                self.diff_jump(last);
            }
            KeyCode::Char('d') if ctrl => self.diff_half(1),
            KeyCode::Char('u') if ctrl => self.diff_half(-1),
            // `Shift` is the "big step" of the pane: `J`/`K` half a screen down
            // and up (the text moves with the cursor, like `Ctrl+D`), `H`/`L`
            // half a screen sideways — the arrows, one size up.
            KeyCode::Char('J') => self.diff_half(1),
            KeyCode::Char('K') => self.diff_half(-1),
            KeyCode::Char('f') if ctrl => self.diff_page(1),
            KeyCode::Char('b') if ctrl => self.diff_page(-1),
            KeyCode::Char('f') => self.toggle_diff_fold(),
            KeyCode::Char('T') => self.toggle_diff_wrap(),
            KeyCode::Char('n') => self.diff_next(),
            KeyCode::Char('p') => self.diff_previous_hunk(),
            KeyCode::Char('H') => self.diff_scroll(-(self.page_width() as isize / 2)),
            KeyCode::Char('L') => self.diff_scroll(self.page_width() as isize / 2),
            KeyCode::Char('0') => self.diff_scroll_start(),
            KeyCode::Char('|') => {
                self.diff_layout = self.diff_layout.next();
                self.reload_diff();
            }
            // Sideways: `<`/`>` are a symmetric pair that needs no modifier,
            // `l`/`→` is the natural "onwards", `H`/`L` move half a screen and
            // `0` goes back to the first column.
            KeyCode::Char('>') | KeyCode::Char('l') | KeyCode::Right => self.diff_scroll(8),
            KeyCode::Char('<') => self.diff_scroll(-8),
            // The old `+`/`-` pair still works; it is only a second spelling.
            KeyCode::Char('+') | KeyCode::Char('=') => self.diff_scroll(8),
            KeyCode::Char('-') => self.diff_scroll(-8),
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

    /// Text columns the patch pane last had, for half-screen sideways steps.
    fn page_width(&self) -> usize {
        self.active_diff().map_or(40, |diff| diff.text_room).max(1)
    }

    fn diff_page(&mut self, pages: isize) {
        let height = self.page_height();
        if let Some(diff) = self.active_diff_mut() {
            diff.page_by(pages, height);
        }
    }

    /// Half a screen down (`1`) or up (`-1`), cursor and text together.
    fn diff_half(&mut self, direction: isize) {
        let height = self.page_height();
        let rows = ((height / 2).max(1) as isize) * direction;
        let Some(diff) = self.active_diff_mut() else {
            self.notice = Some("no patch in the pane — press enter on a file".to_owned());
            return;
        };
        let before = diff.offset;
        diff.scroll_by(rows, height);
        if diff.offset == before {
            // Nothing moved: say why, otherwise the key reads as broken.
            self.notice = Some(if direction > 0 {
                "already at the end of the patch".to_owned()
            } else {
                "already at the top of the patch".to_owned()
            });
        }
    }

    fn diff_move(&mut self, delta: isize) {
        if let Some(diff) = self.active_diff_mut() {
            diff.move_row(delta);
        }
    }

    fn diff_jump(&mut self, row: usize) {
        if let Some(diff) = self.active_diff_mut() {
            diff.jump_to(row);
        }
    }

    /// Sideways scroll of whichever patch has the keys: the file in Changes,
    /// the commit patch in the inspector, the file in a stash peek.
    fn diff_scroll(&mut self, delta: isize) {
        let Some(diff) = self.active_diff_mut() else {
            self.notice = Some("no patch in the pane — press enter on a file".to_owned());
            return;
        };
        let before = diff.pan;
        diff.pan_by(delta);
        if diff.pan == before {
            self.notice = Some(if delta > 0 {
                "the longest line already fits — nothing further right".to_owned()
            } else {
                "already at the first column".to_owned()
            });
        }
    }

    fn diff_scroll_start(&mut self) {
        let Some(diff) = self.active_diff_mut() else {
            self.notice = Some("no patch in the pane — press enter on a file".to_owned());
            return;
        };
        if diff.pan == 0 {
            self.notice = Some("already at the first column".to_owned());
            return;
        }
        diff.pan = 0;
    }

    /// The patch the keys are driving: the worktree diff in Changes, the commit
    /// patch while the history inspector has the keys, the file in a stash peek.
    pub(crate) fn active_diff_mut(&mut self) -> Option<&mut DiffState> {
        match self.place {
            Place::Changes => self.diff.as_mut(),
            Place::History | Place::Graph => self
                .history
                .inspector
                .as_mut()
                .and_then(|inspector| inspector.patch.as_mut()),
            Place::Stash => self
                .stash
                .peek
                .as_mut()
                .and_then(|peek| peek.patch.as_mut()),
            Place::Branches | Place::Merge => None,
        }
    }

    pub(crate) fn active_diff(&self) -> Option<&DiffState> {
        match self.place {
            Place::Changes => self.diff.as_ref(),
            Place::History | Place::Graph => self
                .history
                .inspector
                .as_ref()
                .and_then(|inspector| inspector.patch.as_ref()),
            Place::Stash => self
                .stash
                .peek
                .as_ref()
                .and_then(|peek| peek.patch.as_ref()),
            Place::Branches | Place::Merge => None,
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
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(query) = diff.query.as_mut() {
                    query.clear();
                }
            }
            KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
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
            Row::Entry { .. } => None,
        })
    }

    /// The (group, path) the cursor sits on.
    fn selected_target(&self) -> Option<(Group, String)> {
        match self.rows.get(self.selected)? {
            Row::Entry { index } => {
                let entry = self.snapshot.entries.get(*index)?;
                Some((self.group_at(self.selected)?, entry.path.clone()))
            }
            Row::Header { .. } => None,
        }
    }

    /// Mark or unmark the file under the cursor.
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

    /// The (path, group) mark a row covers: one for a file, nothing for a
    /// header.
    fn marks_for_row(&self, row: usize) -> Vec<Mark> {
        let group = self.group_at(row);
        match self.rows.get(row) {
            Some(Row::Entry { index }) => {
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
            _ => Vec::new(),
        }
    }

    /// The (path, group) pairs the row under the cursor covers.
    fn cursor_marks(&self) -> Vec<Mark> {
        self.marks_for_row(self.selected)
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
        self.stage_marks(self.selection());
    }

    /// Stage or unstage an explicit set of rows. The cursor, a mark range and a
    /// whole section all end up here; only the source of the marks differs.
    /// Returns true when a warning or refusal was set on `self.notice`.
    fn stage_marks(&mut self, marks: Vec<Mark>) -> bool {
        let mut stage = Vec::new();
        let mut unstage = Vec::new();
        let mut unmerged = None;
        for mark in marks {
            let entry = self
                .snapshot
                .entries
                .iter()
                .find(|entry| entry.path == mark.path);
            // `git add` on an unmerged path drops the conflict entries and
            // stages the file with its `<<<<<<<` markers in place — a bogus
            // "resolution". Resolving is M5's job.
            if entry.is_some_and(|entry| entry.kind == Kind::Unmerged) {
                unmerged = Some(mark.path.clone());
                continue;
            }
            // A rename is one change with two paths: staging only the new one
            // records an addition and leaves the old deletion behind, and
            // unstaging only the new one leaves a staged deletion of the old
            // path, so the next commit deletes the file. Both travel together.
            let orig = entry.and_then(|entry| entry.orig_path.clone());
            let target = if mark.group == Group::Staged {
                &mut unstage
            } else {
                &mut stage
            };
            for path in std::iter::once(mark.path).chain(orig) {
                if !target.contains(&path) {
                    target.push(path);
                }
            }
        }
        // One path can be marked in two sections at once (`MM`, `AM`). Running
        // `add` and then `restore --staged` on it is not "both": the last one
        // wins, and for an `AM` entry that drops it from the index. Neither is
        // what the person meant, so it is dropped from both lists.
        let mut both = Vec::new();
        stage.retain(|path| {
            if unstage.contains(path) {
                both.push(path.clone());
                false
            } else {
                true
            }
        });
        unstage.retain(|path| !both.contains(path));
        let warned = unmerged.is_some() || !both.is_empty();
        if let Some(path) = unmerged {
            self.notice = Some(format!("{path} is unmerged — resolve it first"));
        } else if let Some(path) = both.first() {
            self.notice = Some(format!(
                "{path} is marked in both sections, so it was left alone"
            ));
        }
        if stage.is_empty() && unstage.is_empty() {
            self.notice
                .get_or_insert_with(|| "nothing selected".to_owned());
            return true;
        }
        // Marks are cleared only once the write is accepted: see `after_jobs`.
        if !stage.is_empty() {
            self.submit(Op::Stage(stage));
        }
        if !unstage.is_empty() {
            self.submit(Op::Unstage(unstage));
        }
        warned
    }

    pub fn discard_selection(&mut self) {
        self.discard_marks(self.selection());
    }

    /// Every visible row of the section the cursor is in, headers included by
    /// virtue of `group_at` finding the nearest one above the cursor.
    fn section_marks(&self) -> Option<(Group, Vec<Mark>)> {
        let group = self.group_at(self.selected)?;
        let marks = self
            .snapshot
            .entries
            .iter()
            .filter(|entry| belongs(entry, group) && self.matches_filter(entry))
            .map(|entry| Mark {
                path: entry.path.clone(),
                group,
            })
            .collect();
        Some((group, marks))
    }

    pub fn stage_section(&mut self) {
        match self.section_marks() {
            Some((group, marks)) if !marks.is_empty() => {
                // A warning or refusal from `stage_marks` must not be replaced
                // by the success sentence.
                if !self.stage_marks(marks) {
                    self.notice = Some(format!(
                        "{} section",
                        if group == Group::Staged {
                            "unstaged"
                        } else {
                            "staged"
                        }
                    ));
                }
            }
            _ => self.notice = Some("the cursor is not in a section".to_owned()),
        }
    }

    pub fn discard_section(&mut self) {
        match self.section_marks() {
            Some((_, marks)) if !marks.is_empty() => self.discard_marks(marks),
            _ => self.notice = Some("the cursor is not in a section".to_owned()),
        }
    }

    fn discard_marks(&mut self, marks: Vec<Mark>) {
        let mut staged: Vec<String> = Vec::new();
        let mut tracked: Vec<String> = Vec::new();
        let mut untracked: Vec<String> = Vec::new();
        let mut unmerged = None;
        for mark in marks {
            let entry = self
                .snapshot
                .entries
                .iter()
                .find(|entry| entry.path == mark.path);
            if entry.is_some_and(|entry| entry.kind == Kind::Unmerged) {
                unmerged = Some(mark.path.clone());
                continue;
            }
            let target = if mark.group == Group::Staged {
                &mut staged
            } else if mark.group == Group::Untracked
                || entry.is_some_and(|entry| entry.kind == Kind::Untracked)
            {
                &mut untracked
            } else {
                &mut tracked
            };
            if !target.contains(&mark.path) {
                target.push(mark.path);
            }
        }
        // A path marked in both Staged and Changes is fully covered by the
        // staged reset, so it must not be captured/discarded twice.
        tracked.retain(|path| !staged.contains(path));
        if let Some(path) = unmerged {
            self.notice = Some(format!("{path} is unmerged — resolve it first"));
        }
        if tracked.is_empty() && untracked.is_empty() && staged.is_empty() {
            self.notice
                .get_or_insert_with(|| "nothing selected".to_owned());
            return;
        }
        self.set_overlay(Overlay::Confirm(self.confirm_for(Pending::Discard {
            tracked,
            untracked,
            staged,
        })));
    }

    /// `D`: remove the files from disk. The prompt is the only difference from a
    /// discard — the selection rules are the same.
    pub fn delete_selection(&mut self) {
        if let Some((tracked, untracked)) = self.split_marks(self.selection()) {
            self.set_overlay(Overlay::Confirm(
                self.confirm_for(Pending::DeleteFiles { tracked, untracked }),
            ));
        }
    }

    /// `R`: rename the file under the cursor, pre-filled with its path.
    pub fn rename_selected(&mut self) {
        match self.selected_entry() {
            Some(entry) if entry.kind != Kind::Unmerged => {
                let from = entry.path.clone();
                self.start_prompt(PromptKind::RenameFile { from });
            }
            Some(entry) => {
                let path = entry.path.clone();
                self.notice = Some(format!("{path} is unmerged — resolve it first"));
            }
            None => self.notice = Some("the cursor is not on a file".to_owned()),
        }
    }

    /// `i`: write the selected path into `.gitignore`.
    pub fn ignore_selected(&mut self) {
        match self.selected_entry() {
            Some(entry) => {
                let path = entry.path.clone();
                self.start_prompt(PromptKind::IgnoreFile { path });
            }
            None => self.notice = Some("the cursor is not on a file".to_owned()),
        }
    }

    /// Splits a selection into tracked and untracked paths, refusing unmerged
    /// entries. Both discard and delete act on exactly this shape.
    fn split_marks(&mut self, marks: Vec<Mark>) -> Option<(Vec<String>, Vec<String>)> {
        let mut tracked: Vec<String> = Vec::new();
        let mut untracked: Vec<String> = Vec::new();
        let mut unmerged = None;
        for mark in marks {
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
            return None;
        }
        Some((tracked, untracked))
    }

    /// Snapshot one worktree file so a line discard can be put back. Same
    /// limit and same refusal rule as [`Self::capture_undo`]: no copy, no
    /// removal. The bytes go through `RestoreFiles`, which writes them back
    /// without touching the index.
    fn capture_file_undo(&mut self, path: &str) -> Result<UndoDiscard, ()> {
        const LIMIT: u64 = 8 * 1024 * 1024;
        self.undo_discard = None;
        let full = self.repo.path(path);
        if std::fs::metadata(&full).is_ok_and(|meta| meta.len() > LIMIT) {
            return Err(());
        }
        match std::fs::read(&full) {
            Ok(bytes) => Ok(UndoDiscard {
                patch: String::new(),
                files: vec![(path.to_owned(), bytes)],
                staged_patch: String::new(),
                remove: Vec::new(),
            }),
            Err(_) => Err(()),
        }
    }

    /// Take the copy that makes the coming discard reversible. Runs on the UI
    /// thread, before the job is queued: by the time the worker runs, the only
    /// copy of those lines is gone. On any failure the caller must refuse the
    /// discard: an unrecoverable change must never be removed, and a failed
    /// capture must not leave a stale undo slot behind.
    fn capture_undo(
        &mut self,
        tracked: &[String],
        untracked: &[String],
        staged: &[String],
    ) -> Result<UndoDiscard, ()> {
        const LIMIT: u64 = 8 * 1024 * 1024;
        // Any previous undo belongs to a different change. Drop it before
        // attempting a new capture so a failure never leaves a stale slot that
        // a later `u` would apply to the wrong files.
        self.undo_discard = None;
        let patch = if tracked.is_empty() {
            String::new()
        } else {
            match self.repo.worktree_patch(tracked) {
                Ok(patch) => patch,
                Err(_) => return Err(()),
            }
        };
        if patch.len() as u64 > LIMIT {
            return Err(());
        }
        let staged_patch = if staged.is_empty() {
            String::new()
        } else {
            match self.repo.staged_patch(staged) {
                Ok(patch) => patch,
                Err(_) => return Err(()),
            }
        };
        if staged_patch.len() as u64 > LIMIT {
            return Err(());
        }
        let mut files = Vec::new();
        for path in untracked {
            let full = self.repo.path(path);
            if std::fs::metadata(&full).is_ok_and(|meta| meta.len() > LIMIT) {
                return Err(());
            }
            match std::fs::read(&full) {
                Ok(bytes) => files.push((path.clone(), bytes)),
                // An unreadable file cannot be put back. The one exception is
                // a file that is already gone: there is nothing to restore.
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(()),
                Err(_) => {}
            }
        }
        let mut remove = Vec::new();
        for path in staged {
            let full = self.repo.path(path);
            match std::fs::read(&full) {
                Ok(bytes) => {
                    if bytes.len() as u64 > LIMIT {
                        return Err(());
                    }
                    files.push((path.clone(), bytes));
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => remove.push(path.clone()),
                Err(_) => return Err(()),
            }
        }
        Ok(UndoDiscard {
            files,
            patch,
            staged_patch,
            remove,
        })
    }

    /// Put back what the last discard removed. The tracked half is replayed as
    /// a patch, and whole files are written back as bytes — that half also
    /// carries the snapshot a line discard takes, because the reverse patch
    /// cannot be replayed forward once the unselected changes stay in place.
    /// Both go through the write queue so a stage queued behind them cannot
    /// interleave.
    pub fn restore_discarded(&mut self) {
        let Some(undo) = self.undo_discard.take() else {
            self.notice = Some("nothing to undo".to_owned());
            return;
        };
        let mut parts = Vec::new();
        if !undo.staged_patch.trim().is_empty() {
            self.submit(Op::ApplyCached {
                patch: undo.staged_patch,
                reverse: false,
            });
            parts.push("the staged changes");
        }
        if !undo.remove.is_empty() {
            let count = undo.remove.len();
            self.submit(Op::DeleteFiles(undo.remove));
            parts.push(if count == 1 {
                "the staged deletion"
            } else {
                "the staged deletions"
            });
        }
        if !undo.patch.trim().is_empty() {
            self.submit(Op::ApplyWorktree {
                patch: undo.patch,
                reverse: false,
            });
            parts.push("the tracked changes");
        }
        if !undo.files.is_empty() {
            let count = undo.files.len();
            self.submit(Op::RestoreFiles(undo.files));
            parts.push(if count == 1 { "the file" } else { "the files" });
        }
        if !parts.is_empty() {
            self.notice = Some(format!("restoring {}", parts.join(" and ")));
        }
    }

    /// Put back the branch the last `d` removed.
    ///
    /// The delete only forgot a name; the commits were never rewritten, so
    /// `git branch <name> <oid>` is the whole restore. One press, no token: an
    /// undo that needs a confirmation is not an undo.
    pub fn restore_branch(&mut self) {
        let Some((name, oid)) = self.undo_branch.take() else {
            self.notice = Some("no deleted branch to put back".to_owned());
            return;
        };
        self.submit(Op::RestoreBranch { name, oid });
    }

    /// Put back the stash the last `d` dropped.
    ///
    /// `stash drop` deletes the entry, not the commit, so `git stash store` can
    /// push it back on top of the stack. It comes back as the newest entry
    /// rather than at its old index, and the notice says so.
    pub fn restore_stash(&mut self) {
        let Some(undo) = self.undo_stash.take() else {
            self.notice = Some("no dropped stash to put back".to_owned());
            return;
        };
        self.notice = Some(format!("restoring {} (back at the top)", undo.reference));
        self.submit(Op::RestoreStash {
            oid: undo.oid,
            message: undo.subject,
        });
    }

    /// Untracked content exists nowhere else, so it needs the name typed;
    /// everything else is recoverable from the index and only needs a second
    /// press.
    fn confirm_for(&self, pending: Pending) -> Confirm {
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
        // One file is one decision: a plain yes or no. Only a delete of
        // untracked files keeps a heavier confirmation below.
        let (verb, tracked, untracked) = match &pending {
            Pending::Discard {
                tracked,
                untracked,
                staged,
            } => {
                let all: Vec<String> = tracked
                    .iter()
                    .chain(untracked)
                    .chain(staged)
                    .cloned()
                    .collect();
                ("discard", all, Vec::new())
            }
            Pending::DeleteFiles { tracked, untracked } => {
                ("delete", tracked.clone(), untracked.clone())
            }
            _ => ("", Vec::new(), Vec::new()),
        };
        if !verb.is_empty() && tracked.len() + untracked.len() == 1 {
            let only = tracked.first().or_else(|| untracked.first());
            let what = only.map(String::as_str).unwrap_or("this file").to_owned();
            // A discard keeps an undo copy of the untracked bytes, so only the
            // delete prompt has to warn.
            let lost = if untracked.is_empty() || verb == "discard" {
                ""
            } else {
                " (untracked — not recoverable)"
            };
            let hint = format!("{verb} {what}{lost}? y yes · n no");
            return Confirm::YesNo { pending, hint };
        }
        // A discard is a `y` whatever the batch holds: `u` puts the lines and
        // the untracked bytes back.
        if verb == "delete"
            && let Some(first) = untracked.first()
        {
            // Removing files from disk leaves no copy behind, so a batch asks
            // for the verb instead of one of the names.
            let expected = if untracked.len() > 1 {
                verb.to_owned()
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
        let hint = format!("{}? y yes · n no", pending.describe());
        Confirm::YesNo { pending, hint }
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
            for mark in self.marks_for_row(row) {
                if !self.marked.contains(&mark) {
                    self.marked.push(mark);
                }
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
            crate::ui::commit::Action::Cancel => {
                self.overlay = None;
                // A cancelled draft must not push whatever gets committed
                // later by a different route.
                self.push_after_commit = false;
            }
            crate::ui::commit::Action::Submit => self.submit_composer(),
        }
        true
    }

    fn handle_confirm_key(&mut self, key: KeyEvent) -> bool {
        // Both confirmations cancel on ctrl-c: a typed name and a plain yes/no
        // are the same decision, and neither should append `c` to the buffer.
        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
            return self.ctrl_c();
        }
        let Some(Overlay::Confirm(confirm)) = self.overlay.take() else {
            return false;
        };
        match confirm {
            Confirm::YesNo { pending, hint } => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') => self.run_pending(pending),
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc | KeyCode::Char('q') => {
                    self.notice = Some("cancelled".to_owned());
                }
                _ => self.set_overlay(Overlay::Confirm(Confirm::YesNo { pending, hint })),
            },
            Confirm::Typed {
                pending,
                expected,
                mut typed,
            } => match key.code {
                KeyCode::Esc => self.notice = Some("cancelled".to_owned()),
                // A branch name or path can contain `q`; only an empty buffer
                // treats it as the cancel key.
                KeyCode::Char('q') if typed.is_empty() => {
                    self.notice = Some("cancelled".to_owned());
                }
                KeyCode::Backspace => {
                    typed.pop();
                    self.set_overlay(Overlay::Confirm(Confirm::Typed {
                        pending,
                        expected,
                        typed,
                    }));
                }
                KeyCode::Enter if typed == expected => self.run_pending(pending),
                KeyCode::Enter => {
                    self.notice = Some(format!("type {expected} exactly, then Enter"));
                    self.set_overlay(Overlay::Confirm(Confirm::Typed {
                        pending,
                        expected,
                        typed: String::new(),
                    }));
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.set_overlay(Overlay::Confirm(Confirm::Typed {
                        pending,
                        expected,
                        typed: String::new(),
                    }));
                }
                KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    typed.push(ch);
                    self.set_overlay(Overlay::Confirm(Confirm::Typed {
                        pending,
                        expected,
                        typed,
                    }));
                }
                _ => {
                    self.set_overlay(Overlay::Confirm(Confirm::Typed {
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
        // Walk the cancelled ops *directly*: a queued commit still owns its
        // draft, and a queued delete still owns its pending undo token. No
        // synthetic outcome is produced for the running job — it keeps going.
        let ops = self.jobs.cancel_pending_ops();
        let cancelled = ops.len();
        let mut labels = std::collections::HashSet::new();
        let mut draft = None;
        for op in &ops {
            labels.insert(op.label());
            if matches!(op, Op::Commit { .. }) && draft.is_none() {
                draft = self.retry_composer.take();
            }
        }
        if let Some(draft) = draft {
            self.set_overlay(Overlay::Composer(draft));
        }
        self.pending_undo_branch
            .retain(|label, _| !labels.contains(label));
        self.pending_undo_stash
            .retain(|label, _| !labels.contains(label));
        // Notice last: cleanup above must not be mistaken for a user message.
        self.notice = Some(if cancelled == 0 {
            "no queued writes to cancel".to_owned()
        } else {
            format!("cancelled {cancelled} queued write{}", plural(cancelled))
        });
    }

    fn run_pending(&mut self, pending: Pending) {
        match pending {
            Pending::Discard {
                tracked,
                untracked,
                staged,
            } => {
                // Nothing is removed unless a full undo copy exists. `capture_undo`
                // drops the old slot first so a failure can never leave a stale
                // snapshot that a later `u` would apply to the wrong files.
                match self.capture_undo(&tracked, &untracked, &staged) {
                    Ok(undo) => {
                        self.undo_discard = Some(undo);
                        self.submit(Op::Discard {
                            tracked,
                            untracked,
                            staged,
                        });
                    }
                    Err(()) => {
                        self.notice =
                            Some("cannot make an undo copy; nothing was removed".to_owned());
                    }
                }
            }
            Pending::DeleteFiles { tracked, untracked } => {
                let mut paths = tracked;
                paths.extend(untracked);
                self.submit(Op::DeleteFiles(paths));
            }
            Pending::DiscardPatch { path, patch } => {
                self.end_line_selection();
                // A line discard is as undoable as a whole-file one. The patch
                // cannot be replayed forward: it was built with the unselected
                // changes kept on the far side, so `git apply` has nothing to
                // match after they are already in the file. The file bytes are
                // the exact inverse, so snapshot them instead.
                match self.capture_file_undo(&path) {
                    Ok(undo) => {
                        self.undo_discard = Some(undo);
                        self.submit(Op::ApplyWorktree {
                            patch,
                            reverse: true,
                        });
                    }
                    Err(()) => {
                        self.notice =
                            Some("cannot make an undo copy; nothing was removed".to_owned());
                    }
                }
            }
            Pending::UndoCommit => self.submit(Op::UndoCommit),
            Pending::Reset { mode, rev } => self.submit(Op::Reset { mode, rev }),
            Pending::CheckoutCommit(oid) => self.submit(Op::CheckoutDetached(oid)),
            Pending::CherryPick(oid) => self.submit(Op::CherryPick(oid)),
            Pending::Revert(oid) => self.submit(Op::Revert(oid)),
            Pending::DeleteBranch { name, force } => {
                // Capture before the branch is gone: after `d` the name points
                // at nothing, and the oid is the only handle on the commits.
                // Install it only when the delete succeeds — see `after_jobs`.
                let op = Op::DeleteBranch {
                    name: name.clone(),
                    force,
                };
                if let Ok(oid) = self.repo.resolve_full_rev(&name) {
                    self.pending_undo_branch.insert(op.label(), (name, oid));
                }
                self.submit(op);
            }
            Pending::DeleteTag(name) => self.submit(Op::DeleteTag(name)),
            Pending::RemoveRemote(name) => self.submit(Op::RemoveRemote(name)),
            Pending::DropStash(reference) => {
                let subject = self
                    .stash
                    .entries
                    .iter()
                    .find(|entry| entry.reference == reference)
                    .map(|entry| entry.subject.clone())
                    .unwrap_or_default();
                let op = Op::StashDrop(reference.clone());
                if let Ok(oid) = self.repo.resolve_full_rev(&reference) {
                    self.pending_undo_stash.insert(
                        op.label(),
                        UndoStash {
                            reference: reference.clone(),
                            oid,
                            subject,
                        },
                    );
                }
                self.submit(op);
            }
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

    /// The Commit split-button's three choices, in menu order.
    pub const COMMIT_MENU_ITEMS: [&'static str; 3] = ["Commit", "Amend", "Commit and Push"];

    /// Open the Commit split-button menu (chevron click, or `C` in the
    /// changes list).
    pub fn open_commit_menu(&mut self) {
        self.set_overlay(Overlay::CommitMenu { selected: 0 });
    }

    fn handle_commit_menu_key(&mut self, key: KeyEvent) -> bool {
        let Some(Overlay::CommitMenu { selected }) = self.overlay.take() else {
            return false;
        };
        let last = Self::COMMIT_MENU_ITEMS.len() - 1;
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => {
                let selected = (selected + 1).min(last);
                self.set_overlay(Overlay::CommitMenu { selected });
            }
            KeyCode::Char('k') | KeyCode::Up => {
                let selected = selected.saturating_sub(1);
                self.set_overlay(Overlay::CommitMenu { selected });
            }
            KeyCode::Enter => self.run_commit_menu_item(selected),
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('C') => {}
            _ => self.set_overlay(Overlay::CommitMenu { selected }),
        }
        true
    }

    fn run_commit_menu_item(&mut self, selected: usize) {
        self.overlay = None;
        match selected {
            1 => self.open_composer(true),
            2 => {
                self.push_after_commit = true;
                self.open_composer(false);
                if !matches!(self.overlay, Some(Overlay::Composer(_))) {
                    // Nothing staged: the composer refused, so the push
                    // promise must not outlive the attempt.
                    self.push_after_commit = false;
                }
            }
            _ => self.open_composer(false),
        }
    }

    pub fn open_composer(&mut self, amend: bool) {
        self.notice = None;
        if amend {
            match self.repo.last_commit_message() {
                Ok(message) => {
                    let composer = Composer::from_message(&message, true);
                    self.set_overlay(Overlay::Composer(composer));
                }
                Err(err) => self.notice = Some(format!("could not read the last message: {err}")),
            }
            return;
        }
        if self.counts.staged == 0 {
            self.notice = Some("nothing staged — stage a change first".to_owned());
            return;
        }
        self.set_overlay(Overlay::Composer(Composer::new()));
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
        self.set_overlay(Overlay::Confirm(Confirm::YesNo {
            hint: "undo the last commit (keeps it staged)? y yes · n no".to_owned(),
            pending,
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

    /// Row range → the hunk line indexes it covers, coalesced into ranges.
    ///
    /// The two lines of a split row are rarely neighbours inside the hunk (see
    /// [`HunkSelection::lines`]), so one `min..max` per hunk would take the
    /// lines in between as well.
    fn selections_between(diff: &DiffState, from: usize, to: usize) -> Vec<HunkSelection> {
        let (start, end) = if from <= to { (from, to) } else { (to, from) };
        let mut hunks: Vec<(usize, BTreeSet<usize>)> = Vec::new();
        for row in diff.model.rows.iter().take(end + 1).skip(start) {
            let DiffRow::Line { left, right } = row else {
                continue;
            };
            for side in [left, right].into_iter().flatten() {
                if side.kind == LineKind::NoNewline {
                    continue;
                }
                let (hunk, line) = side.source;
                match hunks.iter_mut().find(|(index, _)| *index == hunk) {
                    Some(entry) => {
                        entry.1.insert(line);
                    }
                    None => hunks.push((hunk, BTreeSet::from([line]))),
                }
            }
        }
        hunks
            .into_iter()
            .map(|(hunk, lines)| HunkSelection {
                hunk,
                lines: Some(coalesce(&lines)),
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

    /// End a line selection: the rows it covered are about to move or vanish, so
    /// the anchor goes and the cursor lands on the top row that was picked
    /// instead of drifting down over rows nobody touched.
    fn end_line_selection(&mut self) {
        let Some(diff) = self.diff.as_mut() else {
            return;
        };
        let top = diff
            .visual
            .take()
            .map_or(diff.row, |anchor| anchor.min(diff.row));
        diff.row = top;
        diff.offset = diff.offset.min(top);
    }

    fn apply_selections(&mut self, selections: &[HunkSelection]) {
        let Some(diff) = self.diff.as_ref() else {
            return;
        };
        // Reversing a `new file` patch is a deletion, and git refuses a deletion
        // that would leave content behind, so a partial unstage of a new file is
        // not expressible at all. The whole entry goes back instead.
        if diff.staged && diff.patch.change == Some(Change::Added) {
            let path = diff
                .patch
                .new_path
                .clone()
                .or_else(|| diff.patch.old_path.clone());
            let Some(path) = path else {
                self.notice = Some("this file has no path".to_owned());
                return;
            };
            self.end_line_selection();
            self.notice = Some(format!("{path} is new, so the whole file was unstaged"));
            self.submit(Op::Unstage(vec![path]));
            return;
        }
        let built = if diff.staged {
            crate::diff::patch::build_reverse(&diff.patch, selections)
        } else {
            crate::diff::patch::build(&diff.patch, selections)
        };
        let patch_text = match built {
            Ok(text) => text,
            Err(err) => {
                self.notice = Some(err.to_string());
                return;
            }
        };
        let reverse = diff.staged;
        let label = if reverse { "unstage" } else { "stage" };
        self.end_line_selection();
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
        let path = diff.path.clone();
        let patch_text = match crate::diff::patch::build_reverse(&diff.patch, &selections) {
            Ok(text) => text,
            Err(err) => {
                self.notice = Some(err.to_string());
                return;
            }
        };
        let pending = Pending::DiscardPatch {
            path,
            patch: patch_text,
        };
        self.set_overlay(Overlay::Confirm(self.confirm_for(pending)));
    }

    fn move_selection(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let candidates: Vec<usize> = (0..self.rows.len())
            .filter(|row| !matches!(self.rows[*row], Row::Header { .. }))
            .collect();
        if candidates.is_empty() {
            return;
        }
        let current = candidates
            .iter()
            .position(|row| *row == self.selected)
            .unwrap_or(0);
        let next = (current as isize + delta).clamp(0, candidates.len() as isize - 1) as usize;
        let row = candidates[next];
        if row == self.selected {
            return;
        }
        self.selected = row;
        self.keep_cursor_visible();
        self.queue_preview();
    }

    /// Move the cursor to the first entry of the next (or previous) group.
    fn jump_group(&mut self, forward: bool) {
        let groups = [
            Group::Staged,
            Group::Changes,
            Group::Conflicts,
            Group::Untracked,
        ];
        // In stacked workbench a row value can appear in both panes, so the
        // group must come from the selected *index*, not from searching for an
        // equal row (that always found the first copy — usually Staged).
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
        if let Some(index) = self.rows.iter().enumerate().find_map(|(index, row)| {
            (!matches!(row, Row::Header { .. }) && self.group_at(index) == Some(group))
                .then_some(index)
        }) {
            self.selected = index;
            self.keep_cursor_visible();
            self.queue_preview();
        }
    }

    fn has_entries(&self, group: Group) -> bool {
        (0..self.rows.len()).any(|index| self.group_at(index) == Some(group))
    }

    fn select_edge(&mut self, last: bool) {
        let candidates: Vec<usize> = (0..self.rows.len())
            .filter(|row| !matches!(self.rows[*row], Row::Header { .. }))
            .collect();
        let index = if last {
            candidates.last().copied()
        } else {
            candidates.first().copied()
        };
        if let Some(index) = index {
            if index == self.selected {
                return;
            }
            self.selected = index;
            self.keep_cursor_visible();
            self.queue_preview();
        }
    }

    // ---- places --------------------------------------------------------

    /// Switch places. `Changes` refreshes the worktree on the way back, because
    /// a checkout or reset done from the history pane rewrites it.
    pub fn enter_place(&mut self, place: Place) {
        self.pending_g = false;
        self.pending_bracket = None;
        self.place = place;
        match place {
            Place::History | Place::Graph => {
                self.overlay = None;
                self.focus = Focus::Worktree;
                self.history.layout = self.diff_layout;
                // Always re-read: a commit made in the worktree pane changes
                // what the log should show, and `reload` keeps the cursor on
                // the same commit when it is still in the list.
                self.spawn_history_reload();
            }
            Place::Branches => {
                self.overlay = None;
                // A pattern typed in a previous visit would narrow the list
                // before the user has seen it; the place starts whole.
                self.branches.set_filter(String::new());
                self.branches.clamp_offset_to(self.branches_height);
                self.spawn_branches_reload();
            }
            Place::Stash => {
                self.overlay = None;
                self.stash.set_filter(String::new());
                self.stash.clamp_offset_to(self.stash_height);
                self.spawn_stash_reload();
                let height = self.stash_height.max(self.screen_height);
                self.stash.load_visible_stats(&self.repo, height);
            }
            Place::Merge => {
                self.overlay = None;
                // Keep an already open resolver only while its file is still
                // unmerged: reopening it would throw away unsaved choices. A
                // resolved or stale file is replaced by the first conflict,
                // with any still-valid decisions replayed by `reopen_resolver`.
                let still_unmerged = self.resolver.as_ref().is_some_and(|resolver| {
                    !resolver.path.is_empty()
                        && self.snapshot.entries.iter().any(|entry| {
                            entry.kind == Kind::Unmerged && entry.path == resolver.path
                        })
                });
                if !still_unmerged {
                    let old = self.resolver.take();
                    match self.first_conflict() {
                        Some(path) => self.reopen_resolver(&path, old),
                        None => {
                            self.resolver = None;
                            self.notice = Some("no conflicted files".to_owned());
                        }
                    }
                }
            }
            Place::Changes => {
                self.history.close_inspector();
                self.stash.close_peek();
                if let Err(err) = self.refresh_quiet() {
                    self.notice = Some(crate::diagnostics::failure("refresh", &err, crate::diagnostics::REFRESH_HINT));
                }
            }
        }
    }

    /// Grow or shrink the sidebar by `delta` columns and persist it.
    fn adjust_sidebar(&mut self, delta: i16) {
        let screen = (self.screen_width.max(40)) as u16;
        let fallback = crate::ui::layout::default_sidebar_width(screen, self.diff.is_some());
        let current = self.config.sidebar_width.unwrap_or(fallback) as i16;
        let max = screen.saturating_sub(24).max(16) as i16;
        let next = (current + delta).clamp(16, max) as u16;
        self.stored.sidebar_width = Some(next);
        self.config = self.flags.apply(self.stored);
        self.save_settings();
    }

    /// Set the sidebar width directly (divider drag), saving on release.
    fn set_sidebar_width(&mut self, column: u16) {
        let screen = self.screen_width.max(40) as u16;
        let max = screen.saturating_sub(24).max(16);
        let next = column.clamp(16, max);
        self.stored.sidebar_width = Some(next);
        self.config = self.flags.apply(self.stored);
    }

    /// Switch the diff pane and every open patch between split and inline.
    pub fn set_diff_layout(&mut self, layout: DiffLayout) {
        self.diff_layout = layout;
        self.config.diff_layout = layout;
        self.history.layout = layout;
        if let Some(diff) = &mut self.diff {
            diff.relayout(layout);
        }
        if let Some(inspector) = &mut self.history.inspector
            && let Some(patch) = &mut inspector.patch
        {
            patch.relayout(layout);
        }
        if let Some(peek) = &mut self.stash.peek
            && let Some(patch) = &mut peek.patch
        {
            patch.relayout(layout);
        }
    }

    /// Select and open the first worktree entry, if there is one.
    pub fn select_first_entry(&mut self) {
        if let Some(row) = self
            .rows
            .iter()
            .position(|row| matches!(row, Row::Entry { .. }))
        {
            self.selected = row;
            self.open_selected();
        }
    }

    /// Rebuild the cached syntax colours of every open patch for the current
    /// theme and syntax setting. Cheap when nothing changed: each `DiffState`
    /// compares the palette first.
    pub fn restyle_diffs(&mut self) {
        let enabled = !self.no_syntax;
        let palette = self.theme.syntax_palette;
        if let Some(diff) = &mut self.diff {
            diff.apply_style(enabled, palette);
        }
        if let Some(inspector) = &mut self.history.inspector
            && let Some(patch) = &mut inspector.patch
        {
            patch.apply_style(enabled, palette);
        }
        if let Some(peek) = &mut self.stash.peek
            && let Some(patch) = &mut peek.patch
        {
            patch.apply_style(enabled, palette);
        }
    }

    /// Re-read whichever place is on screen after something changed the
    /// repository. Cheap: each place reads only what it shows.
    fn reload_places(&mut self) {
        self.external_notice = None;
        if let Err(err) = self.refresh_quiet() {
            self.notice = Some(crate::diagnostics::failure("refresh", &err, crate::diagnostics::REFRESH_HINT));
        }
        // Only the visible place is reloaded after a write: the other places
        // reload on `enter_place`, so paying for history/branches/stash git
        // processes after every stage or commit is wasted on large repos.
        match self.place {
            Place::History | Place::Graph => self.spawn_history_reload(),
            Place::Branches => self.spawn_branches_reload(),
            Place::Stash => {
                self.spawn_stash_reload();
                if self.stash.peek.is_none() {
                    let height = self.stash_height.max(self.screen_height);
                    self.stash.load_visible_stats(&self.repo, height);
                }
            }
            Place::Changes | Place::Merge => {}
        }
        // A finished continue/abort leaves the resolver stale: reload the file
        // that is open, and drop it when it is no longer conflicted at all.
        // `reopen_resolver` is the single place that both checks the file is
        // still unmerged and replays unchanged decisions, shared with entering
        // the Merge place.
        if let Some(old) = self.resolver.take() {
            let path = old.path.clone();
            self.reopen_resolver(&path, Some(old));
        }
    }

    /// Reopen the resolver at `path` and replay decisions from `old` only onto
    /// blocks that are provably the same conflict. A file that is no longer
    /// unmerged leaves the resolver closed. Shared by `reload_places` and
    /// `enter_place(Merge)` so the two cannot drift apart.
    fn reopen_resolver(&mut self, path: &str, old: Option<Resolver>) {
        let still_unmerged = self
            .snapshot
            .entries
            .iter()
            .any(|entry| entry.kind == Kind::Unmerged && entry.path == path);
        if !still_unmerged {
            self.resolver = None;
            return;
        }
        self.open_resolver(path);
        let (Some(old), Some(resolver)) = (old, self.resolver.as_mut()) else {
            return;
        };
        for (index, choice, identity) in old.decisions() {
            if identity.matches(resolver, index) {
                resolver.file.choose(index, choice);
            }
        }
        resolver.selected = old.selected.min(resolver.conflicts().saturating_sub(1));
        resolver.saved = old.saved;
    }

    // ---- branches, remotes, tags ---------------------------------------

    fn handle_branches_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        let height = self.branches_height;
        let half = (height / 2).max(1) as isize;
        match key.code {
            KeyCode::Char('q') => self.request_quit(),
            KeyCode::Esc => {
                // A narrowed list goes back to full before the place is left:
                // the same order `/` and `esc` have in the patch.
                if self.branches.filtering_list() {
                    self.branches.set_filter(String::new());
                    self.branches.clamp_offset_to(self.branches_height);
                } else {
                    self.enter_place(Place::Changes);
                }
            }
            KeyCode::Char('/') => self.start_filter(),
            // `u` puts back whatever the last delete took, in every place that
            // deletes — the same key as the undo in the changes list.
            KeyCode::Char('u') if !ctrl => self.restore_branch(),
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
            KeyCode::Char('J') => self.branches.move_selection(half, height),
            KeyCode::Char('K') => self.branches.move_selection(-half, height),
            KeyCode::Char('f') if ctrl => self.branches.page_selection(1, height),
            KeyCode::Char('b') if ctrl => self.branches.page_selection(-1, height),
            KeyCode::Home => self.branches.select_edge(false, height),
            KeyCode::Char('G') | KeyCode::End => self.branches.select_edge(true, height),
            KeyCode::Char('r') => self.spawn_branches_reload(),
            KeyCode::Char('f') => self.start_sync(SyncRequest::new(sync::Kind::Fetch)),
            KeyCode::Char('p') => match self.branches.section {
                Section::Tags => {
                    let Some(tag) = self.branches.selected_tag().map(|t| t.name.clone()) else {
                        return true;
                    };
                    let Some(remote) = self.branches.default_remote().map(str::to_owned) else {
                        self.notice = Some("no remote configured".to_owned());
                        return true;
                    };
                    self.submit(Op::PushTag { remote, tag });
                }
                _ => self.push_current(),
            },
            KeyCode::Char('P') => match self.branches.section {
                Section::Remotes => {
                    let mut request = SyncRequest::new(sync::Kind::Fetch);
                    request.prune = true;
                    self.start_sync(request);
                }
                _ => self.push_current_force(),
            },
            KeyCode::Char('l') => self.start_sync(SyncRequest::new(sync::Kind::Pull)),
            KeyCode::Char('n') => self.new_ref_prompt(),
            KeyCode::Char('R') => match self.branches.section {
                Section::Local => self.start_prompt(PromptKind::RenameBranch {
                    from: self.branches.selected_name().unwrap_or_default().to_owned(),
                }),
                Section::Remotes => {
                    if let Some(remote) = self.branches.selected_remote() {
                        if remote.is_head {
                            self.notice = Some(
                                "that is a symbolic ref, not a remote you can rename".to_owned(),
                            );
                        } else {
                            self.start_prompt(PromptKind::RenameRemote {
                                from: remote.remote.clone(),
                            });
                        }
                    }
                }
                Section::Tags => {
                    self.notice =
                        Some("tags cannot be renamed — delete it and make a new one".to_owned());
                }
            },
            KeyCode::Char('d') => self.delete_selected_ref(),
            // `U` is the second action of a section: upstream for a branch,
            // the url for a remote. `u` below is the undo, everywhere.
            KeyCode::Char('U') => match self.branches.section {
                Section::Local => self.start_prompt(PromptKind::Upstream {
                    branch: self.branches.selected_name().unwrap_or_default().to_owned(),
                }),
                Section::Remotes => {
                    if let Some(name) = self.branches.selected_remote().map(|r| r.name.clone()) {
                        self.start_prompt(PromptKind::RemoteUrl { name, push: false });
                    }
                }
                Section::Tags => {}
            },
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
                track: None,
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
                self.ask(pending);
            }
            Section::Remotes => {
                let Some(remote) = self.branches.selected_remote() else {
                    return;
                };
                if remote.is_head {
                    self.notice = Some("that is a symbolic ref, not a remote".to_owned());
                    return;
                }
                // `d` on a remote removes the remote itself (and its tracking
                // branches with it). Deleting one tracking branch is a job for
                // `fetch --prune`, which this list cannot express per row.
                let pending = Pending::RemoveRemote(remote.remote.clone());
                self.ask(pending);
            }
            Section::Tags => {
                let Some(tag) = self.branches.selected_tag() else {
                    return;
                };
                let pending = Pending::DeleteTag(tag.name.clone());
                self.ask(pending);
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
                if self.synchronous {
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
                } else {
                    let repo = self.repo.clone();
                    let tx = self.read_tx.clone();
                    let target = name.clone();
                    self.pending_reads += 1;
                    std::thread::spawn(move || {
                        let result = repo
                            .blockers_for_checkout(&target)
                            .map_err(|err| err.to_string());
                        let _ = tx.send(ReadDone::CheckoutBlockers { name, result });
                    });
                }
            }
            Section::Remotes => {
                let Some(remote) = self.branches.selected_remote() else {
                    return;
                };
                if remote.is_head {
                    return;
                }
                // `origin/feature` → a local branch `feature` that tracks it,
                // the same gesture VS Code offers for a remote branch.
                self.start_prompt(PromptKind::Branch {
                    at: remote.name.clone(),
                    track: Some(remote.name.clone()),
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
        self.ask(Pending::Merge(rev));
    }

    fn rebase_onto_selected(&mut self) {
        let Some(rev) = self.branches.selected_name().map(str::to_owned) else {
            return;
        };
        self.ask(Pending::Rebase(rev));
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
            KeyCode::Esc => {
                if self.stash.filtering_list() {
                    self.stash.set_filter(String::new());
                    self.stash.clamp_offset_to(self.stash_height);
                } else {
                    self.enter_place(Place::Changes);
                }
            }
            KeyCode::Char('/') => self.start_filter(),
            KeyCode::Char('u') if !ctrl => self.restore_stash(),
            KeyCode::Char('j') | KeyCode::Down => self.stash.move_selection(1, height),
            KeyCode::Char('k') | KeyCode::Up => self.stash.move_selection(-1, height),
            KeyCode::Char('d') if ctrl => self.stash.move_selection(half, height),
            KeyCode::Char('u') if ctrl => self.stash.move_selection(-half, height),
            KeyCode::Char('J') => self.stash.move_selection(half, height),
            KeyCode::Char('K') => self.stash.move_selection(-half, height),
            KeyCode::Char('f') if ctrl => self.stash.page_selection(1, height),
            KeyCode::Char('b') if ctrl => self.stash.page_selection(-1, height),
            KeyCode::Home => {
                self.stash.selected = 0;
                self.stash.ensure_visible(height);
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.stash.selected = self.stash.len().saturating_sub(1);
                self.stash.ensure_visible(height);
            }
            KeyCode::Char('r') => self.spawn_stash_reload(),
            KeyCode::Char('s') => self.set_overlay(Overlay::Scope(ScopeMenu {
                scope: self.stash.scope,
            })),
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
                    self.ask(pending);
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
            KeyCode::Char('f') if ctrl => {
                self.stash
                    .peek_move(height as isize, height, self.diff_layout)
            }
            KeyCode::Char('b') if ctrl => {
                self.stash
                    .peek_move(-(height as isize), height, self.diff_layout)
            }
            KeyCode::Char('J') => {
                let half = (height as isize / 2).max(1);
                self.stash.peek_move(half, height, self.diff_layout);
            }
            KeyCode::Char('K') => {
                let half = (height as isize / 2).max(1);
                self.stash.peek_move(-half, height, self.diff_layout);
            }
            KeyCode::Char('|') => {
                self.diff_layout = self.diff_layout.next();
                self.stash.open_selected_file(self.diff_layout);
            }
            KeyCode::Char('f') => self.toggle_diff_fold(),
            KeyCode::Char('T') => self.toggle_diff_wrap(),
            KeyCode::Home => {
                self.stash.peek_edge(false, height, self.diff_layout);
            }
            // Sideways, the same keys as in the worktree patch.
            KeyCode::Char('>') | KeyCode::Char('l') | KeyCode::Right => self.diff_scroll(8),
            KeyCode::Char('<') => self.diff_scroll(-8),
            KeyCode::Char('H') => self.diff_scroll(-(self.page_width() as isize / 2)),
            KeyCode::Char('L') => self.diff_scroll(self.page_width() as isize / 2),
            KeyCode::Char('0') => self.diff_scroll_start(),
            KeyCode::Char('G') | KeyCode::End => {
                self.stash.peek_edge(true, height, self.diff_layout);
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
                self.set_overlay(Overlay::Scope(menu));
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
                self.set_overlay(Overlay::Scope(menu));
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
        // `c` must work with no resolver open too: once every conflict is
        // staged the resolver is closed, but the merge is still in progress.
        // Handle it before the destructure below, which otherwise returns early.
        if key.code == KeyCode::Char('c') {
            self.request_continue();
            return true;
        }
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
            KeyCode::Char('q') => {
                self.overlay = None;
                self.request_quit();
            }
            KeyCode::Esc => {
                // Esc walks back one level: it leaves the resolver (keeping
                // its unsaved choices until the user comes back) without
                // quitting the app.
                self.overlay = None;
                self.enter_place(Place::Changes);
            }
            KeyCode::Char('j') | KeyCode::Down => resolver.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => resolver.move_selection(-1),
            KeyCode::Home => {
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
                Err(err) => self.notice = Some(crate::diagnostics::action_failed("save", &err)),
            },
            KeyCode::Char('m') => {
                // Refuse before touching the file: saving with markers still
                // in it would stage a broken resolution. The resolver stays
                // open so the user can pick the remaining sides.
                let unresolved = resolver.unresolved();
                if unresolved > 0 {
                    self.notice = Some(Self::unresolved_continue_notice(unresolved));
                } else {
                    let path = resolver.path.clone();
                    match resolver.save(&self.repo) {
                        Ok(()) => {
                            self.notice = Some(format!("saved and staged {path}"));
                            // Staging clears the unmerged index entries, which is
                            // what makes the file count as resolved downstream.
                            // Defer closing the resolver until the stage lands:
                            // in headless replay `submit` runs inline and the
                            // outcome is delivered to `after_jobs` immediately.
                            // Arm the latch before submitting: in frame replay
                            // the outcome is delivered inline by `submit`.
                            let id = self.jobs.peek_next_id();
                            self.pending_resolver_stage = Some(id);
                            if self.synchronous {
                                let outcomes = self.jobs.run_blocking(Op::Stage(vec![path]));
                                self.after_jobs(outcomes);
                            } else {
                                self.jobs.submit(Op::Stage(vec![path]));
                            }
                        }
                        Err(err) => self.notice = Some(crate::diagnostics::action_failed("save", &err)),
                    }
                }
            }
            KeyCode::Char('a') => self.request_abort(),
            KeyCode::Char('e') => {
                let path = resolver.path.clone();
                self.open_path_in_editor(&path, None);
            }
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
                self.notice = Some("every conflict is resolved".to_owned());
            }
        }
    }

    /// One wording for refusing to continue with markers still in the tree.
    /// Both `m` and `c` use it so the reason cannot drift between the two.
    fn unresolved_continue_notice(count: usize) -> String {
        format!(
            "{count} conflict{} still unresolved — resolve them, then s to save and m to stage",
            plural(count)
        )
    }

    fn request_continue(&mut self) {
        // A resolver with markers left refuses; one that is fully decided, or
        // no resolver at all while an operation is in flight, continues. With
        // no resolver and no operation there is nothing to continue.
        if let Some(resolver) = self.resolver.as_ref() {
            if resolver.unresolved() > 0 {
                self.notice = Some(Self::unresolved_continue_notice(resolver.unresolved()));
                return;
            }
        } else if self.repo.operation().is_none() {
            self.notice = Some("no operation to continue".to_owned());
            return;
        }
        self.submit(Op::Continue);
    }

    fn request_abort(&mut self) {
        self.set_overlay(Overlay::Confirm(Confirm::YesNo {
            pending: Pending::Abort,
            hint: "abort the operation — the work in it is lost? y yes · n no".to_owned(),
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
                            self.auth = None;
                            self.notice = Some(err);
                        }
                    }
                },
                SyncEvent::Cancelled => self.notice = Some("cancelled".to_owned()),
            }
        }
        self.reload_places();
    }

    /// Desktop toolbar entry points for the three sync actions.
    pub fn sync_fetch(&mut self) {
        self.start_sync(SyncRequest::new(sync::Kind::Fetch));
    }

    pub fn sync_pull(&mut self) {
        self.start_sync(SyncRequest::new(sync::Kind::Pull));
    }

    pub fn sync_push(&mut self) {
        self.push_current();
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
        // A branch with no upstream is being published for the first time:
        // set it up so later pushes and ahead/behind counts have a target.
        request.set_upstream = self.snapshot.upstream.is_none();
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
        self.ask(pending);
    }

    /// Run the failed request on the real terminal: the app leaves the alternate
    /// screen, git owns the tty and can ask for a password or a host-key
    /// confirmation, and the UI comes back with the result.
    pub fn take_passthrough(&mut self) -> Option<SyncRequest> {
        if !self.passthrough_requested {
            return None;
        }
        self.passthrough_requested = false;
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
        let Some(path) = self.selected_path().map(str::to_owned) else {
            self.notice = Some("nothing to open".to_owned());
            return;
        };
        let line = self
            .diff
            .as_ref()
            .filter(|diff| diff.path == path)
            .and_then(|diff| diff.cursor_line());
        self.open_path_in_editor(&path, line);
    }

    /// Hand one repository path to `$EDITOR`. Shared by the worktree list, the
    /// diff pane and the conflict resolver: all three hand the terminal over the
    /// same way, so the suspend/resume path must not be copied.
    fn open_path_in_editor(&mut self, path: &str, line: Option<u32>) {
        let editor = editor::editor();
        // Repository paths are workdir-relative, but the editor is spawned in
        // this process's cwd: hand it the absolute path so it opens the file
        // even when git-diff was pointed at a repository elsewhere.
        let full = self.repo.path(path);
        let full = full.to_string_lossy().into_owned();
        let argv = editor::argv(&editor, &full, line);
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

    /// Ask once. The actions that cannot be taken back ask for a name instead
    /// of a letter; `confirm_for` decides which.
    fn ask(&mut self, pending: Pending) {
        self.set_overlay(Overlay::Confirm(self.confirm_for(pending)));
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
            KeyCode::Char('J') => self.history.move_selection(half, height),
            KeyCode::Char('K') => self.history.move_selection(-half, height),
            KeyCode::Char('f') if ctrl => self.history.page_selection(1, height),
            KeyCode::Char('b') if ctrl => self.history.page_selection(-1, height),
            KeyCode::Char('d') if ctrl => {
                self.history.move_selection(half, height);
                self.maybe_load_more();
            }
            KeyCode::Char('u') if ctrl => self.history.move_selection(-half, height),
            KeyCode::Home => self.history.select_edge(false, height),
            KeyCode::Char('G') | KeyCode::End => {
                self.history.select_edge(true, height);
                self.maybe_load_more();
            }
            KeyCode::Enter => {
                let layout = self.diff_layout;
                let history = &mut self.history;
                history.open_inspector(&self.repo, layout);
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
                    let layout = self.diff_layout;
                    let history = &mut self.history;
                    history.open_inspector(&self.repo, layout);
                    if history.inspector.is_some() {
                        self.focus = Focus::Inspector;
                    }
                }
            }
            KeyCode::Char('r') => self.spawn_history_reload(),
            KeyCode::Char('/') => self.start_prompt(PromptKind::Filter(FilterKind::Message)),
            KeyCode::Char('a') => self.start_prompt(PromptKind::Filter(FilterKind::Author)),
            KeyCode::Char('p') => self.start_prompt(PromptKind::Filter(FilterKind::Path)),
            KeyCode::Char('s') => self.start_prompt(PromptKind::Filter(FilterKind::Pickaxe)),
            KeyCode::Char('b') => {
                if let Some(oid) = self.history.selected_commit().map(|c| c.oid.clone()) {
                    self.start_prompt(PromptKind::Branch {
                        at: oid,
                        track: None,
                    });
                }
            }
            KeyCode::Char('t') => {
                if let Some(oid) = self.history.selected_commit().map(|c| c.oid.clone()) {
                    self.start_prompt(PromptKind::Tag { at: oid });
                }
            }
            KeyCode::Char('y') => self.copy_sha(),
            KeyCode::Char('w') => {
                let layout = self.diff_layout;
                let history = &mut self.history;
                history.open_inspector(&self.repo, layout);
                history.open_file(&self.repo, true);
                if history.inspector.is_some() {
                    self.focus = Focus::Inspector;
                }
            }
            KeyCode::Char('o') => {
                if let Some(oid) = self.history.selected_commit().map(|c| c.oid.clone()) {
                    let pending = Pending::CheckoutCommit(oid);
                    self.set_overlay(Overlay::Confirm(self.confirm_for(pending)));
                }
            }
            KeyCode::Char('c') => {
                if let Some(oid) = self.history.selected_commit().map(|c| c.oid.clone()) {
                    let pending = Pending::CherryPick(oid);
                    self.set_overlay(Overlay::Confirm(self.confirm_for(pending)));
                }
            }
            KeyCode::Char('v') => {
                if let Some(oid) = self.history.selected_commit().map(|c| c.oid.clone()) {
                    let pending = Pending::Revert(oid);
                    self.set_overlay(Overlay::Confirm(self.confirm_for(pending)));
                }
            }
            KeyCode::Char('x') => {
                if let Some(oid) = self.history.selected_commit().map(|c| c.oid.clone()) {
                    self.set_overlay(Overlay::Reset(ResetMenu { oid }));
                }
            }
            _ => return false,
        }
        true
    }

    /// Keys for the file column of an open commit inspector. The commit list is
    /// hidden while it is open, so `j`/`k` must move the files, not that list.
    fn handle_inspector_files_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        let height = self.history_height;
        match key.code {
            KeyCode::Char('q') => self.request_quit(),
            KeyCode::Esc => {
                self.history.close_inspector();
                self.focus = Focus::Worktree;
            }
            KeyCode::Tab
            | KeyCode::BackTab
            | KeyCode::Enter
            | KeyCode::Char('l')
            | KeyCode::Right => self.focus = Focus::Inspector,
            KeyCode::Char('j') | KeyCode::Down => {
                self.history.inspector_select(1, height);
                self.open_inspector_file(false);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.history.inspector_select(-1, height);
                self.open_inspector_file(false);
            }
            KeyCode::Home => {
                self.history.inspector_edge(false, height);
                self.open_inspector_file(false);
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.history.inspector_edge(true, height);
                self.open_inspector_file(false);
            }
            KeyCode::Char('J') => self.inspector_files_half(1),
            KeyCode::Char('K') => self.inspector_files_half(-1),
            KeyCode::Char('d') if ctrl => self.inspector_files_half(1),
            KeyCode::Char('u') if ctrl => self.inspector_files_half(-1),
            KeyCode::PageDown => {
                self.history.inspector_select(height as isize, height);
                self.open_inspector_file(false);
            }
            KeyCode::PageUp => {
                self.history.inspector_select(-(height as isize), height);
                self.open_inspector_file(false);
            }
            KeyCode::Char('f') if ctrl => {
                self.history.inspector_select(height as isize, height);
                self.open_inspector_file(false);
            }
            KeyCode::Char('b') if ctrl => {
                self.history.inspector_select(-(height as isize), height);
                self.open_inspector_file(false);
            }
            KeyCode::Char('w') => self.toggle_inspector_side(),
            KeyCode::Char('|') => {
                self.diff_layout = self.diff_layout.next();
                self.history.layout = self.diff_layout;
                self.open_inspector_file(false);
            }
            _ => return false,
        }
        true
    }

    fn inspector_files_half(&mut self, direction: isize) {
        let height = self.history_height;
        let step = ((height as isize / 2).max(1)) * direction;
        self.history.inspector_select(step, height);
        self.open_inspector_file(false);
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
            // The patch has the keys: j/k walk its lines exactly as they do in
            // Changes. `tab` reaches the file column to pick another file.
            KeyCode::Char('j') | KeyCode::Down => self.diff_move(1),
            KeyCode::Char('k') | KeyCode::Up => self.diff_move(-1),
            KeyCode::Home => self.diff_jump(0),
            KeyCode::Char('G') | KeyCode::End => {
                let last = self
                    .active_diff()
                    .map_or(0, |diff| diff.model.len().saturating_sub(1));
                self.diff_jump(last);
            }
            KeyCode::Char('J') => self.diff_half(1),
            KeyCode::Char('K') => self.diff_half(-1),
            KeyCode::Char('d') if ctrl => self.diff_half(1),
            KeyCode::Char('u') if ctrl => self.diff_half(-1),
            KeyCode::PageDown => self.diff_page(1),
            KeyCode::PageUp => self.diff_page(-1),
            KeyCode::Char('f') if ctrl => self.diff_page(1),
            KeyCode::Char('b') if ctrl => self.diff_page(-1),
            KeyCode::Char('f') => self.toggle_diff_fold(),
            KeyCode::Char('T') => self.toggle_diff_wrap(),
            KeyCode::Char('n') => self.diff_next(),
            KeyCode::Char('p') => self.diff_previous_hunk(),
            KeyCode::Char('w') => self.toggle_inspector_side(),
            KeyCode::Char('|') => {
                self.diff_layout = self.diff_layout.next();
                self.history.layout = self.diff_layout;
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
            // Sideways, the same keys as in the worktree patch.
            KeyCode::Char('>') | KeyCode::Char('l') | KeyCode::Right => self.diff_scroll(8),
            KeyCode::Char('<') => self.diff_scroll(-8),
            KeyCode::Char('H') => self.diff_scroll(-(self.page_width() as isize / 2)),
            KeyCode::Char('L') => self.diff_scroll(self.page_width() as isize / 2),
            KeyCode::Char('0') => self.diff_scroll_start(),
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
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(query) = patch.query.as_mut() {
                    query.clear();
                }
            }
            KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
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

    /// `H`/`W`: tell git to stop reporting changes to this file.
    /// `git blame` for the file under the cursor: the last person to touch each
    /// line, in file order.
    pub fn show_blame(&mut self) {
        let Some(entry) = self.selected_entry() else {
            self.notice = Some("the cursor is not on a file".to_owned());
            return;
        };
        if entry.kind == Kind::Untracked {
            self.notice = Some(format!(
                "{} is untracked — there is nothing to blame",
                entry.path
            ));
            return;
        }
        let path = entry.path.clone();
        if self.synchronous {
            match self.repo.blame(&path) {
                Ok(lines) if lines.is_empty() => {
                    self.notice = Some(format!("no blame for {path}"));
                }
                Ok(lines) => {
                    self.blame = Some(lines);
                    self.blame_path = path;
                    self.set_overlay(Overlay::Blame { offset: 0 });
                }
                Err(err) => self.notice = Some(crate::diagnostics::action_failed("blame", &err)),
            }
            return;
        }
        let repo = self.repo.clone();
        let tx = self.read_tx.clone();
        self.pending_reads += 1;
        std::thread::spawn(move || {
            let result = repo.blame(&path).map_err(|err| err.to_string());
            let _ = tx.send(ReadDone::Blame { path, result });
        });
    }

    fn handle_blame_key(&mut self, key: KeyEvent, offset: usize, height: usize) -> bool {
        let count = self.blame.as_ref().map_or(0, Vec::len);
        // The title takes one row in `draw_blame`; the rest are file lines.
        let visible = height.saturating_sub(1);
        let max = count.saturating_sub(visible);
        let offset = match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('B') => {
                self.overlay = None;
                return true;
            }
            KeyCode::Char('j') | KeyCode::Down => (offset + 1).min(max),
            KeyCode::Char('k') | KeyCode::Up => offset.saturating_sub(1),
            KeyCode::Char(' ') | KeyCode::PageDown => (offset + visible).min(max),
            KeyCode::PageUp => offset.saturating_sub(visible),
            KeyCode::Home => 0,
            KeyCode::Char('G') | KeyCode::End => max,
            _ => return false,
        };
        self.set_overlay(Overlay::Blame { offset });
        true
    }

    fn hide_selected(&mut self, skip: bool) {
        match self.selected_entry() {
            Some(entry) if entry.kind != Kind::Unmerged => {
                let path = entry.path.clone();
                self.submit(Op::SetHidden {
                    path,
                    skip,
                    on: true,
                });
                self.notice = Some(format!(
                    "{} hidden from status — F4 lists it",
                    if skip {
                        "skip-worktree"
                    } else {
                        "assume-unchanged"
                    }
                ));
            }
            Some(_) => self.notice = Some("an unmerged file cannot be hidden".to_owned()),
            None => self.notice = Some("the cursor is not on a file".to_owned()),
        }
    }

    fn open_hidden(&mut self) {
        match self.repo.hidden() {
            Ok(entries) => {
                let empty = entries.is_empty();
                self.hidden = Some(HiddenList {
                    entries,
                    selected: 0,
                });
                self.set_overlay(Overlay::Hidden { selected: 0 });
                if empty {
                    self.notice = Some("nothing is hidden".to_owned());
                }
            }
            Err(err) => self.notice = Some(format!("cannot list hidden files: {err}")),
        }
    }

    fn handle_hidden_key(&mut self, key: KeyEvent) -> bool {
        let Some(Overlay::Hidden { selected }) = self.overlay else {
            return false;
        };
        let Some(list) = &mut self.hidden else {
            self.overlay = None;
            return true;
        };
        let last = list.entries.len().saturating_sub(1);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::F(4) => self.overlay = None,
            KeyCode::Char('j') | KeyCode::Down => {
                list.selected = (selected + 1).min(last);
                let selected = list.selected;
                self.set_overlay(Overlay::Hidden { selected });
            }
            KeyCode::Char('k') | KeyCode::Up => {
                list.selected = selected.saturating_sub(1);
                let selected = list.selected;
                self.set_overlay(Overlay::Hidden { selected });
            }
            KeyCode::Char(' ') | KeyCode::Enter => {
                let Some(entry) = list.entries.get(selected).cloned() else {
                    return true;
                };
                list.entries.remove(selected);
                let next = selected.min(list.entries.len().saturating_sub(1));
                list.selected = next;
                self.set_overlay(Overlay::Hidden { selected: next });
                self.submit(Op::SetHidden {
                    path: entry.path,
                    skip: entry.skip,
                    on: false,
                });
            }
            _ => return false,
        }
        true
    }

    fn start_prompt(&mut self, kind: PromptKind) {
        let (title, hint) = match &kind {
            PromptKind::Filter(filter) => (filter.title(), filter.hint()),
            PromptKind::Branch { track, .. } => {
                if track.is_some() {
                    ("new branch from remote", "  tracks the remote branch")
                } else {
                    ("new branch", " at the selected commit")
                }
            }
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
            PromptKind::RenameFile { .. } => ("rename file", "  the new path, then enter"),
            PromptKind::IgnoreFile { .. } => (
                "add to .gitignore",
                "  one pattern (a path is a safe glob), enter appends",
            ),
        };
        // Renaming starts from the current name: editing it is the common case,
        // and retyping a long branch name is not.
        let value = match &kind {
            PromptKind::RenameBranch { from }
            | PromptKind::RenameRemote { from }
            | PromptKind::RenameFile { from } => from.clone(),
            PromptKind::IgnoreFile { path } => path.clone(),
            _ => String::new(),
        };
        self.notice = None;
        self.set_overlay(Overlay::Prompt(Prompt {
            kind,
            title,
            hint,
            value,
        }));
    }

    /// Mouse: the wheel scrolls what the keys would, a click picks the row it
    /// landed on, and a click on the row that is already picked opens it (the
    /// terminal's stand-in for a double click, without a second timer).
    pub fn handle_mouse(&mut self, mouse: crossterm::event::MouseEvent) -> bool {
        use crossterm::event::{MouseButton, MouseEventKind};
        if self.overlay.is_some() {
            let down = match mouse.kind {
                MouseEventKind::ScrollDown => Some(true),
                MouseEventKind::ScrollUp => Some(false),
                _ => None,
            };
            if let Some(down) = down {
                return self.overlay_wheel(down);
            }
            if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
                if matches!(self.overlay, Some(Overlay::CommitMenu { .. })) {
                    return self.click(mouse.column, mouse.row);
                }
                let now = std::time::Instant::now();
                let double = self.last_click.is_some_and(|(last_column, last_row, at)| {
                    last_column == mouse.column
                        && last_row == mouse.row
                        && now.duration_since(at) <= std::time::Duration::from_millis(450)
                });
                self.last_click = Some((mouse.column, mouse.row, now));
                return self.click_overlay(mouse.column, mouse.row, double);
            }
            return false;
        }
        match mouse.kind {
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let down = mouse.kind == MouseEventKind::ScrollDown;
                // Wheel over the place-tab strip switches places, like clicking
                // a tab or pressing its digit.
                if self
                    .hit_places
                    .first()
                    .is_some_and(|(area, _)| mouse.row == area.y)
                    && !self.hit_places.is_empty()
                {
                    let len = self.hit_places.len();
                    let current = self
                        .hit_places
                        .iter()
                        .position(|(_, place)| *place == self.place)
                        .unwrap_or(0);
                    let next = if down {
                        (current + 1) % len
                    } else {
                        (current + len - 1) % len
                    };
                    let place = self.hit_places[next].1;
                    self.enter_place(place);
                    return true;
                }
                // Ctrl + wheel is the mouse spelling of Ctrl+J/K: jump between
                // change blocks in a patch, or between sections in the list.
                if mouse.modifiers.contains(KeyModifiers::CONTROL) {
                    if self.place == Place::Changes && self.focus == Focus::Worktree {
                        self.jump_group(down);
                    } else if down {
                        self.diff_next();
                    } else {
                        self.diff_previous_hunk();
                    }
                    return true;
                }
                // Shift turns the wheel sideways, the way every editor does it.
                if mouse.modifiers.contains(KeyModifiers::SHIFT) && self.active_diff().is_some() {
                    self.diff_scroll(if down { 4 } else { -4 });
                    return true;
                }
                let step = if down { 3 } else { -3 };
                match self.place {
                    Place::Changes if self.focus == Focus::Diff && self.diff.is_some() => {
                        self.diff_move(step);
                        true
                    }
                    Place::Changes => {
                        self.move_selection(step);
                        true
                    }
                    Place::History | Place::Graph => {
                        if self.history.inspector.is_some() {
                            // The commit list is hidden behind the inspector;
                            // scrolling it would move a cursor nobody can see.
                            if self.focus == Focus::Inspector {
                                self.diff_move(step);
                            } else {
                                self.history.inspector_select(step, self.history_height);
                                self.open_inspector_file(false);
                            }
                        } else {
                            self.history.move_selection(step, self.history_height);
                            self.maybe_load_more();
                        }
                        true
                    }
                    // The wheel scrolls these lists exactly as j/k do. Without
                    // these arms the wheel was silently dead on two whole places.
                    Place::Branches => {
                        self.branches.move_selection(step, self.branches_height);
                        true
                    }
                    Place::Stash => {
                        if self.stash.peek.is_some() {
                            self.stash
                                .peek_move(step, self.stash_height, self.diff_layout);
                        } else {
                            self.stash.move_selection(step, self.stash_height);
                        }
                        true
                    }
                    Place::Merge => {
                        if let Some(resolver) = self.resolver.as_mut() {
                            resolver.move_selection(if down { 1 } else { -1 });
                            true
                        } else {
                            false
                        }
                    }
                }
            }
            // A sideways wheel (or a horizontal trackpad gesture, which
            // terminals deliver as the same event) scrolls the patch.
            MouseEventKind::ScrollRight | MouseEventKind::ScrollLeft => {
                let delta = if mouse.kind == MouseEventKind::ScrollRight {
                    4
                } else {
                    -4
                };
                if self.active_diff().is_some() {
                    self.diff_scroll(delta);
                    true
                } else {
                    false
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let now = std::time::Instant::now();
                let double = self.last_click.is_some_and(|(last_column, last_row, at)| {
                    last_column == mouse.column
                        && last_row == mouse.row
                        && now.duration_since(at) <= std::time::Duration::from_millis(450)
                });
                self.last_click = Some((mouse.column, mouse.row, now));
                let inside = |area: ratatui::layout::Rect| {
                    mouse.column >= area.x
                        && mouse.column < area.x + area.width
                        && mouse.row >= area.y
                        && mouse.row < area.y + area.height
                };
                let inside_list_row = self.hit_lists.iter().any(|hit| {
                    if !inside(hit.area) {
                        return false;
                    }
                    let line = mouse.row.saturating_sub(hit.area.y);
                    hit.rows
                        .iter()
                        .rev()
                        .find(|(offset, _)| *offset <= line)
                        .is_some_and(|(_, index)| {
                            matches!(self.rows.get(*index), Some(Row::Entry { .. }))
                        })
                });
                let on_control = inside_list_row
                    || self.mouse_hits.iter().any(|(area, _)| inside(*area))
                    || self.hit_copy.iter().any(|(area, _, _)| inside(*area))
                    || self.hit_places.iter().any(|(area, _)| inside(*area))
                    || self.hit_rows.iter().any(|(area, _, _)| inside(*area))
                    || self.hit_tabs.iter().any(|(area, _)| inside(*area))
                    || self.hit_tab_close.iter().any(|(area, _)| inside(*area))
                    || self
                        .hit_section_actions
                        .iter()
                        .any(|(area, _)| inside(*area))
                    || self.hit_settings.is_some_and(inside)
                    || self.hit_refresh.is_some_and(inside)
                    || self.hit_commit_menu.is_some_and(inside)
                    || self.hit_row_stage.is_some_and(inside)
                    || self.hit_row_discard.is_some_and(inside);
                if let Some((index, _)) = self.diff_mouse_target(mouse.column, mouse.row) {
                    self.diff_dragging = true;
                    self.diff_drag_anchor = Some(index);
                }
                if !on_control && self.try_start_sidebar_drag(mouse.column) {
                    return true;
                }
                self.click_inner(mouse.column, mouse.row, double)
            }
            MouseEventKind::Drag(MouseButton::Left) if self.diff_dragging => {
                if let Some((index, place)) = self.diff_mouse_target(mouse.column, mouse.row) {
                    let anchor = self.diff_drag_anchor.unwrap_or(index);
                    match place {
                        0 => {
                            if let Some(diff) = self.diff.as_mut() {
                                let last = diff.model.len().saturating_sub(1);
                                diff.row = index.min(last);
                                diff.visual = Some(anchor.min(last));
                            }
                        }
                        1 => {
                            if let Some(patch) = self
                                .history
                                .inspector
                                .as_mut()
                                .and_then(|inspector| inspector.patch.as_mut())
                            {
                                let last = patch.model.len().saturating_sub(1);
                                patch.row = index.min(last);
                                patch.visual = Some(anchor.min(last));
                            }
                        }
                        _ => {
                            if let Some(patch) = self
                                .stash
                                .peek
                                .as_mut()
                                .and_then(|peek| peek.patch.as_mut())
                            {
                                let last = patch.model.len().saturating_sub(1);
                                patch.row = index.min(last);
                                patch.visual = Some(anchor.min(last));
                            }
                        }
                    }
                }
                true
            }
            MouseEventKind::Up(MouseButton::Left) if self.diff_dragging => {
                self.diff_dragging = false;
                self.diff_drag_anchor = None;
                true
            }
            MouseEventKind::Drag(MouseButton::Left) if self.sidebar_dragging => {
                self.set_sidebar_width(mouse.column);
                true
            }
            MouseEventKind::Up(MouseButton::Left) if self.sidebar_dragging => {
                self.sidebar_dragging = false;
                self.save_settings();
                true
            }
            _ => false,
        }
    }

    /// The diff row and state (0 = Changes, 1 = inspector, 2 = stash peek)
    /// under a mouse coordinate, from the hit map recorded by the last draw.
    fn diff_mouse_target(&self, column: u16, row: u16) -> Option<(usize, u8)> {
        self.mouse_hits.iter().find_map(|(area, action)| {
            let inside = column >= area.x
                && column < area.x + area.width
                && row >= area.y
                && row < area.y + area.height;
            if !inside {
                return None;
            }
            match action {
                MouseAction::DiffRow(index) => Some((*index, 0)),
                MouseAction::InspectorDiffRow(index) => Some((*index, 1)),
                MouseAction::PeekDiffRow(index) => Some((*index, 2)),
                _ => None,
            }
        })
    }

    /// Wheel over an open overlay: scroll the pages, move the highlighted row
    /// in pickers and settings, or ignore it where there is nothing to scroll.
    fn overlay_wheel(&mut self, down: bool) -> bool {
        let step = if down { 3 } else { -3 };
        match &self.overlay {
            Some(Overlay::Help { offset }) => {
                let max = crate::ui::help::max_offset(self, self.screen_height as u16) as isize;
                let next = (*offset as isize + step).clamp(0, max) as usize;
                self.set_overlay(Overlay::Help { offset: next });
                true
            }
            Some(Overlay::Blame { offset }) => {
                let visible = self.screen_height.saturating_sub(1);
                let max = self
                    .blame
                    .as_ref()
                    .map_or(0, Vec::len)
                    .saturating_sub(visible);
                let next = (*offset as isize + step).clamp(0, max as isize) as usize;
                self.set_overlay(Overlay::Blame { offset: next });
                true
            }
            Some(Overlay::Settings { selected }) => {
                let visible =
                    crate::ui::settings::visible_indices(&self.settings_query, &self.config);
                let selected = *selected;
                let delta = if down { 1 } else { -1 };
                let next = visible
                    .iter()
                    .position(|index| *index == selected)
                    .and_then(|position| {
                        let next = position as isize + delta;
                        (next >= 0)
                            .then(|| visible.get(next as usize).copied())
                            .flatten()
                    })
                    .unwrap_or(selected);
                self.settings_row = next;
                self.set_overlay(Overlay::Settings { selected: next });
                true
            }
            Some(Overlay::Palette { query, selected }) => {
                let count = crate::ui::palette::count(query);
                let next = (*selected as isize + if down { 1 } else { -1 })
                    .clamp(0, count.saturating_sub(1) as isize) as usize;
                let query = query.clone();
                self.set_overlay(Overlay::Palette {
                    query,
                    selected: next,
                });
                true
            }
            Some(Overlay::Jump { query, selected }) => {
                let count = crate::ui::jump::filtered(self, query).len();
                let next = (*selected as isize + if down { 1 } else { -1 })
                    .clamp(0, count.saturating_sub(1) as isize) as usize;
                let query = query.clone();
                self.set_overlay(Overlay::Jump {
                    query,
                    selected: next,
                });
                true
            }
            Some(Overlay::Repos { selected }) => {
                let last = self.recent_repos.len().saturating_sub(1);
                let next = (*selected as isize + if down { 1 } else { -1 }).clamp(0, last as isize)
                    as usize;
                self.set_overlay(Overlay::Repos { selected: next });
                true
            }
            Some(Overlay::Hidden { selected }) => {
                let last = self
                    .hidden
                    .as_ref()
                    .map_or(0, |list| list.entries.len().saturating_sub(1));
                let next = (*selected as isize + if down { 1 } else { -1 }).clamp(0, last as isize)
                    as usize;
                if let Some(list) = self.hidden.as_mut() {
                    list.selected = next;
                }
                self.set_overlay(Overlay::Hidden { selected: next });
                true
            }
            _ => false,
        }
    }

    /// Whether an action belongs to the currently open overlay. The underlying
    /// screen is still painted (settings, docked composer, confirmations), so
    /// clicks may only reach controls that belong to the modal layer.
    fn mouse_action_allowed(&self, action: MouseAction) -> bool {
        match &self.overlay {
            Some(Overlay::Composer(_)) => matches!(
                action,
                MouseAction::ComposerField(_)
                    | MouseAction::ComposerSubmit
                    | MouseAction::ComposerCancel
                    | MouseAction::ComposerSignoff
                    | MouseAction::CommitButton
            ),
            Some(Overlay::Confirm(_)) => {
                matches!(action, MouseAction::ConfirmYes | MouseAction::ConfirmNo)
            }
            Some(Overlay::Prompt(_)) => matches!(
                action,
                MouseAction::ConfirmYes | MouseAction::ConfirmNo | MouseAction::CloseOverlay
            ),
            Some(Overlay::Settings { .. }) => matches!(
                action,
                MouseAction::SettingRow(_)
                    | MouseAction::SettingValue(_, _)
                    | MouseAction::StartOverlaySearch
                    | MouseAction::CloseOverlay
            ),
            Some(Overlay::Hidden { .. }) => matches!(
                action,
                MouseAction::OverlayRow(_)
                    | MouseAction::HiddenRow(_)
                    | MouseAction::HiddenToggle(_)
                    | MouseAction::CloseOverlay
            ),
            Some(Overlay::Palette { .. } | Overlay::Jump { .. } | Overlay::Repos { .. }) => {
                matches!(
                    action,
                    MouseAction::OverlayRow(_)
                        | MouseAction::OverlayActivate(_)
                        | MouseAction::CloseOverlay
                )
            }
            Some(Overlay::Reset(_)) => matches!(
                action,
                MouseAction::OverlayActivate(_) | MouseAction::CloseOverlay
            ),
            Some(Overlay::Scope(_)) => matches!(
                action,
                MouseAction::OverlayRow(_)
                    | MouseAction::OverlayActivate(_)
                    | MouseAction::CloseOverlay
            ),
            Some(Overlay::Help { .. }) => matches!(
                action,
                MouseAction::StartOverlaySearch | MouseAction::CloseOverlay
            ),
            Some(Overlay::Blame { .. } | Overlay::Jobs) => {
                matches!(action, MouseAction::CloseOverlay)
            }
            _ => false,
        }
    }

    fn click_overlay(&mut self, column: u16, row: u16, double: bool) -> bool {
        let action = self
            .mouse_hits
            .iter()
            .rev()
            .filter(|(_, action)| self.mouse_action_allowed(*action))
            .find(|(area, _)| {
                column >= area.x
                    && column < area.x + area.width
                    && row >= area.y
                    && row < area.y + area.height
            })
            .map(|(_, action)| *action);
        let Some(action) = action else {
            if matches!(
                self.overlay,
                Some(
                    Overlay::Help { .. }
                        | Overlay::Blame { .. }
                        | Overlay::Hidden { .. }
                        | Overlay::Jobs
                        | Overlay::Palette { .. }
                        | Overlay::Jump { .. }
                        | Overlay::Repos { .. }
                        | Overlay::Settings { .. }
                        | Overlay::Scope(_)
                        | Overlay::Reset(_)
                )
            ) {
                return self.perform_mouse(MouseAction::CloseOverlay, false);
            }
            return false;
        };
        self.perform_mouse(action, double)
    }

    /// Map a footer/mouse action to the key it mirrors, so keyboard and mouse
    /// stay one implementation.
    fn perform_place_action(&mut self, action: PlaceAction) {
        use PlaceAction::*;
        let key = match action {
            BranchCheckout | StashPeek | HistoryInspect => KeyCode::Enter,
            BranchNew | StashNew => KeyCode::Char('n'),
            BranchRename => KeyCode::Char('R'),
            BranchDelete | StashDrop => KeyCode::Char('d'),
            HistoryReset => KeyCode::Char('x'),
            BranchUndo => KeyCode::Char('u'),
            BranchUpstream | BranchRemoteUrl => KeyCode::Char('U'),
            BranchPush | StashPop | HistoryPath => KeyCode::Char('p'),
            BranchFetch => KeyCode::Char('f'),
            BranchPull => KeyCode::Char('l'),
            BranchPrune => KeyCode::Char('P'),
            StashApply => KeyCode::Char('a'),
            StashRefresh | GraphRefresh => KeyCode::Char('r'),
            HistoryAuthor => KeyCode::Char('a'),
            HistoryMessage => KeyCode::Char('/'),
            HistoryBranch => KeyCode::Char('b'),
            HistoryTag => KeyCode::Char('t'),
            HistoryCheckout => KeyCode::Char('o'),
            HistoryCherryPick => KeyCode::Char('c'),
            HistoryRevert => KeyCode::Char('v'),
            HistoryCopySha => KeyCode::Char('y'),
        };
        // Stash uses `s` for a new stash, shared with History's path filter.
        if matches!(action, StashNew) {
            self.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE));
            return;
        }
        self.handle_key(KeyEvent::new(key, KeyModifiers::NONE));
    }

    /// Execute one recorded mouse target. `double` upgrades row selection to
    /// activation for pickers and lists.
    fn perform_mouse(&mut self, action: MouseAction, double: bool) -> bool {
        match action {
            MouseAction::CloseOverlay => {
                match self.overlay.take() {
                    Some(Overlay::Confirm(_)) => self.notice = Some("cancelled".to_owned()),
                    Some(Overlay::Settings { .. }) => {
                        self.settings_query.clear();
                        self.settings_searching = false;
                    }
                    Some(Overlay::Help { .. }) => {
                        self.help_query.clear();
                        self.help_searching = false;
                    }
                    _ => {}
                }
                true
            }
            MouseAction::OverlayRow(index) => {
                match &self.overlay {
                    Some(Overlay::Palette { query, .. }) => {
                        let count = crate::ui::palette::count(query);
                        let index = index.min(count.saturating_sub(1));
                        let query = query.clone();
                        self.set_overlay(Overlay::Palette {
                            query,
                            selected: index,
                        });
                        if double {
                            return self.perform_mouse(MouseAction::OverlayActivate(index), true);
                        }
                    }
                    Some(Overlay::Jump { query, .. }) => {
                        let count = crate::ui::jump::filtered(self, query).len();
                        let index = index.min(count.saturating_sub(1));
                        let query = query.clone();
                        self.set_overlay(Overlay::Jump {
                            query,
                            selected: index,
                        });
                        if double {
                            return self.perform_mouse(MouseAction::OverlayActivate(index), true);
                        }
                    }
                    Some(Overlay::Repos { .. }) => {
                        let index = index.min(self.recent_repos.len().saturating_sub(1));
                        self.set_overlay(Overlay::Repos { selected: index });
                        if double {
                            return self.perform_mouse(MouseAction::OverlayActivate(index), true);
                        }
                    }
                    Some(Overlay::Hidden { .. }) => {
                        let last = self
                            .hidden
                            .as_ref()
                            .map_or(0, |list| list.entries.len().saturating_sub(1));
                        let index = index.min(last);
                        if let Some(list) = self.hidden.as_mut() {
                            list.selected = index;
                        }
                        self.set_overlay(Overlay::Hidden { selected: index });
                        if double {
                            return self.perform_mouse(MouseAction::HiddenToggle(index), true);
                        }
                    }
                    Some(Overlay::Settings { .. }) => {
                        if Setting::ALL.get(index).is_some() {
                            self.settings_row = index;
                            self.set_overlay(Overlay::Settings { selected: index });
                            if double {
                                self.cycle_setting(index, true);
                                self.set_overlay(Overlay::Settings { selected: index });
                                self.apply_settings();
                            }
                        }
                    }
                    Some(Overlay::Scope(_)) => {
                        let scope = match index {
                            0 => Scope::Staged,
                            1 => Scope::Tracked,
                            _ => Scope::Untracked,
                        };
                        self.set_overlay(Overlay::Scope(ScopeMenu { scope }));
                        if double {
                            return self.perform_mouse(MouseAction::OverlayActivate(index), true);
                        }
                    }
                    _ => {}
                }
                true
            }
            MouseAction::OverlayActivate(index) => {
                match &self.overlay {
                    Some(Overlay::Palette { query, .. }) => {
                        let count = crate::ui::palette::count(query);
                        let index = index.min(count.saturating_sub(1));
                        let query = query.clone();
                        self.set_overlay(Overlay::Palette {
                            query,
                            selected: index,
                        });
                    }
                    Some(Overlay::Jump { query, .. }) => {
                        let count = crate::ui::jump::filtered(self, query).len();
                        let index = index.min(count.saturating_sub(1));
                        let query = query.clone();
                        self.set_overlay(Overlay::Jump {
                            query,
                            selected: index,
                        });
                    }
                    Some(Overlay::Repos { .. }) => {
                        let index = index.min(self.recent_repos.len().saturating_sub(1));
                        self.set_overlay(Overlay::Repos { selected: index });
                    }
                    Some(Overlay::Scope(_)) => {
                        let scope = match index {
                            0 => Scope::Staged,
                            1 => Scope::Tracked,
                            _ => Scope::Untracked,
                        };
                        if let Some(Overlay::Scope(menu)) = self.overlay.as_mut() {
                            menu.scope = scope;
                        }
                    }
                    Some(Overlay::Reset(menu)) => {
                        let oid = menu.oid.clone();
                        match index {
                            0 => self.request_reset(ResetMode::Soft, oid),
                            1 => self.request_reset(ResetMode::Mixed, oid),
                            2 => self.request_reset(ResetMode::Hard, oid),
                            _ => {}
                        }
                        return true;
                    }
                    _ => {}
                }
                if !matches!(self.overlay, Some(Overlay::Reset(_))) {
                    self.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                }
                true
            }
            MouseAction::SettingRow(index) => {
                if Setting::ALL.get(index).is_some() {
                    self.settings_row = index;
                    self.set_overlay(Overlay::Settings { selected: index });
                }
                true
            }
            MouseAction::SettingValue(index, forward) => {
                if self.cycle_setting(index, forward) {
                    let selected = index;
                    self.set_overlay(Overlay::Settings { selected });
                    self.apply_settings();
                }
                true
            }
            MouseAction::HiddenRow(index) => {
                let last = self
                    .hidden
                    .as_ref()
                    .map_or(0, |list| list.entries.len().saturating_sub(1));
                let index = index.min(last);
                if let Some(list) = self.hidden.as_mut() {
                    list.selected = index;
                }
                self.set_overlay(Overlay::Hidden { selected: index });
                true
            }
            MouseAction::HiddenToggle(index) => {
                let last = self
                    .hidden
                    .as_ref()
                    .map_or(0, |list| list.entries.len().saturating_sub(1));
                let index = index.min(last);
                if let Some(list) = self.hidden.as_mut() {
                    list.selected = index;
                }
                self.set_overlay(Overlay::Hidden { selected: index });
                self.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
                true
            }
            MouseAction::ConfirmYes => {
                match self.overlay.take() {
                    Some(Overlay::Prompt(prompt)) => self.apply_prompt(prompt),
                    Some(Overlay::Confirm(Confirm::YesNo { pending, .. })) => {
                        self.run_pending(pending)
                    }
                    Some(Overlay::Confirm(Confirm::Typed {
                        pending,
                        expected,
                        typed,
                    })) => {
                        if typed == expected {
                            self.run_pending(pending);
                        } else {
                            self.notice = Some(format!("type {expected} exactly, then Enter"));
                            self.set_overlay(Overlay::Confirm(Confirm::Typed {
                                pending,
                                expected,
                                typed: String::new(),
                            }));
                        }
                    }
                    other => self.overlay = other,
                }
                true
            }
            MouseAction::ConfirmNo => {
                if matches!(self.overlay, Some(Overlay::Prompt(_))) {
                    self.overlay = None;
                } else if matches!(self.overlay, Some(Overlay::Confirm(_))) {
                    self.overlay = None;
                    self.notice = Some("cancelled".to_owned());
                }
                true
            }
            MouseAction::ComposerField(field) => {
                if let Some(Overlay::Composer(composer)) = self.overlay.as_mut() {
                    composer.field = field;
                }
                true
            }
            MouseAction::ComposerSubmit | MouseAction::CommitButton => {
                if matches!(self.overlay, Some(Overlay::Composer(_))) {
                    self.submit_composer();
                } else if self.overlay.is_none() {
                    self.open_composer(false);
                }
                true
            }
            MouseAction::ComposerCancel => {
                if matches!(self.overlay, Some(Overlay::Composer(_))) {
                    self.overlay = None;
                    self.push_after_commit = false;
                }
                true
            }
            MouseAction::ComposerSignoff => {
                if let Some(Overlay::Composer(composer)) = self.overlay.as_mut() {
                    composer.signoff = !composer.signoff;
                }
                true
            }
            MouseAction::CommitMenu => {
                if matches!(self.overlay, Some(Overlay::CommitMenu { .. })) {
                    self.overlay = None;
                } else if self.overlay.is_none() {
                    self.open_commit_menu();
                }
                true
            }
            MouseAction::BranchSection(section) => {
                self.branches.switch(section);
                true
            }
            MouseAction::InspectorFileRow(index) => {
                if let Some(inspector) = self.history.inspector.as_mut() {
                    inspector.selected = index.min(
                        inspector
                            .detail
                            .as_ref()
                            .map_or(0, |detail| detail.files.len().saturating_sub(1)),
                    );
                }
                self.focus = Focus::Worktree;
                self.open_inspector_file(false);
                true
            }
            MouseAction::PeekFileRow(index) => {
                if let Some(peek) = self.stash.peek.as_mut() {
                    peek.selected = index.min(peek.files.len().saturating_sub(1));
                }
                self.focus = Focus::Worktree;
                self.stash.open_selected_file(self.diff_layout);
                true
            }
            MouseAction::MergeBlock(index) => {
                if let Some(resolver) = self.resolver.as_mut() {
                    let count = resolver.conflicts();
                    if count > 0 {
                        resolver.selected = index.min(count - 1);
                    }
                }
                true
            }
            MouseAction::MergeChoice(choice) => {
                if let Some(resolver) = self.resolver.as_mut() {
                    resolver.choose(choice);
                }
                true
            }
            MouseAction::MergeUndo => {
                if let Some(resolver) = self.resolver.as_mut() {
                    resolver.undo();
                }
                true
            }
            MouseAction::MergeSave => {
                let repo = &self.repo;
                if let Some(resolver) = self.resolver.as_mut() {
                    match resolver.save(repo) {
                        Ok(()) => self.notice = Some(format!("saved {}", resolver.path)),
                        Err(err) => self.notice = Some(crate::diagnostics::action_failed("save", &err)),
                    }
                }
                true
            }
            MouseAction::MergeStage => {
                self.handle_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE));
                true
            }
            MouseAction::MergeContinue => {
                self.request_continue();
                true
            }
            MouseAction::MergeAbort => {
                self.request_abort();
                true
            }
            MouseAction::MergeAdvance => {
                self.advance_resolver();
                true
            }
            MouseAction::DiffRow(index) => {
                if self.place == Place::Changes
                    && let Some(diff) = self.diff.as_mut()
                {
                    let last = diff.model.len().saturating_sub(1);
                    diff.row = index.min(last);
                    self.focus = Focus::Diff;
                }
                true
            }
            MouseAction::DiffStage => {
                if self.diff.as_ref().is_some_and(|diff| diff.visual.is_some()) {
                    self.stage_visual();
                } else {
                    self.stage_hunk();
                }
                true
            }
            MouseAction::DiffDiscard => {
                self.discard_visual();
                true
            }
            MouseAction::DiffFold => {
                self.toggle_diff_fold();
                true
            }
            MouseAction::DiffWrap => {
                self.toggle_diff_wrap();
                true
            }
            MouseAction::DiffNext => {
                self.diff_next();
                true
            }
            MouseAction::DiffPrevious => {
                self.diff_previous_hunk();
                true
            }
            MouseAction::DiffToggleVisual => {
                self.toggle_visual();
                true
            }
            MouseAction::DiffRelayout => {
                let layout = self.diff_layout.next();
                self.diff_layout = layout;
                self.history.layout = layout;
                if let Some(inspector) = &mut self.history.inspector
                    && let Some(patch) = &mut inspector.patch
                {
                    patch.relayout(layout);
                }
                if let Some(peek) = &mut self.stash.peek
                    && let Some(patch) = &mut peek.patch
                {
                    patch.relayout(layout);
                }
                self.reload_diff();
                true
            }
            MouseAction::StartFilter => {
                match self.place {
                    Place::Changes if self.focus == Focus::Diff => {
                        if let Some(diff) = self.diff.as_mut() {
                            diff.searching = true;
                            diff.query = Some(String::new());
                        }
                    }
                    Place::Changes | Place::Branches | Place::Stash => self.start_filter(),
                    _ => {}
                }
                true
            }
            MouseAction::StartSearch => {
                if let Some(diff) = self.active_diff_mut() {
                    diff.searching = true;
                    diff.query = Some(String::new());
                }
                true
            }
            MouseAction::StartOverlaySearch => {
                match self.overlay {
                    Some(Overlay::Settings { .. }) => {
                        self.settings_searching = true;
                        self.settings_query.clear();
                        self.select_first_setting();
                        let selected = self.settings_row;
                        self.set_overlay(Overlay::Settings { selected });
                    }
                    Some(Overlay::Help { .. }) => {
                        self.help_searching = true;
                        self.help_query.clear();
                        self.set_overlay(Overlay::Help { offset: 0 });
                    }
                    _ => {}
                }
                true
            }
            MouseAction::PlaceAction(action) => {
                self.perform_place_action(action);
                true
            }
            MouseAction::InspectorDiffRow(index) => {
                if let Some(patch) = self
                    .history
                    .inspector
                    .as_mut()
                    .and_then(|i| i.patch.as_mut())
                {
                    let last = patch.model.len().saturating_sub(1);
                    patch.row = index.min(last);
                    self.focus = Focus::Inspector;
                }
                true
            }
            MouseAction::PeekDiffRow(index) => {
                if let Some(patch) = self.stash.peek.as_mut().and_then(|p| p.patch.as_mut()) {
                    let last = patch.model.len().saturating_sub(1);
                    patch.row = index.min(last);
                    self.focus = Focus::Diff;
                }
                true
            }
        }
    }

    fn try_start_sidebar_drag(&mut self, column: u16) -> bool {
        if self.place != Place::Changes || self.zoomed {
            return false;
        }
        let width = crate::ui::layout::sidebar_width(
            self.screen_width.max(40) as u16,
            self.diff.is_some(),
            self.config.sidebar_width,
        );
        if column + 1 >= width && column <= width {
            self.sidebar_dragging = true;
            return true;
        }
        false
    }

    fn click(&mut self, column: u16, row: u16) -> bool {
        self.click_inner(column, row, false)
    }

    fn click_inner(&mut self, column: u16, row: u16, double: bool) -> bool {
        let inside = |area: ratatui::layout::Rect| {
            column >= area.x
                && column < area.x + area.width
                && row >= area.y
                && row < area.y + area.height
        };
        if self.welcome {
            self.welcome = false;
            return true;
        }
        if matches!(self.overlay, Some(Overlay::CommitMenu { .. })) {
            if let Some((_, index)) = self
                .hit_commit_items
                .iter()
                .find(|(area, _)| inside(*area))
                .cloned()
            {
                self.run_commit_menu_item(index);
                return true;
            }
            if let Some(area) = self.hit_commit_menu
                && inside(area)
            {
                self.overlay = None;
                return true;
            }
            return false;
        }
        let recorded = self
            .mouse_hits
            .iter()
            .find(|(area, _)| inside(*area))
            .map(|(_, action)| *action);
        if let Some(action) = recorded {
            return self.perform_mouse(action, double);
        }
        if let Some((_, text, what)) = self
            .hit_copy
            .iter()
            .find(|(area, _, _)| inside(*area))
            .cloned()
        {
            self.copy_text(&text, what);
            return true;
        }
        for (area, place) in &self.hit_places {
            if inside(*area) {
                self.enter_place(*place);
                return true;
            }
        }
        if let Some(area) = self.hit_settings
            && inside(area)
        {
            self.open_settings();
            return true;
        }
        if let Some(area) = self.hit_refresh
            && inside(area)
        {
            if let Err(err) = self.refresh() {
                self.notice = Some(crate::diagnostics::failure("refresh", &err, crate::diagnostics::REFRESH_HINT));
            }
            return true;
        }
        if let Some(area) = self.hit_command
            && inside(area)
        {
            self.overlay = Some(Overlay::Palette {
                query: String::new(),
                selected: 0,
            });
            return true;
        }
        // Editor tabs sit above the list's own hit map: a click on a tab (or
        // its close glyph) must not fall through to the row under it.
        let tab_action = self
            .hit_tab_close
            .iter()
            .find(|(area, _)| inside(*area))
            .map(|(_, index)| (true, *index))
            .or_else(|| {
                self.hit_tabs
                    .iter()
                    .find(|(area, _)| inside(*area))
                    .map(|(_, index)| (false, *index))
            });
        if let Some((close, index)) = tab_action {
            if close {
                self.close_tab(index);
            } else {
                self.activate_tab(index);
            }
            return true;
        }
        // Commit menu items and its chevron are handled at the top of this
        // function while the menu is open.
        // Section-header actions stage or unstage their whole section, like
        // the `S` key spellings.
        if let Some((_, group)) = self
            .hit_section_actions
            .iter()
            .find(|(area, _)| inside(*area))
            .cloned()
        {
            if let Some(index) = self.rows.iter().enumerate().find_map(|(position, row)| {
                (!matches!(row, Row::Header { .. }) && self.group_at(position) == Some(group))
                    .then_some(position)
            }) {
                self.selected = index;
            }
            self.stage_section();
            return true;
        }
        // The selected row's hover actions: `+` stages it, `×` discards it
        // (discard still confirms, like the `x` key). Act on the clicked row,
        // never on unrelated marks elsewhere in the list.
        if let Some(area) = self.hit_row_stage
            && inside(area)
        {
            let marks = self.marks_for_row(self.selected);
            self.stage_marks(marks);
            return true;
        }
        if let Some(area) = self.hit_row_discard
            && inside(area)
        {
            let marks = self.marks_for_row(self.selected);
            self.discard_marks(marks);
            return true;
        }
        for (area, place, row) in &self.hit_rows {
            if inside(*area) {
                match place {
                    Place::Branches => {
                        self.branches.selected = *row;
                        self.branches.ensure_visible(self.branches_height);
                        if double {
                            self.checkout_selected();
                        }
                    }
                    Place::Stash => {
                        self.stash.selected = *row;
                        self.stash.ensure_visible(self.stash_height);
                        if double {
                            self.stash.open_peek(&self.repo, self.diff_layout);
                        }
                    }
                    Place::History | Place::Graph => {
                        self.history.selected = *row;
                        self.history.ensure_visible(self.history_height);
                        if double {
                            let layout = self.diff_layout;
                            let history = &mut self.history;
                            history.open_inspector(&self.repo, layout);
                            if history.inspector.is_some() {
                                self.focus = Focus::Inspector;
                            }
                        }
                    }
                    _ => {}
                }
                return true;
            }
        }
        for hit in &self.hit_lists {
            if inside(hit.area) {
                let line = row - hit.area.y;
                let row_index = hit
                    .rows
                    .iter()
                    .rev()
                    .find(|(offset, _)| *offset <= line)
                    .map(|(_, index)| *index);
                if let Some(index) = row_index {
                    // Headers are labels, not selectable rows: only their
                    // action glyphs are clickable. Ignoring the rest keeps the
                    // cursor invariant (always on a file or directory).
                    if matches!(self.rows.get(index), Some(Row::Header { .. })) {
                        return false;
                    }
                    self.selected = index.min(self.rows.len().saturating_sub(1));
                    self.focus = Focus::Worktree;
                    self.keep_cursor_visible();
                    if double {
                        self.open_selected();
                    } else {
                        self.queue_preview();
                    }
                    return true;
                }
                return false;
            }
        }
        if let Some(area) = self.hit_diff
            && inside(area)
            && self.place == Place::Changes
        {
            self.focus = Focus::Diff;
            return true;
        }
        false
    }

    fn open_repos(&mut self) {
        let selected = self
            .recent_repos
            .iter()
            .position(|path| *path == self.current_repo)
            .unwrap_or(0);
        self.set_overlay(Overlay::Repos { selected });
    }

    fn handle_repos_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        if ctrl && matches!(key.code, KeyCode::Char('c')) {
            return self.ctrl_c();
        }
        let Some(Overlay::Repos { mut selected }) = self.overlay.take() else {
            return false;
        };
        let last = self.recent_repos.len().saturating_sub(1);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.overlay = None;
                return true;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                selected = (selected + 1).min(last);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                selected = selected.saturating_sub(1);
            }
            KeyCode::Char('g') | KeyCode::Home => selected = 0,
            KeyCode::Char('G') | KeyCode::End => selected = last,
            KeyCode::Enter => {
                if let Some(path) = self.recent_repos.get(selected).cloned() {
                    if let Err(err) = self.switch_repo(&path) {
                        self.notice = Some(format!("could not open {}: {err}", path.display()));
                        self.overlay = Some(Overlay::Repos { selected });
                    }
                    return true;
                }
                self.overlay = None;
                return true;
            }
            _ => {}
        }
        self.overlay = Some(Overlay::Repos { selected });
        true
    }

    /// Switch the whole app to another repository, saving the current one's
    /// session and restoring the target's.
    pub fn switch_repo(&mut self, path: &std::path::Path) -> Result<(), RepoError> {
        let current = self.current_repo.clone();
        let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if current == target {
            self.overlay = None;
            return Ok(());
        }
        self.save_session();
        let cli = Cli {
            path: target.clone(),
            frame: self.synchronous,
            keys: None,
            color: self.flags.color,
            no_syntax: self.flags.no_syntax,
            config: self.cli_config.clone(),
            no_config: !self.can_save,
            size: None,
            plain_diff: false,
        };
        let repo = Repo::discover(&target)?;
        let mut fresh = App::new(repo, &cli)?;
        fresh.notice = Some(format!("opened {}", fresh.repo_name));
        *self = fresh;
        Ok(())
    }

    fn open_jump(&mut self) {
        if self.branches.refs.branches.is_empty()
            && self.branches.refs.remotes.is_empty()
            && self.branches.refs.tags.is_empty()
        {
            self.branches.reload(&self.repo);
        }
        if self.history.commits.is_empty() {
            self.history.reload(&self.repo);
        }
        self.set_overlay(Overlay::Jump {
            query: String::new(),
            selected: 0,
        });
    }

    fn handle_jump_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        if ctrl && matches!(key.code, KeyCode::Char('c')) {
            return self.ctrl_c();
        }
        let Some(Overlay::Jump {
            mut query,
            selected,
        }) = self.overlay.take()
        else {
            return false;
        };
        let count = crate::ui::jump::filtered(self, &query).len();
        if ctrl && matches!(key.code, KeyCode::Char('u')) {
            query.clear();
            let count = crate::ui::jump::filtered(self, &query).len();
            self.set_overlay(Overlay::Jump {
                query,
                selected: selected.min(count.saturating_sub(1)),
            });
            return true;
        }
        match key.code {
            KeyCode::Esc => {}
            KeyCode::Enter => {
                let found = crate::ui::jump::filtered(self, &query);
                if let Some(entry) = found.get(selected).cloned() {
                    self.overlay = None;
                    self.run_jump(entry.target);
                    return true;
                }
                self.overlay = Some(Overlay::Jump { query, selected });
                return true;
            }
            KeyCode::Backspace => {
                query.pop();
                let count = crate::ui::jump::filtered(self, &query).len();
                self.set_overlay(Overlay::Jump {
                    query,
                    selected: selected.min(count.saturating_sub(1)),
                });
                return true;
            }
            KeyCode::Up => {
                self.set_overlay(Overlay::Jump {
                    query,
                    selected: selected.saturating_sub(1),
                });
                return true;
            }
            KeyCode::Down => {
                let selected = (selected + 1).min(count.saturating_sub(1));
                self.set_overlay(Overlay::Jump { query, selected });
                return true;
            }
            KeyCode::Char(ch) if !ctrl => {
                query.push(ch);
                let count = crate::ui::jump::filtered(self, &query).len();
                self.set_overlay(Overlay::Jump {
                    query,
                    selected: selected.min(count.saturating_sub(1)),
                });
                return true;
            }
            _ => {
                self.overlay = Some(Overlay::Jump { query, selected });
                return true;
            }
        }
        self.overlay = None;
        true
    }

    fn run_jump(&mut self, target: crate::ui::jump::Target) {
        use crate::ui::jump::Target;
        match target {
            Target::File(path) => {
                self.enter_place(Place::Changes);
                self.filter.clear();
                self.rebuild();
                if let Some(position) = self.rows.iter().position(|row| match row {
                    Row::Entry { index, .. } => self.snapshot.entries[*index].path == path,
                    _ => false,
                }) {
                    self.selected = position;
                    self.keep_cursor_visible();
                    self.queue_preview();
                    self.open_selected();
                } else {
                    self.notice = Some(format!("{path} is no longer changed"));
                }
            }
            Target::Commit(oid) => {
                if !matches!(self.place, Place::History | Place::Graph) {
                    self.enter_place(Place::Graph);
                }
                if let Some(index) = self
                    .history
                    .commits
                    .iter()
                    .position(|commit| commit.oid == oid)
                {
                    self.history.selected = index;
                    self.history.ensure_visible(self.history_height);
                } else {
                    self.notice = Some("that commit is not in the loaded history".to_owned());
                }
            }
            Target::Branch(section, name) => {
                self.enter_place(Place::Branches);
                let height = self.branches_height;
                if !self.branches.jump_to(section, &name, height) {
                    self.notice = Some(format!("{name} is no longer there"));
                }
            }
            Target::Action(index) => {
                if let Some(command) = palette::COMMANDS.get(index) {
                    self.run_command(command);
                }
            }
        }
    }

    fn handle_palette_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        if ctrl && matches!(key.code, KeyCode::Char('c')) {
            return self.ctrl_c();
        }
        let Some(Overlay::Palette {
            mut query,
            selected,
        }) = self.overlay.take()
        else {
            return false;
        };
        if ctrl && matches!(key.code, KeyCode::Char('u')) {
            query.clear();
            let selected = selected.min(palette::count(&query).saturating_sub(1));
            self.set_overlay(Overlay::Palette { query, selected });
            return true;
        }
        match key.code {
            KeyCode::Esc => {}
            KeyCode::Enter => {
                if palette::count(&query) == 0 {
                    self.notice = Some("no command matches".to_owned());
                    self.set_overlay(Overlay::Palette { query, selected });
                    return true;
                }
                let found = palette::COMMANDS
                    .iter()
                    .filter(|command| palette::matches(&query, command))
                    .nth(selected)
                    .expect("count and filter agree");
                return self.run_command(found);
            }
            KeyCode::Backspace => {
                let mut query = query;
                query.pop();
                let selected = selected.min(palette::count(&query).saturating_sub(1));
                self.set_overlay(Overlay::Palette { query, selected });
                return true;
            }
            KeyCode::Up => {
                self.set_overlay(Overlay::Palette {
                    query,
                    selected: selected.saturating_sub(1),
                });
                return true;
            }
            KeyCode::Down => {
                let selected = (selected + 1).min(palette::count(&query).saturating_sub(1));
                self.set_overlay(Overlay::Palette { query, selected });
                return true;
            }
            KeyCode::Char(ch) => {
                let mut query = query;
                query.push(ch);
                let selected = selected.min(palette::count(&query).saturating_sub(1));
                self.set_overlay(Overlay::Palette { query, selected });
                return true;
            }
            _ => {
                self.set_overlay(Overlay::Palette { query, selected });
                return false;
            }
        }
        true
    }

    /// Replay the command's keys through the normal handler. The palette is not
    /// a second dispatcher that could forget a case when a key is rebound.
    fn run_command(&mut self, command: &'static palette::Command) -> bool {
        self.overlay = None;
        let mut tokens = command.keys.iter();
        // Place digits are handled by `handle_key` before the diff search gets
        // them, so replaying `1` while a diff search is open would swallow the
        // palette command. Enter the place directly instead, without touching
        // the search state, then replay the remaining keys (`1 c`, `3 p`, …).
        let first_place = match tokens.clone().next().copied() {
            Some("1") => Some(Place::Changes),
            Some("2") => Some(Place::History),
            Some("3") => Some(Place::Branches),
            Some("4") => Some(Place::Stash),
            Some("5") => Some(Place::Merge),
            Some("6") => Some(Place::Graph),
            _ => None,
        };
        if let Some(place) = first_place {
            self.enter_place(place);
            tokens.next();
        }
        // A diff search owns every key until it is closed. Palette commands
        // are not search text, so lift the search for the replay and put it
        // back afterwards — including query and visual, which the search
        // strip and cursor rendering read even while `searching` is false.
        let search = self.diff.as_mut().map(|diff| {
            (
                diff.query.take(),
                std::mem::replace(&mut diff.searching, false),
                diff.visual.take(),
            )
        });
        for token in tokens {
            if self.should_quit {
                break;
            }
            if let Some(key) = key_from_token(token) {
                self.handle_key(key);
            }
        }
        if let (Some((query, searching, visual)), Some(diff)) = (search, self.diff.as_mut()) {
            diff.query = query;
            diff.searching = searching;
            diff.visual = visual;
        }
        true
    }

    fn handle_prompt_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        if ctrl && matches!(key.code, KeyCode::Char('c')) {
            return self.ctrl_c();
        }
        let Some(Overlay::Prompt(mut prompt)) = self.overlay.take() else {
            return false;
        };
        if ctrl && matches!(key.code, KeyCode::Char('u')) {
            // A pre-filled path (rename, ignore) is easier to replace than to
            // backspace through.
            prompt.value.clear();
            self.set_overlay(Overlay::Prompt(prompt));
            return true;
        }
        if ctrl && !matches!(key.code, KeyCode::Char('c')) {
            self.set_overlay(Overlay::Prompt(prompt));
            return false;
        }
        match key.code {
            KeyCode::Esc => {}
            KeyCode::Enter => self.apply_prompt(prompt),
            KeyCode::Backspace => {
                prompt.value.pop();
                self.set_overlay(Overlay::Prompt(prompt));
            }
            KeyCode::Char(ch) => {
                prompt.value.push(ch);
                self.set_overlay(Overlay::Prompt(prompt));
            }
            _ => {
                self.set_overlay(Overlay::Prompt(prompt));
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
            PromptKind::Branch { at, track } => {
                if value.is_empty() {
                    self.notice = Some("a branch needs a name".to_owned());
                    return;
                }
                if let Some(remote) = track {
                    self.submit(Op::CheckoutTrackingBranch {
                        name: value,
                        remote,
                    });
                } else {
                    self.submit(Op::CreateBranch { name: value, at });
                }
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
            PromptKind::RenameFile { from } => {
                if value.is_empty() {
                    self.notice = Some("a file needs a name".to_owned());
                } else if value == from {
                    self.notice = Some("the path is unchanged".to_owned());
                } else {
                    self.submit(Op::RenameFile { from, to: value });
                }
            }
            PromptKind::IgnoreFile { .. } => {
                let patterns: Vec<String> = value
                    .lines()
                    .map(|line| line.trim().to_owned())
                    .filter(|line| !line.is_empty())
                    .collect();
                if patterns.is_empty() {
                    self.notice = Some("a pattern is needed".to_owned());
                } else {
                    self.submit(Op::AppendIgnore(patterns));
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
                self.set_overlay(Overlay::Reset(menu));
                return false;
            }
        }
        true
    }

    /// Two steps: the menu chooses the mode, then the confirm asks for a letter
    /// (or for the sha, for `--hard`).
    fn request_reset(&mut self, mode: ResetMode, rev: String) {
        let pending = Pending::Reset { mode, rev };
        self.set_overlay(Overlay::Confirm(self.confirm_for(pending)));
    }

    /// Copy the selected sha with OSC 52, which every modern terminal turns into
    /// a clipboard write without needing a clipboard library or an X server.
    fn copy_sha(&mut self) {
        let Some(commit) = self.history.selected_commit() else {
            return;
        };
        let oid = commit.oid.clone();
        self.copy_text(&oid, "the commit id");
    }

    /// The row's repository-relative path, ready to paste into a shell.
    fn copy_path(&mut self) {
        let Some(entry) = self.selected_entry() else {
            self.notice = Some("nothing selected".to_owned());
            return;
        };
        let path = entry.path.clone();
        self.copy_text(&path, "the path");
    }

    /// Copy the diff line under the cursor, without its gutter or marker.
    pub fn copy_diff_line(&mut self) {
        let Some(side) = self
            .active_diff()
            .and_then(|diff| diff.model.rows.get(diff.row))
            .and_then(|row| row.side())
        else {
            self.notice = Some("no patch line under the cursor".to_owned());
            return;
        };
        let text = side.text.to_string();
        self.copy_text(&text, "the line");
    }

    /// Copy the active patch as unified diff text.
    /// Render the active patch as a plain unified diff (headers, hunk headers
    /// and `+`/`-` markers) for screen readers and pipes.
    pub fn plain_diff_text(&self) -> Option<String> {
        let diff = self.active_diff()?;
        if diff.patch.hunks.is_empty() {
            return None;
        }
        let path = diff.patch.display_path();
        let old = diff.patch.old_path.as_deref().unwrap_or(path);
        let new = diff.patch.new_path.as_deref().unwrap_or(path);
        let mut text = format!("--- a/{old}\n+++ b/{new}\n");
        for hunk in &diff.patch.hunks {
            text.push_str(&hunk.header());
            text.push('\n');
            for line in &hunk.lines {
                match line.kind {
                    LineKind::Add => text.push('+'),
                    LineKind::Del => text.push('-'),
                    LineKind::Context => text.push(' '),
                    LineKind::NoNewline => {
                        text.push_str("\\ No newline at end of file\n");
                        continue;
                    }
                }
                text.push_str(&line.text);
                text.push('\n');
            }
        }
        Some(text)
    }

    pub fn copy_diff_patch(&mut self) {
        let Some(diff) = self.active_diff() else {
            self.notice = Some("no patch in the pane".to_owned());
            return;
        };
        if diff.patch.hunks.is_empty() {
            self.notice = Some("no patch in the pane".to_owned());
            return;
        }
        let mut text = String::new();
        for hunk in &diff.patch.hunks {
            text.push_str(&hunk.header());
            text.push('\n');
            for line in &hunk.lines {
                match line.kind {
                    LineKind::Add => text.push('+'),
                    LineKind::Del => text.push('-'),
                    LineKind::Context => text.push(' '),
                    LineKind::NoNewline => {
                        text.push_str("\\ No newline at end of file\n");
                        continue;
                    }
                }
                text.push_str(&line.text);
                text.push('\n');
            }
        }
        self.copy_text(&text, "the patch");
    }

    fn copy_text(&mut self, text: &str, what: &str) {
        if self.synchronous {
            // A replayed frame writes nothing to the terminal but its own text.
            self.notice = Some(format!("copied {text}"));
            return;
        }
        let sequence = crate::history::copy_sequence(text);
        {
            use std::io::Write as _;
            let mut out = std::io::stdout();
            if out
                .write_all(sequence.as_bytes())
                .and_then(|_| out.flush())
                .is_err()
            {
                self.notice = Some(text.to_owned());
                return;
            }
        }
        self.notice = Some(format!("copied {what}"));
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
        .to_lowercase()
        .split_whitespace()
        .all(|word| path.contains(word) || old.contains(word))
}

/// Sorted line indexes → the runs of consecutive lines they form: `{2, 3, 4,
/// 9}` becomes `[2..=4, 9..=9]`.
fn coalesce(lines: &BTreeSet<usize>) -> Vec<std::ops::RangeInclusive<usize>> {
    let mut ranges: Vec<std::ops::RangeInclusive<usize>> = Vec::new();
    for &line in lines {
        match ranges.last_mut() {
            Some(last) if *last.end() + 1 == line => {
                let start = *last.start();
                *last = start..=line;
            }
            _ => ranges.push(line..=line),
        }
    }
    ranges
}

/// Whether an entry belongs in `group`.
fn belongs(entry: &Entry, group: Group) -> bool {
    match group {
        Group::Staged => entry.staged(),
        Group::Changes => entry.unstaged(),
        Group::Conflicts => entry.kind == Kind::Unmerged,
        Group::Untracked => entry.kind == Kind::Untracked,
    }
}

/// Job labels whose success clears the worktree selection. Derived from the
/// same `Op::label()` strings the job log shows, so stage, unstage, discard and
/// delete all release marks exactly once the write is known to have landed.
fn is_mark_clearing_label(label: &str) -> bool {
    label.starts_with("stage ")
        || label.starts_with("unstage ")
        || label.starts_with("discard ")
        || label.starts_with("delete ")
}

/// `plural(1) == ""`, `plural(2) == "s"`.
fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}
