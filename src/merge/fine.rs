//! Per-line fine merge: pick and order individual lines from the three sides.
//!
//! A block-level [`Choice`](super::Choice) resolves a whole conflict at once.
//! When both sides contain lines worth keeping, this model collects every
//! candidate line from ours, base and theirs and records the order the user
//! picked them in. The order is the result: picking a line twice toggles it,
//! and moving it up/down interleaves it with the other side's lines.

use super::Choice;

/// Which side a candidate line came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FineSource {
    Ours,
    Base,
    Theirs,
}

impl FineSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ours => "ours",
            Self::Base => "base",
            Self::Theirs => "theirs",
        }
    }
}

/// One selectable line from one side of a conflict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FineLine {
    pub source: FineSource,
    pub text: String,
}

/// The line picker for one conflict block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FineMerge {
    pub lines: Vec<FineLine>,
    pub cursor: usize,
    /// Indices into `lines`, in result order.
    pub order: Vec<usize>,
}

impl FineMerge {
    pub fn for_conflict(conflict: &super::Conflict) -> Self {
        let mut lines = Vec::new();
        for text in &conflict.ours {
            lines.push(FineLine {
                source: FineSource::Ours,
                text: text.clone(),
            });
        }
        for text in &conflict.base {
            lines.push(FineLine {
                source: FineSource::Base,
                text: text.clone(),
            });
        }
        for text in &conflict.theirs {
            lines.push(FineLine {
                source: FineSource::Theirs,
                text: text.clone(),
            });
        }

        let initial = |sources: &[FineSource]| -> Vec<usize> {
            lines
                .iter()
                .enumerate()
                .filter(|(_, line)| sources.contains(&line.source))
                .map(|(index, _)| index)
                .collect()
        };

        let order = if let Some(custom) = &conflict.custom {
            let mut used = vec![false; lines.len()];
            let mut picked = Vec::with_capacity(custom.len());
            let mut matched = true;
            for wanted in custom {
                if let Some((index, _)) = lines
                    .iter()
                    .enumerate()
                    .find(|(index, line)| !used[*index] && line.text == *wanted)
                {
                    used[index] = true;
                    picked.push(index);
                } else {
                    matched = false;
                    break;
                }
            }
            if matched {
                picked
            } else {
                match conflict.choice {
                    Choice::Ours => initial(&[FineSource::Ours]),
                    Choice::Theirs => initial(&[FineSource::Theirs]),
                    Choice::Both => initial(&[FineSource::Ours, FineSource::Theirs]),
                    Choice::Base => initial(&[FineSource::Base]),
                    Choice::Neither | Choice::Unresolved => Vec::new(),
                }
            }
        } else {
            match conflict.choice {
                Choice::Ours => initial(&[FineSource::Ours]),
                Choice::Theirs => initial(&[FineSource::Theirs]),
                Choice::Both => initial(&[FineSource::Ours, FineSource::Theirs]),
                Choice::Base => initial(&[FineSource::Base]),
                Choice::Neither | Choice::Unresolved => Vec::new(),
            }
        };

        Self {
            lines,
            cursor: 0,
            order,
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        if self.lines.is_empty() {
            return;
        }
        self.cursor =
            (self.cursor as isize + delta).clamp(0, self.lines.len() as isize - 1) as usize;
    }

    pub fn set_edge(&mut self, bottom: bool) {
        if self.lines.is_empty() {
            return;
        }
        self.cursor = if bottom { self.lines.len() - 1 } else { 0 };
    }

    /// Pick or unpick the line under the cursor. Picking appends it to the
    /// result order, so successive picks interleave freely.
    pub fn toggle(&mut self) {
        if self.lines.get(self.cursor).is_none() {
            return;
        }
        if let Some(position) = self.order.iter().position(|&index| index == self.cursor) {
            self.order.remove(position);
        } else {
            self.order.push(self.cursor);
        }
    }

    /// Keep only lines from these sources, in candidate order.
    pub fn select_sources(&mut self, sources: &[FineSource]) {
        self.order = self
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| sources.contains(&line.source))
            .map(|(index, _)| index)
            .collect();
    }

    pub fn clear(&mut self) {
        self.order.clear();
    }

