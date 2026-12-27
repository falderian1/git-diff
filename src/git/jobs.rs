//! A single-threaded write queue.
//!
//! Writes run on one worker thread, in submission order, so two operations can
//! never race for `.git/index` (and a slow commit cannot be overtaken by a
//! stage that started later). The UI owns the pending queue: a queued job can
//! therefore be cancelled for real — it has not been handed to the worker yet.
//!
//! The running job is *not* interruptible. Killing it would mean killing git
//! mid-write, which is how index files get corrupted; the honest behaviour is
//! to let it finish and only drop what is still queued. `cancel_pending` says
//! so in its name.
//!
//! Results come back through a channel and are collected by `pump`, which the
//! render loop calls every tick. Nothing here touches the terminal or blocks on
//! a lock, so the UI keeps drawing while git works.

use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender};

use super::repo::{Repo, RepoError};

/// Lifecycle of one job, as shown in the job log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Running,
    Done { ok: bool },
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub id: usize,
    pub label: String,
    pub state: JobState,
    /// Success sentence once done, the error's `Display` when it failed.
    pub detail: String,
}

#[derive(Debug, Clone)]
pub enum Op {
    Stage(Vec<String>),
    Unstage(Vec<String>),
    Discard {
        tracked: Vec<String>,
        untracked: Vec<String>,
        staged: Vec<String>,
    },
    ApplyCached {
        patch: String,
        reverse: bool,
    },
    ApplyWorktree {
        patch: String,
        reverse: bool,
    },
    /// Write whole files back (the untracked half of an undone discard).
    RestoreFiles(Vec<(String, Vec<u8>)>),
    /// Remove files from disk (`D` in the changes list).
    DeleteFiles(Vec<String>),
    /// Move a file (`git mv` when it is tracked, a plain rename otherwise).
    RenameFile {
        from: String,
        to: String,
    },
    /// Append patterns to `.gitignore`.
    AppendIgnore(Vec<String>),
    /// `update-index --[no-]assume-unchanged` / `--[no-]skip-worktree`.
    SetHidden {
        path: String,
        skip: bool,
        on: bool,
    },
    Commit {
        message: String,
        amend: bool,
        signoff: bool,
    },
    /// Drop the last commit but keep its content staged (`git reset --soft`).
    UndoCommit,
    /// Restore the last soft-undone commit after verifying HEAD and index.
    RedoCommit {
        oid: String,
        expected_head: Option<String>,
        expected_index: String,
    },
    /// Leave the branch: move HEAD to a commit without a branch.
    CheckoutDetached(String),
    CheckoutBranch(String),
    CreateBranch {
        name: String,
        at: String,
    },
    /// Create a local branch tracking a remote-tracking ref and switch to it.
    CheckoutTrackingBranch {
        name: String,
        remote: String,
    },
    CreateTag {
        name: String,
        at: String,
        message: Option<String>,
    },
    CherryPick(String),
    Revert(String),
    Reset {
        mode: crate::git::actions::ResetMode,
        rev: String,
    },
    // ---- branches, tags, remotes (M4) ----
    RenameBranch {
        from: String,
        to: String,
    },
    DeleteBranch {
        name: String,
        force: bool,
    },
    /// Put a deleted branch's name back on a commit.
    RestoreBranch {
        name: String,
        oid: String,
    },
    SetUpstream {
        branch: String,
        upstream: String,
    },
    UnsetUpstream(String),
    Merge(String),
    Rebase(String),
    DeleteTag(String),
    PushTag {
        remote: String,
        tag: String,
    },
    AddRemote {
        name: String,
        url: String,
    },
    RenameRemote {
        from: String,
        to: String,
    },
    SetRemoteUrl {
        name: String,
        url: String,
        push: bool,
    },
    RemoveRemote(String),
    // ---- stash ----
    StashPush {
        scope: crate::git::stash::Scope,
        message: Option<String>,
    },
    StashApply(Option<String>),
    StashPop(Option<String>),
    StashDrop(String),
    /// Push a dropped stash commit back onto the stack.
    RestoreStash {
        oid: String,
        message: String,
    },
    /// Edit a stash's message by storing the same commit under a new one.
    RenameStash {
        reference: String,
        oid: String,
        message: String,
    },
    /// Apply one file's patch from a stash peek to index + worktree.
    ApplyStashFile {
        path: String,
        patch: String,
    },
    /// Create and switch to a branch from a stash, restoring its changes.
    StashBranch {
        name: String,
        reference: String,
    },
    SubmoduleUpdate {
        path: String,
    },
    SubmoduleSync {
        path: String,
    },
    CherryPickMany(Vec<String>),
    RevertMany(Vec<String>),
    /// Squash HEAD into its parent (`keep_message` = fixup keeps parent's).
    SquashHead {
        keep_message: bool,
    },
    /// Finish the merge/rebase/cherry-pick/revert that left conflicts behind.
    Continue,
    /// Throw the whole operation away and go back to where it started.
    Abort,
    /// Leave a rebase without rewinding the branch (`rebase --quit`).
    QuitOperation,
}

