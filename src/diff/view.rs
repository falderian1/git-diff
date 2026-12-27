//! Layout model: hunks → rows to draw.
//!
//! The model mirrors the VS Code diff editor: the whole file is present, and the
//! two views differ only in how a row is arranged.
//!
//! * **inline** — one column in file order, the way VS Code's default diff shows
//!   deleted and added lines one under the other.
//! * **split** — two columns, deleted lines paired against added ones, with
//!   filler rows where one side is longer.
//!
//! Neither view draws `@@` headers: VS Code does not, and with the full file in
//! hand the changed rows themselves are the landmarks (`n`/`p` jump between
//! them).
//!
//! Paired rows carry intra-line emphasis, computed once here so both views draw
//! exactly the same thing.

use std::ops::Range;
use std::sync::Arc;

use unicode_width::UnicodeWidthChar;

use crate::diff::unified::{FilePatch, Line, LineKind};
use crate::diff::word;

/// Above this many changed line pairs, intra-line emphasis is skipped: it costs
/// a character-level diff per pair, and a whole-file rewrite would spend
/// hundreds of milliseconds to underline everything anyway.
pub const MAX_EMPHASIS_PAIRS: usize = 2_000;

/// Emphasis for one line: `(old regions, new regions)`.
type LineEmphasis = Option<(Vec<Range<usize>>, Vec<Range<usize>>)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    /// Two columns, side by side — what VS Code opens by default and what this
    /// pane is a copy of.
    #[default]
    Split,
    /// One column, for terminals too narrow to show two.
    Inline,
}

impl Layout {
    pub const ALL: [Layout; 2] = [Layout::Inline, Layout::Split];

    pub fn next(self) -> Layout {
        match self {
            Layout::Inline => Layout::Split,
            Layout::Split => Layout::Inline,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Layout::Inline => "inline",
            Layout::Split => "split",
        }
    }

    pub fn two_columns(self) -> bool {
        matches!(self, Layout::Split)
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
    /// One visual line. `left` is the old side, `right` the new one; inline
    /// rows only ever fill `left` (or `right` for pure additions).
    Line {
        left: Option<Side>,
        right: Option<Side>,
    },
    /// A file-level note: binary, mode-only change, empty diff.
    Note(String),
}

impl Row {
    /// The line a cursor on this row refers to (left first: inline and delete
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

/// Which single column a split view collapses to when the patch only ever
/// touches one side: a new file has nothing to show on the left, and a deleted
/// file nothing on the right, so half the pane would be blank.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Left,
    Right,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Model {
    /// Which view this model was built for; the panel header names it.
    pub layout: Layout,
    pub rows: Vec<Row>,
    /// First row of every changed block, for `n`/`p`.
    pub hunks: Vec<usize>,
    /// Whether intra-line emphasis was computed. False once a hunk is bigger
    /// than `MAX_EMPHASIS_PAIRS`; the header says so rather than silently
    /// drawing plain lines.
    pub emphasized: bool,
    /// Set when a split model ends up with content on only one side, so the
    /// renderer can give that side the full width.
    pub single: Option<Pane>,
    /// Widest line in display columns, so sideways scrolling stops where the
    /// text does instead of drifting into an empty field.
    pub width: usize,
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
            Row::Note(text) => text.contains(needle),
        };

        (from..self.rows.len())
            .find(|index| matches(&self.rows[*index]))
            .or_else(|| (0..from.min(self.rows.len())).find(|index| matches(&self.rows[*index])))
    }

    /// Search backwards from `from`, wrapping once.
    pub fn find_back(&self, needle: &str, from: usize) -> Option<usize> {
        if needle.is_empty() || self.rows.is_empty() {
            return None;
        }
        let matches = |row: &Row| match row {
            Row::Line { left, right } => [left, right]
                .into_iter()
                .flatten()
                .any(|side| side.text.contains(needle)),
            Row::Note(text) => text.contains(needle),
        };
        let last = self.rows.len() - 1;
        let start = from.min(last);
        (0..=start)
            .rev()
            .find(|index| matches(&self.rows[*index]))
            .or_else(|| {
                (start + 1..=last)
                    .rev()
                    .find(|index| matches(&self.rows[*index]))
            })
    }
}

