use super::*;

impl App {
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
    pub(super) fn selected_target(&self) -> Option<(Group, String)> {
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
    pub(super) fn marks_for_row(&self, row: usize) -> Vec<Mark> {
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
    pub(super) fn cursor_marks(&self) -> Vec<Mark> {
        self.marks_for_row(self.selected)
    }

    pub(super) fn clear_marks(&mut self) {
        self.marked.clear();
        self.mark_anchor = None;
    }

    /// Drop marks whose row disappeared (it was staged, committed or reverted).
    pub(super) fn prune_marks(&mut self) {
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
    pub(super) fn stage_marks(&mut self, marks: Vec<Mark>) -> bool {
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
    pub(super) fn section_marks(&self) -> Option<(Group, Vec<Mark>)> {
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

    pub(super) fn discard_marks(&mut self, marks: Vec<Mark>) {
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
    pub(super) fn split_marks(&mut self, marks: Vec<Mark>) -> Option<(Vec<String>, Vec<String>)> {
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
    pub(super) fn capture_file_undo(&mut self, path: &str) -> Result<UndoDiscard, ()> {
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
    pub(super) fn capture_undo(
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
    pub(super) fn confirm_for(&self, pending: Pending) -> Confirm {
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
}