impl Op {
    /// "stage 2 files", "unstage Cargo.toml", "commit: add the parser" — shown
    /// in the job log.
    ///
    /// A commit's label comes from its subject line, because the op carries the
    /// message and not a path list; that is what a human recognises in a log of
    /// several commits anyway.
    pub fn label(&self) -> String {
        match self {
            Self::Stage(paths) => verb_for(paths, "stage"),
            Self::Unstage(paths) => verb_for(paths, "unstage"),
            Self::Discard {
                tracked,
                untracked,
                staged,
            } => {
                if staged.is_empty() && untracked.is_empty() {
                    match tracked.as_slice() {
                        [only] => format!("discard {only}"),
                        _ => format!("discard {}", files(tracked.len())),
                    }
                } else {
                    format!(
                        "discard {}",
                        files(tracked.len() + untracked.len() + staged.len())
                    )
                }
            }
            Self::ApplyCached { reverse: false, .. } => "stage hunk".to_owned(),
            Self::ApplyCached { reverse: true, .. } => "unstage hunk".to_owned(),
            Self::ApplyWorktree { reverse: false, .. } => "apply hunk".to_owned(),
            Self::ApplyWorktree { reverse: true, .. } => "discard hunk".to_owned(),
            Self::RestoreFiles(list) => format!("restore {}", files(list.len())),
            Self::DeleteFiles(list) => format!("delete {}", files(list.len())),
            Self::RenameFile { from, .. } => format!("rename {}", truncate(from, 40)),
            Self::AppendIgnore(list) => format!("ignore {}", files(list.len())),
            Self::SetHidden { path, on, .. } => format!(
                "{} {}",
                if *on { "hide" } else { "show" },
                truncate(path, 36)
            ),
            Self::Commit { message, amend, .. } => {
                let subject = message.lines().next().unwrap_or("").trim();
                let subject = truncate(subject, 40);
                if *amend {
                    format!("amend: {subject}")
                } else {
                    format!("commit: {subject}")
                }
            }
            Self::UndoCommit => "undo last commit".to_owned(),
            Self::RedoCommit { .. } => "redo last undo".to_owned(),
            Self::CheckoutDetached(rev) => format!("check out {}", truncate(rev, 40)),
            Self::CheckoutBranch(branch) => format!("switch to {branch}"),
            Self::CreateBranch { name, at } => {
                format!("create branch {name} at {}", truncate(at, 12))
            }
            Self::CheckoutTrackingBranch { name, remote } => {
                format!("check out {name} tracking {}", truncate(remote, 32))
            }
            Self::CreateTag { name, at, message } => {
                let kind = if message.is_some() {
                    "annotated tag"
                } else {
                    "tag"
                };
                format!("create {kind} {name} at {}", truncate(at, 12))
            }
            Self::CherryPick(oid) => format!("cherry-pick {}", truncate(oid, 12)),
            Self::Revert(oid) => format!("revert {}", truncate(oid, 12)),
            Self::Reset { mode, rev } => {
                format!("reset --{} {}", mode.as_str(), truncate(rev, 12))
            }
            Self::RenameBranch { from, to } => format!("rename {from} to {to}"),
            Self::DeleteBranch { name, force } => {
                if *force {
                    format!("force delete {name}")
                } else {
                    format!("delete {name}")
                }
            }
            Self::RestoreBranch { name, .. } => format!("restore the branch {name}"),
            Self::SetUpstream { branch, upstream } => format!("{branch} tracks {upstream}"),
            Self::UnsetUpstream(branch) => format!("{branch} stops tracking its upstream"),
            Self::Merge(rev) => format!("merge {}", truncate(rev, 40)),
            Self::Rebase(rev) => format!("rebase onto {}", truncate(rev, 40)),
            Self::DeleteTag(name) => format!("delete tag {name}"),
            Self::PushTag { remote, tag } => format!("push tag {tag} to {remote}"),
            Self::AddRemote { name, url } => format!("add remote {name} ({})", truncate(url, 40)),
            Self::RenameRemote { from, to } => format!("rename remote {from} to {to}"),
            Self::SetRemoteUrl { name, push, .. } => {
                if *push {
                    format!("set push url of {name}")
                } else {
                    format!("set url of {name}")
                }
            }
            Self::RemoveRemote(name) => format!("remove remote {name}"),
            Self::StashPush { scope, message } => {
                let what = message.as_deref().map(str::trim).filter(|m| !m.is_empty());
                match what {
                    Some(message) => format!("stash ({}) {message}", scope.label()),
                    None => format!("stash ({})", scope.label()),
                }
            }
            Self::StashApply(reference) => {
                format!(
                    "apply {}",
                    reference.as_deref().unwrap_or("the newest stash")
                )
            }
            Self::StashPop(reference) => {
                format!("pop {}", reference.as_deref().unwrap_or("the newest stash"))
            }
            Self::StashDrop(reference) => format!("drop {reference}"),
            Self::RestoreStash { .. } => "restore the dropped stash".to_owned(),
            Self::RenameStash {
                reference, message, ..
            } => {
                format!("rename {reference} to {message}")
            }
            Self::ApplyStashFile { path, .. } => format!("apply stash file {path}"),
            Self::StashBranch { name, reference } => {
                format!("branch {name} from {reference}")
            }
            Self::SubmoduleUpdate { path } => format!("update submodule {path}"),
            Self::SubmoduleSync { path } => format!("sync submodule {path}"),
            Self::CherryPickMany(oids) => format!("cherry-pick {} commits", oids.len()),
            Self::RevertMany(oids) => format!("revert {} commits", oids.len()),
            Self::SquashHead { keep_message } => {
                if *keep_message {
                    "fixup HEAD into its parent".to_owned()
                } else {
                    "squash HEAD into its parent".to_owned()
                }
            }
            Self::Continue => "continue the operation".to_owned(),
            Self::Abort => "abort the operation".to_owned(),
            Self::QuitOperation => "quit the rebase".to_owned(),
        }
    }

