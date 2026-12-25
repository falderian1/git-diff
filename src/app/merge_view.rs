use super::*;

impl App {
    // ---- merge / conflict resolver -------------------------------------

    /// The first unmerged path the status knows about, in list order, so the
    /// merge place opens on the same file the Changes list shows first.
    pub(super) fn selected_is_unmerged(&self) -> bool {
        match self.rows.get(self.selected) {
            Some(Row::Entry { index, .. }) => self
                .snapshot
                .entries
                .get(*index)
                .is_some_and(|entry| entry.kind == Kind::Unmerged),
            _ => false,
        }
    }

    pub(super) fn first_conflict(&self) -> Option<String> {
        self.snapshot
            .entries
            .iter()
            .find(|entry| entry.kind == Kind::Unmerged)
            .map(|entry| entry.path.clone())
    }

    pub(super) fn open_resolver(&mut self, path: &str) {
        self.load_resolver(path, None);
    }

    pub(super) fn handle_merge_key(&mut self, key: KeyEvent, _ctrl: bool) -> bool {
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
                Err(err) => self.notice = Some(format!("save failed: {err}")),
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
                        Err(err) => self.notice = Some(format!("save failed: {err}")),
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
    pub(super) fn advance_resolver(&mut self) {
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
    pub(super) fn unresolved_continue_notice(count: usize) -> String {
        format!(
            "{count} conflict{} still unresolved — resolve them, then s to save and m to stage",
            plural(count)
        )
    }

    pub(super) fn request_continue(&mut self) {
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

    pub(super) fn request_abort(&mut self) {
        self.set_overlay(Overlay::Confirm(Confirm::YesNo {
            pending: Pending::Abort,
            hint: "abort the operation — the work in it is lost? y yes · n no".to_owned(),
        }));
    }
}
