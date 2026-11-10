//! Layout model: hunks → rows to draw.
//!
//! One model serves all three views, because they differ only in which side of
//! a row is shown:
//!
//! * **stacked** — unified: every line once, in patch order.
//! * **split** — hunk rows only, deleted lines paired against added ones with
//!   fillers where one side is longer.
//! * **aligned** — the same as split, but the patch was fetched with a huge
//!   context, so unchanged runs appear too.
//!
//! Paired rows carry intra-line emphasis, computed once here so both views draw
//! exactly the same thing.

use std::ops::Range;
use std::sync::Arc;

use crate::diff::unified::{FilePatch, Line, LineKind};
use crate::diff::word;

/// Above this many changed line pairs, intra-line emphasis is skipped: it costs
/// a character-level diff per pair, and a whole-file rewrite would spend
/// hundreds of milliseconds to underline everything anyway.
pub const MAX_EMPHASIS_PAIRS: usize = 2_000;

/// Emphasis for one line: `(old regions, new regions)`.
type LineEmphasis = Option<(Vec<Range<usize>>, Vec<Range<usize>>)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    #[default]
    Stacked,
    Split,
    Aligned,
}

impl Layout {
    pub const ALL: [Layout; 3] = [Layout::Stacked, Layout::Split, Layout::Aligned];

    pub fn next(self) -> Layout {
        match self {
            Layout::Stacked => Layout::Split,
            Layout::Split => Layout::Aligned,
            Layout::Aligned => Layout::Stacked,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Layout::Stacked => "stacked",
            Layout::Split => "split",
            Layout::Aligned => "aligned",
        }
    }