    /// Run the operation and return the sentence the log shows on success.
    pub fn run(&self, repo: &Repo) -> Result<String, String> {
        match self {
            Self::Stage(paths) => {
                repo.stage(paths).map_err(display)?;
                Ok(format!("staged {}", files(paths.len())))
            }
            Self::Unstage(paths) => {
                repo.unstage(paths).map_err(display)?;
                Ok(format!("unstaged {}", files(paths.len())))
            }
            Self::Discard {
                tracked,
                untracked,
                staged,
            } => {
                repo.discard_staged(staged).map_err(display)?;
                repo.discard(tracked, untracked).map_err(display)?;
                Ok(format!(
                    "discarded {}",
                    files(tracked.len() + untracked.len() + staged.len())
                ))
            }
            Self::ApplyCached { patch, reverse } => {
                repo.apply_cached(patch, *reverse).map_err(display)?;
                Ok(if *reverse {
                    "unstaged hunk".to_owned()
                } else {
                    "staged hunk".to_owned()
                })
            }
            Self::ApplyWorktree { patch, reverse } => {
                repo.apply_worktree(patch, *reverse).map_err(display)?;
                Ok(if *reverse {
                    "discarded hunk".to_owned()
                } else {
                    "applied hunk".to_owned()
                })
            }
            Self::RestoreFiles(list) => {
                repo.restore_files(list).map_err(display)?;
                Ok(format!("restored {}", files(list.len())))
            }
            Self::DeleteFiles(list) => {
                repo.delete_files(list).map_err(display)?;
                Ok(format!("deleted {}", files(list.len())))
            }
            Self::RenameFile { from, to } => {
                repo.rename_path(from, to).map_err(display)?;
                Ok(format!("renamed {from} to {to}"))
            }
            Self::SetHidden { path, skip, on } => {
                repo.set_hidden(path, *skip, *on).map_err(display)?;
                Ok(format!(
                    "{} {}",
                    if *on { "hidden" } else { "visible" },
                    path
                ))
            }
            Self::AppendIgnore(list) => {
                let added = repo.append_ignore(list).map_err(display)?;
                Ok(match added {
                    0 => "already ignored".to_owned(),
                    n => format!("ignored {}", files(n)),
                })
            }
            Self::Commit {
                message,
                amend,
                signoff,
            } => {
                let oid = repo.commit(message, *amend, *signoff).map_err(display)?;
                Ok(format!("committed {oid}"))
            }
            Self::UndoCommit => {
                let oid = repo.undo_commit().map_err(display)?;
                Ok(format!("undid commit {oid}, changes are staged"))
            }
            Self::RedoCommit {
                oid,
                expected_head,
                expected_index,
            } => repo
                .redo_commit(oid, expected_head.as_deref(), expected_index)
                .map_err(display),
            Self::CheckoutDetached(rev) => repo.checkout_detached(rev).map_err(display),
            Self::CheckoutBranch(branch) => repo.checkout_branch(branch).map_err(display),
            Self::CreateBranch { name, at } => repo.create_branch(name, at).map_err(display),
            Self::CheckoutTrackingBranch { name, remote } => {
                repo.checkout_tracking_branch(name, remote).map_err(display)
            }
            Self::CreateTag { name, at, message } => repo
                .create_tag(name, at, message.as_deref())
                .map_err(display),
            Self::CherryPick(oid) => repo.cherry_pick(oid).map_err(display),
            Self::Revert(oid) => repo.revert(oid).map_err(display),
            Self::Reset { mode, rev } => repo.reset(*mode, rev).map_err(display),
            Self::RenameBranch { from, to } => repo.rename_branch(from, to).map_err(display),
            Self::DeleteBranch { name, force } => repo.delete_branch(name, *force).map_err(display),
            Self::RestoreBranch { name, oid } => repo.restore_branch(name, oid).map_err(display),
            Self::SetUpstream { branch, upstream } => {
                repo.set_upstream(branch, upstream).map_err(display)
            }
            Self::UnsetUpstream(branch) => repo.unset_upstream(branch).map_err(display),
            Self::Merge(rev) => repo.merge(rev).map_err(display),
            Self::Rebase(rev) => repo.rebase(rev).map_err(display),
            Self::DeleteTag(name) => repo.delete_tag(name).map_err(display),
            Self::PushTag { remote, tag } => repo.push_tag(remote, tag).map_err(display),
            Self::AddRemote { name, url } => repo.add_remote(name, url).map_err(display),
            Self::RenameRemote { from, to } => repo.rename_remote(from, to).map_err(display),
            Self::SetRemoteUrl { name, url, push } => {
                repo.set_remote_url(name, url, *push).map_err(display)
            }
            Self::RemoveRemote(name) => repo.remove_remote(name).map_err(display),
            Self::StashPush { scope, message } => {
                repo.stash_push(*scope, message.as_deref()).map_err(display)
            }
            Self::StashApply(reference) => repo.stash_apply(reference.as_deref()).map_err(display),
            Self::StashPop(reference) => repo.stash_pop(reference.as_deref()).map_err(display),
            Self::StashDrop(reference) => repo.stash_drop(reference).map_err(display),
            Self::RestoreStash { oid, message } => {
                repo.restore_stash(oid, message).map_err(display)
            }
            Self::RenameStash {
                reference,
                oid,
                message,
            } => repo.rename_stash(reference, oid, message).map_err(display),
            Self::ApplyStashFile { patch, .. } => repo.apply_index(patch).map_err(display),
            Self::StashBranch { name, reference } => {
                repo.stash_branch(name, reference).map_err(display)
            }
            Self::SubmoduleUpdate { path } => repo.update_submodule(path).map_err(display),
            Self::SubmoduleSync { path } => repo.sync_submodule(path).map_err(display),
            Self::CherryPickMany(oids) => repo.cherry_pick_many(oids).map_err(display),
            Self::RevertMany(oids) => repo.revert_many(oids).map_err(display),
            Self::SquashHead { keep_message } => repo.squash_head(*keep_message).map_err(display),
            Self::Continue => repo.continue_operation().map_err(display),
            Self::Abort => repo.abort_operation().map_err(display),
            Self::QuitOperation => repo.quit_operation().map_err(display),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Outcome {
    pub id: usize,
    pub label: String,
    pub result: Result<String, String>,
}

/// The queue plus its worker thread.
pub struct Jobs {
    tx: Sender<(usize, Op)>,
    rx: Receiver<Outcome>,
    /// The same repository the worker owns, kept so `run_blocking` can run an
    /// operation on the caller's thread (headless replay has no event loop).
    repo: Repo,
    /// Jobs that have not been handed to the worker, with their operations:
    /// the UI keeps the op so it can cancel it before it starts.
    pending: VecDeque<(Job, Op)>,
    /// Id of the job the worker is running, if any.
    running: Option<usize>,
    /// The running job's label, kept outside the capped log so the spinner can
    /// still name it after a hundred older jobs have been evicted.
    running_label: Option<String>,
    /// Oldest-first history, capped (see [`Jobs::log`]).
    log: Vec<Job>,
    next_id: usize,
}

impl Jobs {
    /// Spawns the worker thread; it owns a clone of `repo`.
    pub fn new(repo: Repo) -> Self {
        let (tx, work_rx) = mpsc::channel::<(usize, Op)>();
        let (done_tx, done_rx) = mpsc::channel::<Outcome>();
        let worker_repo = repo.clone();

        // A thread that cannot be spawned (resource exhaustion) is not fatal:
        // every `send` then fails and `pump` reports the queued job as failed,
        // so the UI shows an error instead of spinning forever.
        let _worker = std::thread::Builder::new()
            .name("git-diff-writes".to_owned())
            .spawn(move || {
                // Ends when the queue is dropped; `recv` then returns `Err`.
                while let Ok((id, op)) = work_rx.recv() {
                    let label = op.label();
                    // A panicking operation would kill this thread *after* the
                    // UI marked it running, and no outcome would ever arrive:
                    // the queue would wedge and the spinner never stop.
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        op.run(&worker_repo)
                    }))
                    .unwrap_or_else(|_| Err(format!("{label} panicked")));
                    // The UI may have quit while git was still working; a
                    // failed send is not this thread's problem.
                    if done_tx.send(Outcome { id, label, result }).is_err() {
                        break;
                    }
                }
            });

        Self {
            tx,
            rx: done_rx,
            repo,
            pending: VecDeque::new(),
            running: None,
            running_label: None,
            log: Vec::new(),
            next_id: 0,
        }
    }

