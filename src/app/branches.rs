use super::*;

impl App {
    // ---- branches, remotes, tags ---------------------------------------

    pub(super) fn handle_branches_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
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
    pub(super) fn new_ref_prompt(&mut self) {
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

    pub(super) fn delete_selected_ref(&mut self) {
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

    pub(super) fn checkout_selected(&mut self) {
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
                    let Some(generation) = self.read_blockers.begin() else {
                        return;
                    };
                    let repo = self.repo.clone();
                    let tx = self.read_tx.clone();
                    let wake = self.wake.clone();
                    let target = name.clone();
                    self.pending_reads += 1;
                    std::thread::spawn(move || {
                        let result = repo
                            .blockers_for_checkout(&target)
                            .map_err(|err| err.to_string());
                        let _ = tx.send(ReadDone::CheckoutBlockers { generation, name, result });
                        wake.notify();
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

    pub(super) fn merge_selected(&mut self) {
        let Some(rev) = self.branches.selected_name().map(str::to_owned) else {
            return;
        };
        self.ask(Pending::Merge(rev));
    }

    pub(super) fn rebase_onto_selected(&mut self) {
        let Some(rev) = self.branches.selected_name().map(str::to_owned) else {
            return;
        };
        self.ask(Pending::Rebase(rev));
    }
}