/// Build the rows for one view of a patch.
pub fn build(patch: &FilePatch, layout: Layout) -> Model {
    let mut model = build_rows(patch, layout);
    model.width = model
        .rows
        .iter()
        .filter_map(|row| match row {
            Row::Line { left, right } => Some([left, right]),
            Row::Note(_) => None,
        })
        .flatten()
        .flatten()
        .map(|side| display_width(&side.text))
        .max()
        .unwrap_or(0);
    model
}

/// Columns a line needs on screen: wide characters count twice and a tab is
/// the four spaces the renderer draws for it.
pub fn display_width(text: &str) -> usize {
    text.chars()
        .map(|ch| {
            if ch == '\t' {
                4
            } else {
                ch.width().unwrap_or(0)
            }
        })
        .sum()
}

fn build_rows(patch: &FilePatch, layout: Layout) -> Model {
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
        // Emphasis is computed per (deleted, added) pair; keyed by line index so
        // the inline view can look it up while walking in patch order.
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
            Layout::Inline => {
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
            Layout::Split => {
                build_split_rows(hunk_index, &hunk.lines, &pairs, &mut model);
            }
        }
    }

    if layout == Layout::Inline {
        model.emphasized = emphasized;
    }
    if layout == Layout::Split {
        // Context lines put a side on both columns, so this only fires for a
        // patch that is purely added or purely removed — a new or deleted file,
        // or an insertion in one hunk with no surviving context.
        let has_left = model
            .rows
            .iter()
            .any(|row| matches!(row, Row::Line { left: Some(_), .. }));
        let has_right = model
            .rows
            .iter()
            .any(|row| matches!(row, Row::Line { right: Some(_), .. }));
        model.single = match (has_left, has_right) {
            (false, true) => Some(Pane::Right),
            (true, false) => Some(Pane::Left),
            _ => None,
        };
    }
    model.hunks = change_blocks(&model.rows);
    model
}

/// Lines of unchanged context kept around each changed block when context is
/// folded. Enough to see the surrounding statement, not the whole file.
pub const FOLD_CONTEXT: usize = 3;

/// Collapse long runs of unchanged rows into one note row, keeping
/// [`FOLD_CONTEXT`] rows around every changed block. `hunks` is rebuilt for
/// the folded row list so `n`/`p` and search keep working.
pub fn fold_context(model: &mut Model, context: usize) {
    let total = model.rows.len();
    let mut keep = vec![false; total];
    let mut any = false;
    for (index, row) in model.rows.iter().enumerate() {
        if changed(row) {
            any = true;
            let start = index.saturating_sub(context);
            let end = (index + context + 1).min(total);
            for slot in keep.iter_mut().take(end).skip(start) {
                *slot = true;
            }
        }
    }
    if !any {
        return;
    }
    let mut rows: Vec<Row> = Vec::with_capacity(total);
    let mut index = 0;
    while index < total {
        if keep[index] {
            rows.push(model.rows[index].clone());
            index += 1;
            continue;
        }
        let start = index;
        while index < total && !keep[index] {
            index += 1;
        }
        let hidden = index - start;
        let first = model.rows[start].side().and_then(|side| side.no);
        let last = model.rows[index - 1].side().and_then(|side| side.no);
        let range = match (first, last) {
            (Some(a), Some(b)) if a == b => format!(" line {a}"),
            (Some(a), Some(b)) => format!(" lines {a}–{b}"),
            _ => String::new(),
        };
        rows.push(Row::Note(format!(
            "⋯ {hidden} unchanged{range} — f shows the whole file"
        )));
    }
    model.rows = rows;
    model.hunks = change_blocks(&model.rows);
}

/// Whether a row shows changed content, from either side.
fn changed(row: &Row) -> bool {
    match row {
        Row::Line { left, right } => [left, right]
            .into_iter()
            .flatten()
            .any(|side| matches!(side.kind, LineKind::Del | LineKind::Add)),
        Row::Note(_) => false,
    }
}

