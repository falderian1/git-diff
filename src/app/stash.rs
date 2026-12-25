use super::*;

impl App {
    // ---- stash ---------------------------------------------------------

    pub(super) fn handle_stash_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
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
                self.apply_view_options_to_stash();
            }
            _ => return false,
        }
        true
    }

    pub(super) fn handle_peek_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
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

    pub(super) fn handle_scope_key(&mut self, key: KeyEvent) -> bool {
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
}