    /// Split and aligned share one scroll offset and one horizontal pan.
    pub fn two_columns(self) -> bool {
        !matches!(self, Layout::Stacked)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Side {
    pub no: Option<u32>,
    pub text: Arc<str>,
    pub kind: LineKind,
    pub emphasis: Vec<Range<usize>>,
    /// `(hunk, line)` in the patch, so the renderer can look up syntax colours
    /// without copying them into every row.
    pub source: (usize, usize),
}

impl Side {
    fn new(line: &Line, hunk: usize, index: usize) -> Side {
        Side {
            no: line.old_no.or(line.new_no),
            text: line.text.clone(),
            kind: line.kind,
            emphasis: Vec::new(),
            source: (hunk, index),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// A hunk header, drawn as a reversed band. `index` is the hunk number.
    Header { index: usize, text: String },
    /// One visual line. `left` is the old side, `right` the new one; stacked
    /// rows only ever fill `left` (or `right` for pure additions).
    Line {
        left: Option<Side>,
        right: Option<Side>,
    },
    /// A file-level note: binary, mode-only change, empty diff.
    Note(String),
}

impl Row {
    /// The line a cursor on this row refers to (left first: stacked and delete
    /// rows live there, additions live on the right).
    pub fn side(&self) -> Option<&Side> {
        match self {
            Row::Line { left, right } => left.as_ref().or(right.as_ref()),
            _ => None,
        }
    }

    pub fn kind(&self) -> Option<LineKind> {
        self.side().map(|side| side.kind)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Model {
    /// Which view this model was built for; the panel header names it.
    pub layout: Layout,
    pub rows: Vec<Row>,
    /// Row indexes of hunk headers, for `n`/`p`.
    pub hunks: Vec<usize>,
    /// Whether intra-line emphasis was computed. False once a hunk is bigger
    /// than `MAX_EMPHASIS_PAIRS`; the header says so rather than silently
    /// drawing plain lines.
    pub emphasized: bool,
}

impl Model {
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// The first row that is actual content, skipping a leading header.
    pub fn first_content_row(&self) -> usize {
        self.rows
            .iter()
            .position(|row| matches!(row, Row::Line { .. } | Row::Note(_)))
            .unwrap_or(0)
    }

    /// Next hunk header after `row`, wrapping to the first one.
    pub fn next_hunk(&self, row: usize) -> Option<usize> {
        self.hunks
            .iter()
            .copied()
            .find(|index| *index > row)
            .or_else(|| self.hunks.first().copied())
    }

    /// Previous hunk header before `row`, wrapping to the last one.
    pub fn previous_hunk(&self, row: usize) -> Option<usize> {
        self.hunks
            .iter()
            .copied()
            .rev()
            .find(|index| *index < row)
            .or_else(|| self.hunks.last().copied())
    }

    /// Search for `needle` from `from`, wrapping once.
    pub fn find(&self, needle: &str, from: usize) -> Option<usize> {
        if needle.is_empty() {
            return None;
        }
        let matches = |row: &Row| match row {
            Row::Line { left, right } => [left, right]
                .into_iter()
                .flatten()
                .any(|side| side.text.contains(needle)),
            Row::Header { text, .. } => text.contains(needle),
            Row::Note(text) => text.contains(needle),
        };

        (from..self.rows.len())
            .find(|index| matches(&self.rows[*index]))
            .or_else(|| (0..from.min(self.rows.len())).find(|index| matches(&self.rows[*index])))
    }
}

/// Build the rows for one view of a patch.
pub fn build(patch: &FilePatch, layout: Layout) -> Model {
    let mut model = Model {
        layout,
        ..Model::default()
    };

    if patch.binary {
        model
            .rows
            .push(Row::Note("binary file — no textual diff".to_owned()));
        return model;
    }
    if patch.hunks.is_empty() {
        model.rows.push(Row::Note(match patch.change {
            Some(crate::diff::unified::Change::Added) => "new empty file".to_owned(),
            Some(crate::diff::unified::Change::Deleted) => "file deleted".to_owned(),
            _ => "no textual changes (mode, rename or metadata only)".to_owned(),
        }));
        return model;
    }

    let mut emphasized = true;
    for (hunk_index, hunk) in patch.hunks.iter().enumerate() {
        model.hunks.push(model.rows.len());
        model.rows.push(Row::Header {
            index: hunk_index,
            text: hunk.header(),
        });

        // Emphasis is computed per (deleted, added) pair; keyed by line index so
        // the stacked view can look it up while walking in patch order.
        let mut emphasis: Vec<LineEmphasis> = vec![None; hunk.lines.len()];
        let pairs = pair_runs(&hunk.lines);
        if pairs.len() <= MAX_EMPHASIS_PAIRS {
            for (del, add) in &pairs {
                let (old_regions, new_regions) =
                    word::emphasis(&hunk.lines[*del].text, &hunk.lines[*add].text);
                emphasis[*del] = Some((old_regions.clone(), new_regions.clone()));
                emphasis[*add] = Some((old_regions, new_regions));
            }
        } else {
            emphasized = false;
        }

        match layout {
            Layout::Stacked => {
                for (line_index, line) in hunk.lines.iter().enumerate() {
                    if line.kind == LineKind::NoNewline {
                        continue;
                    }
                    let mut side = Side::new(line, hunk_index, line_index);
                    if let Some((old_regions, new_regions)) = &emphasis[line_index] {
                        side.emphasis = match line.kind {
                            LineKind::Del => old_regions.clone(),
                            LineKind::Add => new_regions.clone(),
                            _ => Vec::new(),
                        };
                    }
                    model.rows.push(Row::Line {
                        left: Some(side),
                        right: None,
                    });
                }
            }
            Layout::Split | Layout::Aligned => {
                build_split_rows(hunk_index, &hunk.lines, &pairs, &mut model);
            }
        }
    }

    if layout == Layout::Stacked {
        model.emphasized = emphasized;
    }
    model
}

/// Indexes of `(deleted, added)` line pairs inside one hunk.
///
/// A run of deletions followed by a run of additions is paired by position:
/// the n-th deleted line against the n-th added one. That is what git's own
/// word-diff does, and it reads correctly for the edits people actually make.
fn pair_runs(lines: &[Line]) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        if lines[index].kind != LineKind::Del {
            index += 1;
            continue;
        }
        let del_start = index;
        while index < lines.len() && lines[index].kind == LineKind::Del {
            index += 1;
        }
        let del_end = index;
        let add_start = index;
        while index < lines.len() && lines[index].kind == LineKind::Add {
            index += 1;
        }
        let add_end = index;

        let del_len = del_end - del_start;
        let add_len = add_end - add_start;
        for offset in 0..del_len.min(add_len) {
            pairs.push((del_start + offset, add_start + offset));
        }
    }
    pairs
}

fn build_split_rows(hunk: usize, lines: &[Line], pairs: &[(usize, usize)], model: &mut Model) {
    let mut emphasis: Vec<LineEmphasis> = vec![None; lines.len()];
    let emphasize = pairs.len() <= MAX_EMPHASIS_PAIRS;
    model.emphasized = emphasize;
    if emphasize {
        for (del, add) in pairs {
            let (old_regions, new_regions) = word::emphasis(&lines[*del].text, &lines[*add].text);
            emphasis[*del] = Some((old_regions.clone(), new_regions.clone()));
            emphasis[*add] = Some((old_regions, new_regions));
        }
    }

    let mut index = 0;
    while index < lines.len() {
        match lines[index].kind {
            LineKind::NoNewline => {
                index += 1;
            }
            LineKind::Context => {
                let side = Side::new(&lines[index], hunk, index);
                model.rows.push(Row::Line {
                    left: Some(side.clone()),
                    right: Some(side),
                });
                index += 1;
            }
            LineKind::Del | LineKind::Add => {
                // Walk a del-run and the add-run that follows it side by side.
                let del_start = index;
                while index < lines.len() && lines[index].kind == LineKind::Del {
                    index += 1;
                }
                let del_end = index;
                let add_start = index;
                while index < lines.len() && lines[index].kind == LineKind::Add {
                    index += 1;
                }
                let add_end = index;

                let rows = (del_end - del_start).max(add_end - add_start);
                for offset in 0..rows {
                    let left = del_start + offset;
                    let right = add_start + offset;
                    let left = (left < del_end).then(|| {
                        let mut side = Side::new(&lines[left], hunk, left);
                        side.emphasis = emphasis[left]
                            .as_ref()
                            .map(|(old, _)| old.clone())
                            .unwrap_or_default();
                        side
                    });
                    let right = (right < add_end).then(|| {
                        let mut side = Side::new(&lines[right], hunk, right);
                        side.emphasis = emphasis[right]
                            .as_ref()
                            .map(|(_, new)| new.clone())
                            .unwrap_or_default();
                        side
                    });
                    model.rows.push(Row::Line { left, right });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::unified;

    const PATCH: &str = "\
diff --git a/x.rs b/x.rs
--- a/x.rs
+++ b/x.rs
@@ -1,3 +1,3 @@
 fn main() {
-    let value = 1;
+    let another = 1;
 }
diff --git a/y.rs b/y.rs
--- a/y.rs
+++ b/y.rs
@@ -1 +1,3 @@
-a
+b
+c
+d
";

    fn model(layout: Layout) -> Model {
        let files = unified::parse(PATCH).expect("fixture parses");
        build(&files[0], layout)
    }

    #[test]
    fn stacked_shows_every_line_once() {
        let model = model(Layout::Stacked);
        let lines: Vec<&Side> = model.rows.iter().filter_map(Row::side).collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(model.hunks, vec![0]);
        assert_eq!(lines[1].kind, LineKind::Del);
        assert_eq!(lines[2].kind, LineKind::Add);
    }

    #[test]
    fn stacked_emphasis_lands_on_the_right_side() {
        let model = model(Layout::Stacked);
        let del = model.rows[2].side().expect("del row");
        let add = model.rows[3].side().expect("add row");
        assert_eq!(&del.text[del.emphasis[0].clone()], "value");
        assert_eq!(&add.text[add.emphasis[0].clone()], "another");
    }

    #[test]
    fn split_pairs_deletions_with_additions() {
        let model = model(Layout::Split);
        let paired: Vec<(&Option<Side>, &Option<Side>)> = model
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::Line { left, right } => Some((left, right)),
                _ => None,
            })
            .collect();
        // context, del/add pair, context
        assert_eq!(paired.len(), 3);
        assert!(paired[0].0.is_some() && paired[0].1.is_some());
        assert!(paired[1].0.is_some() && paired[1].1.is_some());
    }

    #[test]
    fn split_fills_the_shorter_side() {
        let files = unified::parse(PATCH).unwrap();
        let model = build(&files[1], Layout::Split);
        // -a vs +b +c +d: one row with both sides, then two fillers on the left
        let rows: Vec<&Row> = model
            .rows
            .iter()
            .filter(|row| matches!(row, Row::Line { .. }))
            .collect();
        assert_eq!(rows.len(), 3);
        match rows[1] {
            Row::Line { left, right } => {
                assert!(left.is_none(), "filler expected on the left");
                assert!(right.is_some());
            }
            _ => panic!("expected a line row"),
        }
    }

    #[test]
    fn hunk_navigation_wraps() {
        let model = model(Layout::Stacked);
        assert_eq!(model.next_hunk(0), Some(0));
        assert_eq!(model.previous_hunk(0), Some(0));
    }

    #[test]
    fn search_wraps_and_skips_headers() {
        let model = model(Layout::Stacked);
        let hit = model.find("another", 0).expect("should find");
        assert!(hit > 0);
        assert_eq!(model.find("no-such-token", 0), None);
    }

    #[test]
    fn binary_patch_becomes_a_note() {
        let patch = unified::parse(
            "diff --git a/a.png b/a.png\nindex 1..2 100644\nBinary files a/a.png and b/a.png differ\n",
        )
        .unwrap();
        let model = build(&patch[0], Layout::Stacked);
        assert!(matches!(model.rows[0], Row::Note(_)));
    }

    #[test]
    fn hunk_headers_are_recorded_for_navigation() {
        let patch = "\
diff --git a/x b/x
--- a/x
+++ b/x
@@ -1 +1 @@
-a
+b
@@ -10 +10 @@
-c
+d
";
        let files = unified::parse(patch).unwrap();
        let model = build(&files[0], Layout::Stacked);
        assert_eq!(model.hunks.len(), 2);
        assert_eq!(model.next_hunk(0), Some(model.hunks[1]));
    }
}