    /// Id the next submitted (or blocking) operation will get. Lets a caller
    /// arm an outcome-specific latch before the job runs inline.
    pub fn peek_next_id(&self) -> usize {
        self.next_id
    }

    /// Queue an operation, returning its id (the log entry appears immediately
    /// as `Queued`).
    pub fn submit(&mut self, op: Op) -> usize {
        let id = self.next_id;
        self.next_id += 1;

        let job = Job {
            id,
            label: op.label(),
            state: JobState::Queued,
            detail: String::new(),
        };
        self.pending.push_back((job.clone(), op));
        self.push_log(job);
        id
    }

    /// Run `op` to completion on the calling thread and return its outcome.
    ///
    /// Only for headless replay (`--frame --keys`), where there is no event
    /// loop to call [`Self::pump`]: waiting for an asynchronous outcome would
    /// print the frame before the write happened. The entry still goes through
    /// the log, so the rendered job log looks the same as in the TUI.
    pub fn run_blocking(&mut self, op: Op) -> Vec<Outcome> {
        let id = self.next_id;
        self.next_id += 1;

        let label = op.label();
        self.push_log(Job {
            id,
            label: label.clone(),
            state: JobState::Running,
            detail: String::new(),
        });

        let result = op.run(&self.repo);
        let outcome = Outcome { id, label, result };
        self.apply_outcome(&outcome);
        vec![outcome]
    }