/// First row of every run of changed rows — what `n`/`p` jump between.
fn change_blocks(rows: &[Row]) -> Vec<usize> {
    let mut blocks = Vec::new();
    let mut previous = false;
    for (index, row) in rows.iter().enumerate() {
        let now = changed(row);
        if now && !previous {
            blocks.push(index);
        }
        previous = now;
    }
    blocks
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
    model.emphasized &= emphasize;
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

    const NEW_FILE: &str = "\
diff --git a/new.rs b/new.rs
new file mode 100644
--- /dev/null
+++ b/new.rs
@@ -0,0 +1,2 @@
+first
+second
";

    const GONE_FILE: &str = "\
diff --git a/gone.rs b/gone.rs
deleted file mode 100644
--- a/gone.rs
+++ /dev/null
@@ -1,2 +0,0 @@
-first
-second
";

    #[test]
    fn the_widest_line_sets_where_sideways_scrolling_stops() {
        // A tab is the four columns the renderer draws and a wide character
        // counts twice, so the model measures in display columns, not bytes.
        let patch = one(
            "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1,2 +1,2 @@\n-\twide 漢\n+short\n context\n",
        );
        let model = build(&patch, Layout::Inline);
        // A tab, `wide`, a space and one wide character: 4 + 4 + 1 + 2.
        assert_eq!(model.width, 11);
    }

    fn one(source: &str) -> FilePatch {
        unified::parse(source)
            .expect("fixture parses")
            .into_iter()
            .next()
            .expect("one file")
    }

    #[test]
    fn a_new_file_collapses_split_to_the_added_column() {
        let model = build(&one(NEW_FILE), Layout::Split);
        assert_eq!(model.single, Some(Pane::Right));
        // Nothing was invented on the left.
        assert!(
            model
                .rows
                .iter()
                .all(|row| matches!(row, Row::Line { left: None, .. })),
            "a new file has no old side: {:?}",
            model.rows
        );
    }

    #[test]
    fn a_deleted_file_collapses_split_to_the_old_column() {
        let model = build(&one(GONE_FILE), Layout::Split);
        assert_eq!(model.single, Some(Pane::Left));
    }

    #[test]
    fn a_modified_file_keeps_both_columns() {
        assert_eq!(model(Layout::Split).single, None);
        // Inline never splits, so it never collapses either.
        assert_eq!(model(Layout::Inline).single, None);
    }

    #[test]
    fn inline_shows_every_line_once() {
        let model = model(Layout::Inline);
        let lines: Vec<&Side> = model.rows.iter().filter_map(Row::side).collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(model.hunks, vec![1]);
        assert_eq!(lines[1].kind, LineKind::Del);
        assert_eq!(lines[2].kind, LineKind::Add);
    }

    #[test]
    fn inline_emphasis_lands_on_the_right_side() {
        let model = model(Layout::Inline);
        let del = model.rows[1].side().expect("del row");
        let add = model.rows[2].side().expect("add row");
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
    fn change_block_navigation_wraps() {
        let model = model(Layout::Inline);
        // context, -value, +another, context
        assert_eq!(model.hunks, vec![1]);
        assert_eq!(model.next_hunk(0), Some(1));
        assert_eq!(model.previous_hunk(3), Some(1));
        assert_eq!(model.previous_hunk(1), Some(1));
    }

    #[test]
    fn search_wraps_over_changed_and_unchanged_rows() {
        let model = model(Layout::Inline);
        let hit = model.find("another", 0).expect("should find");
        assert_eq!(model.rows[hit].kind(), Some(LineKind::Add));
        assert_eq!(model.find("no-such-token", 0), None);
    }

    #[test]
    fn binary_patch_becomes_a_note() {
        let patch = unified::parse(
            "diff --git a/a.png b/a.png\nindex 1..2 100644\nBinary files a/a.png and b/a.png differ\n",
        )
        .unwrap();
        let model = build(&patch[0], Layout::Inline);
        assert!(matches!(model.rows[0], Row::Note(_)));
    }

    #[test]
    fn two_separate_changes_are_two_blocks() {
        let patch = "\
diff --git a/x b/x
--- a/x
+++ b/x
@@ -1,2 +1,2 @@
-a
+b
 keep
@@ -10,2 +10,2 @@
-c
+d
";
        let files = unified::parse(patch).unwrap();
        let model = build(&files[0], Layout::Inline);
        // del, add, context, del, add — two blocks, five rows.
        assert_eq!(model.hunks, vec![0, 3]);
        assert_eq!(model.next_hunk(0), Some(3));
        assert_eq!(model.rows[model.hunks[0]].kind(), Some(LineKind::Del));
    }

    #[test]
    fn split_blocks_count_paired_rows_once() {
        let model = model(Layout::Split);
        assert_eq!(model.hunks, vec![1]);
    }
}
