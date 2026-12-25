use super::*;

impl App {
    // ---- hunk and line staging ----------------------------------------

    /// The hunk under the cursor. A header counts, so `space` on the band works.
    pub(super) fn hunk_at_cursor(&self) -> Option<usize> {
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
    pub(super) fn selections_between(diff: &DiffState, from: usize, to: usize) -> Vec<HunkSelection> {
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
    pub(super) fn end_line_selection(&mut self) {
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

    pub(super) fn apply_selections(&mut self, selections: &[HunkSelection]) {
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

    pub(super) fn move_selection(&mut self, delta: isize) {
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
    pub(super) fn jump_group(&mut self, forward: bool) {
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

    pub(super) fn has_entries(&self, group: Group) -> bool {
        (0..self.rows.len()).any(|index| self.group_at(index) == Some(group))
    }

    pub(super) fn select_edge(&mut self, last: bool) {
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
}