    /// Move the selected cursor line earlier or later in the result order.
    pub fn move_in_order(&mut self, delta: isize) {
        let Some(position) = self.order.iter().position(|&index| index == self.cursor) else {
            return;
        };
        let target = (position as isize + delta).clamp(0, self.order.len() as isize - 1) as usize;
        if target == position {
            return;
        }
        let line = self.order.remove(position);
        self.order.insert(target, line);
    }

    /// 1-based position in the result, or `None` when the line is not picked.
    pub fn order_position(&self, line_index: usize) -> Option<usize> {
        self.order
            .iter()
            .position(|&index| index == line_index)
            .map(|position| position + 1)
    }

    pub fn selected_lines(&self) -> Vec<String> {
        self.order
            .iter()
            .filter_map(|&index| self.lines.get(index))
            .map(|line| line.text.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::merge::{self, Block};

    fn conflict(choice: Choice) -> merge::Conflict {
        let mut file = merge::parse(
            "before\n<<<<<<< HEAD\nours one\nours two\n||||||| base\nbase one\n=======\ntheirs one\n>>>>>>> topic\nafter\n",
        );
        let block = file
            .blocks
            .iter()
            .position(|block| matches!(block, Block::Conflict(_)))
            .expect("conflict block");
        file.choose(block, choice);
        match &file.blocks[block] {
            Block::Conflict(conflict) => conflict.clone(),
            Block::Common(_) => unreachable!("conflict block"),
        }
    }

    #[test]
    fn initial_selection_follows_the_block_choice() {
        assert_eq!(
            FineMerge::for_conflict(&conflict(Choice::Ours)).selected_lines(),
            ["ours one", "ours two"]
        );
        assert_eq!(
            FineMerge::for_conflict(&conflict(Choice::Theirs)).selected_lines(),
            ["theirs one"]
        );
        assert_eq!(
            FineMerge::for_conflict(&conflict(Choice::Both)).selected_lines(),
            ["ours one", "ours two", "theirs one"]
        );
        assert_eq!(
            FineMerge::for_conflict(&conflict(Choice::Base)).selected_lines(),
            ["base one"]
        );
        assert!(
            FineMerge::for_conflict(&conflict(Choice::Neither))
                .selected_lines()
                .is_empty()
        );
        assert!(
            FineMerge::for_conflict(&conflict(Choice::Unresolved))
                .selected_lines()
                .is_empty()
        );
    }

    #[test]
    fn toggling_picks_lines_in_interleaved_order() {
        let mut fine = FineMerge::for_conflict(&conflict(Choice::Neither));
        let theirs = fine
            .lines
            .iter()
            .position(|line| line.source == FineSource::Theirs)
            .expect("theirs line");
        fine.cursor = theirs;
        fine.toggle();
        fine.cursor = 0;
        fine.toggle();
        assert_eq!(fine.selected_lines(), ["theirs one", "ours one"]);
        assert_eq!(fine.order_position(theirs), Some(1));
        // Toggling again removes the line.
        fine.toggle();
        assert_eq!(fine.selected_lines(), ["theirs one"]);
    }

    #[test]
    fn moving_a_picked_line_reorders_the_result() {
        let mut fine = FineMerge::for_conflict(&conflict(Choice::Both));
        assert_eq!(
            fine.selected_lines(),
            ["ours one", "ours two", "theirs one"]
        );
        fine.cursor = 0;
        fine.move_in_order(2);
        assert_eq!(
            fine.selected_lines(),
            ["ours two", "theirs one", "ours one"]
        );
    }

    #[test]
    fn selecting_sources_replaces_the_picks() {
        let mut fine = FineMerge::for_conflict(&conflict(Choice::Both));
        fine.select_sources(&[FineSource::Base]);
        assert_eq!(fine.selected_lines(), ["base one"]);
        fine.select_sources(&[FineSource::Ours, FineSource::Theirs]);
        assert_eq!(
            fine.selected_lines(),
            ["ours one", "ours two", "theirs one"]
        );
        fine.clear();
        assert!(fine.selected_lines().is_empty());
    }

    #[test]
    fn custom_lines_round_trip_into_the_picker() {
        let mut conflict = conflict(Choice::Neither);
        conflict.choice = Choice::Unresolved;
        conflict.custom = Some(vec!["theirs one".to_owned(), "ours two".to_owned()]);
        let fine = FineMerge::for_conflict(&conflict);
        assert_eq!(fine.selected_lines(), ["theirs one", "ours two"]);
    }
}