    /// Start the next job if the worker is idle and collect finished ones.
    /// Returns the outcomes finished since the last call (usually empty).
    pub fn pump(&mut self) -> Vec<Outcome> {
        let mut finished = Vec::new();
        while let Ok(outcome) = self.rx.try_recv() {
            self.apply_outcome(&outcome);
            finished.push(outcome);
        }

        if self.running.is_none() {
            self.start_next();
        }

        finished
    }

    /// Drop everything not yet started; returns how many were cancelled.
    pub fn cancel_pending(&mut self) -> usize {
        self.cancel_pending_ops().len()
    }

    /// Drop everything not yet started and hand the operations back, so the UI
    /// can restore state that was staged for them (a commit draft, an undo
    /// token). The running job is deliberately untouched.
    pub fn cancel_pending_ops(&mut self) -> Vec<Op> {
        let mut cancelled = Vec::new();
        while let Some((job, op)) = self.pending.pop_front() {
            self.set_state(
                job.id,
                JobState::Cancelled,
                "cancelled before it started".to_owned(),
            );
            cancelled.push(op);
        }
        cancelled
    }

    /// True while something is queued or running (drives the spinner).
    pub fn busy(&self) -> bool {
        self.running.is_some() || !self.pending.is_empty()
    }

    /// Oldest-first log, capped at 100 entries (the log is a debugging aid, not
    /// a database).
    pub fn log(&self) -> &[Job] {
        &self.log
    }

