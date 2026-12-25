use super::*;

impl App {
    // ---- history -------------------------------------------------------

    pub(super) fn handle_history_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
        let height = self.history_height;
        let half = (height / 2).max(1) as isize;
        match key.code {
            KeyCode::Char('q') => self.request_quit(),
            KeyCode::Esc => {
                if !self.history.marked.is_empty() {
                    self.history.clear_marks();
                } else if self.history.filtered() {
                    self.history.clear_filters(&self.repo);
                } else {
                    self.enter_place(Place::Changes);
                }
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.history.move_selection(1, height);
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.history.extend_marks_to_cursor();
                }
                self.maybe_load_more();
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.history.move_selection(-1, height);
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.history.extend_marks_to_cursor();
                }
            }
            KeyCode::Char('m') => self.history.toggle_mark(),
            KeyCode::Char('M') => self.history.extend_marks_to_cursor(),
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
                self.open_inspector(false);
            }
            // `Tab` moves into an inspector that is already open, so a glance
            // back at the list does not mean reopening and refetching it.
            KeyCode::Tab | KeyCode::BackTab => {
                if self.history.inspector.is_some() {
                    self.focus = Focus::Inspector;
                } else {
                    self.open_inspector(false);
                }
            }
            KeyCode::Char('r') => self.spawn_history_reload(),
            KeyCode::Char('/') => self.start_prompt(PromptKind::Filter(FilterKind::Message)),
            KeyCode::Char('a') => self.start_prompt(PromptKind::Filter(FilterKind::Author)),
            KeyCode::Char('p') => self.start_prompt(PromptKind::Filter(FilterKind::Path)),
            KeyCode::Char('s') => self.start_prompt(PromptKind::Filter(FilterKind::Pickaxe)),
            KeyCode::Char('B') => self.start_prompt(PromptKind::FilterBranch),
            KeyCode::Char('R') => self.start_prompt(PromptKind::FilterRange),
            KeyCode::Char('D') => self.start_prompt(PromptKind::FilterDate),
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
                self.open_inspector(true);
            }
            KeyCode::Char('o') => {
                if let Some(oid) = self.history.selected_commit().map(|c| c.oid.clone()) {
                    let pending = Pending::CheckoutCommit(oid);
                    self.set_overlay(Overlay::Confirm(self.confirm_for(pending)));
                }
            }
            KeyCode::Char('c') => {
                let mut oids = self.history.action_oids();
                // Apply a cherry-pick oldest first so the marked range lands in
                // the order it was authored; the list itself is newest first.
                oids.reverse();
                if !oids.is_empty() {
                    let pending = Pending::CherryPick(oids);
                    self.set_overlay(Overlay::Confirm(self.confirm_for(pending)));
                }
            }
            KeyCode::Char('v') => {
                let oids = self.history.action_oids();
                if !oids.is_empty() {
                    let pending = Pending::Revert(oids);
                    self.set_overlay(Overlay::Confirm(self.confirm_for(pending)));
                }
            }
            KeyCode::Char('S') | KeyCode::Char('F') => {
                let fixup = matches!(key.code, KeyCode::Char('F'));
                let oids = self.history.action_oids();
                if oids.len() < 2 {
                    self.notice = Some(format!(
                        "mark at least two commits to {}",
                        if fixup { "fixup" } else { "squash" }
                    ));
                } else {
                    let pending = Pending::Squash { oids, fixup };
                    self.set_overlay(Overlay::Confirm(self.confirm_for(pending)));
                }
            }
            KeyCode::Char('L') => self.show_reflog(),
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
    pub(super) fn handle_inspector_files_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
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
            KeyCode::Char(']') => {
                let height = self.history_height;
                self.history.inspector_select(1, height);
                self.open_inspector_file(false);
            }
            KeyCode::Char('[') => {
                let height = self.history_height;
                self.history.inspector_select(-1, height);
                self.open_inspector_file(false);
            }
            KeyCode::Char('|') => {
                self.diff_layout = self.diff_layout.next();
                self.history.layout = self.diff_layout;
                self.open_inspector_file(false);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn inspector_files_half(&mut self, direction: isize) {
        let height = self.history_height;
        let step = ((height as isize / 2).max(1)) * direction;
        self.history.inspector_select(step, height);
        self.open_inspector_file(false);
    }

    pub(super) fn handle_inspector_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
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
            KeyCode::Char('y') => self.copy_diff_line(),
            KeyCode::Char('Y') => self.copy_diff_patch(),
            KeyCode::Char('P') => self.copy_diff_path(),
            KeyCode::Char(']') => {
                let height = self.history_height;
                self.history.inspector_select(1, height);
                self.open_inspector_file(false);
            }
            KeyCode::Char('[') => {
                let height = self.history_height;
                self.history.inspector_select(-1, height);
                self.open_inspector_file(false);
            }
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

    pub(super) fn open_inspector(&mut self, worktree: bool) {
        if self.synchronous {
            let layout = self.diff_layout;
            self.history.layout = layout;
            let history = &mut self.history;
            history.open_inspector(&self.repo, layout);
            if worktree {
                history.open_file(&self.repo, true);
            }
            if history.inspector.is_some() {
                self.focus = Focus::Inspector;
            }
            self.apply_view_options_to_inspector();
            return;
        }
        let Some(oid) = self.history.selected_commit().map(|commit| commit.oid.clone()) else {
            return;
        };
        self.history.layout = self.diff_layout;
        self.history.inspector = Some(crate::history::Inspector {
            oid: oid.clone(),
            detail: None,
            error: None,
            loading: true,
            selected: 0,
            offset: 0,
            patch: None,
        });
        self.focus = Focus::Inspector;
        self.read_inspector.generation += 1;
        let generation = self.read_inspector.generation;
        let repo = self.repo.clone();
        let tx = self.read_tx.clone();
        let wake = self.wake.clone();
        self.pending_reads += 1;
        std::thread::spawn(move || {
            let detail = repo.commit_detail(&oid).map_err(|err| err.to_string());
            let patch = match &detail {
                Ok(detail) => detail.files.first().map(|file| {
                    fetch_inspector_patch(&repo, &oid, &file.path, 1, detail.files.len(), worktree)
                }),
                Err(_) => None,
            };
            let _ = tx.send(ReadDone::Inspector { generation, oid, detail, patch });
            wake.notify();
        });
    }

    pub(super) fn open_inspector_file(&mut self, worktree: bool) {
        if self.synchronous {
            let history = &mut self.history;
            history.open_file(&self.repo, worktree);
            self.apply_view_options_to_inspector();
            return;
        }
        let Some(inspector) = self.history.inspector.as_ref() else {
            return;
        };
        let Some(detail) = inspector.detail.as_ref() else {
            return;
        };
        let Some(file) = detail.files.get(inspector.selected) else {
            if let Some(inspector) = self.history.inspector.as_mut() {
                inspector.patch = None;
            }
            return;
        };
        let oid = inspector.oid.clone();
        let path = file.path.clone();
        let position = inspector.selected + 1;
        let total = detail.files.len();
        self.read_inspector.generation += 1;
        let generation = self.read_inspector.generation;
        let repo = self.repo.clone();
        let tx = self.read_tx.clone();
        let wake = self.wake.clone();
        self.pending_reads += 1;
        std::thread::spawn(move || {
            let result = fetch_inspector_patch(&repo, &oid, &path, position, total, worktree);
            let _ = tx.send(ReadDone::InspectorPatch {
                generation,
                oid,
                path,
                result,
            });
            wake.notify();
        });
    }

    /// Flip between "what the commit changed" and "what applying it now would do".
    pub(super) fn toggle_inspector_side(&mut self) {
        let worktree = self
            .history
            .inspector
            .as_ref()
            .and_then(|inspector| inspector.patch.as_ref())
            .and_then(|patch| patch.subtitle.as_ref())
            .is_some_and(|subtitle| subtitle.contains("vs worktree"));
        self.open_inspector_file(!worktree);
    }

    pub(super) fn handle_inspector_search_key(&mut self, key: KeyEvent) -> bool {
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

    /// Apply a history filter typed into a prompt and reload asynchronously.
    pub(super) fn apply_history_filter(&mut self, kind: PromptKind, value: &str) {
        let value = value.trim();
        let optional = |text: &str| -> Option<String> {
            if text.is_empty() {
                None
            } else {
                Some(text.to_owned())
            }
        };
        match kind {
            PromptKind::Filter(kind) => self.history.set_filter_value(kind, value),
            PromptKind::FilterBranch => {
                self.history.filter.branch = optional(value);
            }
            PromptKind::FilterRange => {
                self.history.filter.range = optional(value);
            }
            PromptKind::FilterDate => {
                if value.is_empty() {
                    self.history.filter.since = None;
                    self.history.filter.until = None;
                } else if let Some((since, until)) = value.split_once("..") {
                    self.history.filter.since = optional(since.trim());
                    self.history.filter.until = optional(until.trim());
                } else {
                    self.history.filter.since = Some(value.to_owned());
                    self.history.filter.until = None;
                }
            }
            _ => {}
        }
        self.spawn_history_reload();
    }
}
