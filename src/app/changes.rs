use super::*;

impl App {
    pub(super) fn handle_worktree_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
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
                self.spawn_refresh(false);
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
            KeyCode::Char(']') => self.next_changed_file(1),
            KeyCode::Char('[') => self.next_changed_file(-1),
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
    pub(super) fn jump_edge(&mut self, end: bool) {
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

    pub(super) fn toggle_diff_fold(&mut self) {
        if let Some(diff) = self.active_diff_mut() {
            diff.toggle_fold();
        }
    }

    pub(super) fn toggle_diff_wrap(&mut self) {
        if let Some(diff) = self.active_diff_mut() {
            diff.wrap_lines = !diff.wrap_lines;
            diff.pan = 0;
        }
    }

    pub(super) fn handle_diff_key(&mut self, key: KeyEvent, ctrl: bool) -> bool {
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
            KeyCode::Char('y') => self.copy_diff_line(),
            KeyCode::Char('Y') => self.copy_diff_patch(),
            KeyCode::Char('P') => self.copy_diff_path(),
            KeyCode::Char(']') => self.next_changed_file(1),
            KeyCode::Char('[') => self.next_changed_file(-1),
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
    pub(super) fn page_height(&self) -> usize {
        self.screen_height.saturating_sub(5).max(3)
    }

    /// Text columns the patch pane last had, for half-screen sideways steps.
    pub(super) fn page_width(&self) -> usize {
        self.active_diff().map_or(40, |diff| diff.text_room).max(1)
    }

    pub(super) fn diff_page(&mut self, pages: isize) {
        let height = self.page_height();
        if let Some(diff) = self.active_diff_mut() {
            diff.page_by(pages, height);
        }
    }

    /// Half a screen down (`1`) or up (`-1`), cursor and text together.
    pub(super) fn diff_half(&mut self, direction: isize) {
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

    pub(super) fn diff_move(&mut self, delta: isize) {
        if let Some(diff) = self.active_diff_mut() {
            diff.move_row(delta);
        }
    }

    pub(super) fn diff_jump(&mut self, row: usize) {
        if let Some(diff) = self.active_diff_mut() {
            diff.jump_to(row);
        }
    }

    /// Sideways scroll of whichever patch has the keys: the file in Changes,
    /// the commit patch in the inspector, the file in a stash peek.
    pub(super) fn diff_scroll(&mut self, delta: isize) {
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

    pub(super) fn diff_scroll_start(&mut self) {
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

    /// Step to the next (`1`) or previous (`-1`) file row without opening the
    /// patch into keyboard focus; wraps around.
    pub(super) fn next_changed_file(&mut self, direction: isize) {
        if self.place != Place::Changes {
            return;
        }
        let files: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| matches!(row, Row::Entry { .. }).then_some(index))
            .collect();
        if files.is_empty() {
            return;
        }
        let position = files.iter().position(|&index| index == self.selected);
        let next = match (position, direction >= 0) {
            (Some(position), true) => (position + 1) % files.len(),
            (Some(position), false) => (position + files.len() - 1) % files.len(),
            (None, true) => 0,
            (None, false) => files.len() - 1,
        };
        self.selected = files[next];
        self.keep_cursor_visible();
        self.preview_selected();
    }

    pub(crate) fn copy_diff_line(&mut self) {
        let Some(text) = self.active_diff().and_then(DiffState::cursor_text) else {
            self.notice = Some("no patch line under the cursor".to_owned());
            return;
        };
        self.copy_text(&text, "the line");
    }

    pub(crate) fn copy_diff_patch(&mut self) {
        let Some(text) = self.active_diff().map(|diff| diff.patch.to_unified()) else {
            self.notice = Some("no patch in the pane — press enter on a file".to_owned());
            return;
        };
        self.copy_text(&text, "the patch");
    }

    pub(super) fn copy_diff_path(&mut self) {
        let Some(path) = self.active_diff().map(|diff| diff.path.clone()) else {
            self.notice = Some("no patch in the pane — press enter on a file".to_owned());
            return;
        };
        self.copy_text(&path, "the path");
    }

    pub(super) fn diff_next(&mut self) {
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

    pub(super) fn diff_previous_hunk(&mut self) {
        let Some(diff) = self.active_diff_mut() else {
            return;
        };
        if let Some(row) = diff.model.previous_hunk(diff.row.saturating_sub(1)) {
            diff.jump_to_top(row, HUNK_LEAD);
        }
    }

    pub(super) fn handle_search_key(&mut self, key: KeyEvent) -> bool {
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
}
