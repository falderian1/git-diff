use super::*;

impl App {
    // ---- overlay key handling -----------------------------------------

    pub(super) fn handle_composer_key(&mut self, key: KeyEvent) -> bool {
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('g' | 'G'))
        {
            self.remember_composer_draft();
            self.start_prompt(PromptKind::CoAuthor);
            return true;
        }
        let Some(Overlay::Composer(composer)) = self.overlay.as_mut() else {
            return false;
        };
        match composer.handle_key(key) {
            crate::ui::commit::Action::None => {}
            crate::ui::commit::Action::Cancel => {
                self.remember_composer_draft();
                self.overlay = None;
                // A cancelled draft must not push whatever gets committed
                // later by a different route.
                self.push_after_commit = false;
            }
            crate::ui::commit::Action::Submit => self.submit_composer(),
        }
        true
    }

    pub(super) fn handle_confirm_key(&mut self, key: KeyEvent) -> bool {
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

    pub(super) fn handle_jobs_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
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

    pub(super) fn run_pending(&mut self, pending: Pending) {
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
            Pending::CherryPick(oids) => self.submit(Op::CherryPick(oids)),
            Pending::Revert(oids) => self.submit(Op::Revert(oids)),
            Pending::Squash { oids, fixup } => self.submit(Op::Squash { oids, fixup }),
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
}