    /// Label of the op currently running, for the spinner line.
    pub fn running(&self) -> Option<&str> {
        self.running_label.as_deref()
    }

    fn start_next(&mut self) {
        let Some((job, op)) = self.pending.pop_front() else {
            return;
        };
        let id = job.id;

        self.running = Some(id);
        self.running_label = Some(job.label.clone());
        self.set_state(id, JobState::Running, String::new());

        if self.tx.send((id, op)).is_err() {
            // No worker: report the failure now so the UI does not wait for an
            // outcome that can never arrive.
            self.running = None;
            self.running_label = None;
            self.set_state(
                id,
                JobState::Done { ok: false },
                "the write worker is not running".to_owned(),
            );
        }
    }

    fn apply_outcome(&mut self, outcome: &Outcome) {
        if self.running == Some(outcome.id) {
            self.running = None;
            self.running_label = None;
        }
        let (state, detail) = match &outcome.result {
            Ok(message) => (JobState::Done { ok: true }, message.clone()),
            Err(message) => (JobState::Done { ok: false }, message.clone()),
        };
        self.set_state(outcome.id, state, detail);
    }

    fn set_state(&mut self, id: usize, state: JobState, detail: String) {
        if let Some(job) = self.log.iter_mut().find(|job| job.id == id) {
            job.state = state;
            job.detail = detail;
        }
    }

    fn push_log(&mut self, job: Job) {
        self.log.push(job);
        // Keep the tail: the newest entries are the ones that explain the
        // current state. Ids keep older references resolvable.
        if self.log.len() > LOG_CAP {
            self.log.remove(0);
        }
    }
}

const LOG_CAP: usize = 100;

fn display(err: RepoError) -> String {
    err.to_string()
}

fn files(count: usize) -> String {
    if count == 1 {
        "1 file".to_owned()
    } else {
        format!("{count} files")
    }
}

fn verb_for(paths: &[String], verb: &str) -> String {
    match paths {
        [only] => format!("{verb} {only}"),
        _ => format!("{verb} {}", files(paths.len())),
    }
}

fn truncate(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_read_like_commands() {
        assert_eq!(
            Op::Stage(vec!["a".into(), "b".into()]).label(),
            "stage 2 files"
        );
        assert_eq!(
            Op::Unstage(vec!["Cargo.toml".into()]).label(),
            "unstage Cargo.toml"
        );
        assert_eq!(
            Op::Discard {
                tracked: vec!["a".into()],
                untracked: Vec::new(),
                staged: Vec::new(),
            }
            .label(),
            "discard a"
        );
        assert_eq!(
            Op::Commit {
                message: "add the parser\n\nbody\n".into(),
                amend: false,
                signoff: false,
            }
            .label(),
            "commit: add the parser"
        );
    }

    #[test]
    fn long_subject_is_truncated_with_an_ellipsis() {
        let long = "x".repeat(60);
        let label = Op::Commit {
            message: long,
            amend: true,
            signoff: false,
        }
        .label();
        assert!(label.starts_with("amend: xxxx"));
        assert!(label.ends_with('…'));
    }
}
