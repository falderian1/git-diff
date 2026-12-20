//! Rebuilding `git apply` input from a *parsed* diff.
//!
//! The viewer lets a person stage, unstage or discard a whole hunk or a drag of
//! lines. The only way git understands that intent is a patch, so the selected
//! lines are re-emitted as a patch and handed to `git apply --cached`.
//!
//! This is the most dangerous code in the app: a hunk header that is off by one
//! does not fail loudly, it silently rewrites lines the person never selected.
//! Therefore the geometry is rebuilt from scratch instead of being copied from
//! the source hunk — the source header describes the *whole* hunk, while the
//! output may describe a slice of it.
//!
//! Two invariants drive the arithmetic below:
//!
//! * an old-side line is context or deletion, a new-side line is context or
//!   addition, and the counts in the header are exactly those per side;
//! * a hunk with no old-side lines is an insertion, whose `old_start` names the
//!   line *after* which the text is inserted (`-0,0` at the top of the file).

use std::fmt;
use std::ops::RangeInclusive;

use super::unified::{Change, FilePatch, Hunk, Line, LineKind};

/// One hunk to include, optionally narrowed to the line indexes into
/// `Hunk::lines` the person selected.
///
/// More than one range is normal: a split row carries a line of the old side
/// *and* a line of the new side, and a replacement walks the del-run and the
/// add-run in parallel, so row `k` of a 5×5 replacement is line `k` and `k + 5`.
/// Folding both into one `min..max` would rewrite everything between them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HunkSelection {
    pub hunk: usize,
    pub lines: Option<Vec<RangeInclusive<usize>>>,
}

#[derive(Debug)]
pub enum BuildError {
    /// A binary patch has no line structure we could narrow.
    Binary,
    NoSuchHunk(usize),
    /// Nothing selected that changes the file.
    Empty,
    BadRange {
        hunk: usize,
        lines: usize,
    },
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Binary => {
                f.write_str("this file is binary, so it cannot be changed one line at a time")
            }
            Self::NoSuchHunk(hunk) => write!(
                f,
                "there is no hunk {} in this diff",
                hunk.saturating_add(1)
            ),
            Self::Empty => f.write_str("nothing that changes the file was selected"),
            Self::BadRange { hunk, lines } => write!(
                f,
                "the selected lines are not inside hunk {} (it has {} lines)",
                hunk.saturating_add(1),
                lines
            ),
        }
    }
}

impl std::error::Error for BuildError {}

/// Format a path for a patch header, C-quoting it the way git does.
///
/// Unquoted headers end at the first space or tab, so a path containing either
/// (or a quote/backslash/newline/control character) has to be quoted; git apply
/// unquotes those headers itself.
fn quoted_path(prefix: &str, path: &str) -> String {
    let needs_quotes = path
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\\' | '"'));
    if !needs_quotes {
        return format!("{prefix}{path}");
    }

    let mut text = String::with_capacity(prefix.len() + path.len() + 2);
    text.push('"');
    text.push_str(prefix);
    for c in path.chars() {
        match c {
            '\\' => text.push_str("\\\\"),
            '"' => text.push_str("\\\""),
            '\t' => text.push_str("\\t"),
            '\n' => text.push_str("\\n"),
            '\r' => text.push_str("\\r"),
            // git quotes the remaining control characters as three-digit octal
            // escapes; all of them are single ASCII bytes, so the code point
            // and the byte value agree.
            c if c.is_control() => text.push_str(&format!("\\{:03o}", u32::from(c))),
            c => text.push(c),
        }
    }
    text.push('"');
    text
}

fn on_old_side(kind: LineKind) -> bool {
    matches!(kind, LineKind::Context | LineKind::Del)
}

fn on_new_side(kind: LineKind) -> bool {
    matches!(kind, LineKind::Context | LineKind::Add)
}

/// One line as it will appear in the output: the index it came from and the
/// prefix character it gets.
///
/// The prefix is not always derived from `LineKind`: an unselected deletion is
/// re-emitted as context, so the kind alone is not enough to describe the patch.
struct Rendered {
    index: usize,
    marker: char,
}

/// Choose the lines of `hunk` that go into the patch, in file order.
///
/// `ranges` are the selected line indexes; everything between them is filled in
/// as context, because a patch cannot express two disconnected slices of one
/// hunk. Filling rewrites nothing: of the two sides of an unselected change,
/// only the one the patch starts from is kept, and it is kept as context.
///
/// The selection is also widened forward until the next line the patch starts
/// from, because `git apply` treats a hunk without trailing context as anchored
/// at the end of the file (`match_end = !unidiff_zero && !trailing` in apply.c),
/// so a slice cut out of the middle of a file is only applicable when at least
/// one line of the patched file follows its last change.
fn render_plan(hunk: &Hunk, ranges: &[RangeInclusive<usize>], reverse: bool) -> Vec<Rendered> {
    let selected = |index: usize| ranges.iter().any(|range| range.contains(&index));
    let first = ranges.iter().map(|range| *range.start()).min().unwrap_or(0);
    let end = ranges.iter().map(|range| *range.end()).max().unwrap_or(0);

    let mut plan = Vec::new();
    for (index, line) in hunk.lines.iter().enumerate().take(end + 1).skip(first) {
        let kind = line.kind;
        let marker = if selected(index) {
            match kind {
                LineKind::Context => ' ',
                LineKind::Del => '-',
                LineKind::Add => '+',
                // A marker line on its own carries no content; the emit loop
                // below re-attaches the markers that still apply to the
                // truncated hunk.
                LineKind::NoNewline => continue,
            }
        } else {
            // Unselected: a line that is not changing anyway, so it keeps its
            // place on both sides. Which of the two changes that is depends on
            // the direction the patch will run in. Applied forwards, it turns
            // the content the diff was taken against into what is on disk: an
            // unselected deletion stays, an unselected addition is not there
            // yet. Applied in reverse the sides trade places, so the addition
            // stays and the line the deletion removed is the one that is gone.
            match kind {
                LineKind::Context => ' ',
                LineKind::Del if reverse => continue,
                LineKind::Add if !reverse => continue,
                LineKind::Del | LineKind::Add => ' ',
                LineKind::NoNewline => continue,
            }
        };
        plan.push(Rendered { index, marker });
    }

    let mut index = end + 1;
    while let Some(line) = hunk.lines.get(index) {
        let present = match line.kind {
            LineKind::Context => true,
            LineKind::Del => !reverse,
            LineKind::Add => reverse,
            LineKind::NoNewline => false,
        };
        if present {
            plan.push(Rendered { index, marker: ' ' });
            break;
        }
        index += 1;
    }

    // A patch that runs in reverse starts from the file on disk, and git refuses
    // a hunk that has no line of that file at all to match against. A slice that
    // ends up without one borrows the nearest line above it that the file has.
    if reverse && !plan.iter().any(|item| side_of(item.marker, false)) {
        let before = (0..first)
            .rev()
            .find(|index| on_new_side(hunk.lines[*index].kind));
        if let Some(index) = before {
            plan.insert(0, Rendered { index, marker: ' ' });
        }
    }

    plan
}

fn side_of(marker: char, old_side: bool) -> bool {
    if old_side {
        marker != '+'
    } else {
        marker != '-'
    }
}

/// The first line number the rendered patch covers on one side.
///
/// When the patch has no line on that side at all it is an insertion into that
/// side, so the number is the last line *before* the insertion point. Counting
/// the preceding lines instead of trusting a number keeps hand-written hunks
/// (whose lines carry no numbers) working, and at the top of the file the count
/// runs out at zero, which is where `@@ -0,0 …` comes from.
fn side_start(
    hunk: &Hunk,
    plan: &[Rendered],
    hunk_start: u32,
    old_side: bool,
    reverse: bool,
) -> u32 {
    // A patch that will be applied in reverse is numbered against the file on
    // disk on its new side, so its old side is the result: the file as it is,
    // minus the additions the patch takes out and plus the deletions it brings
    // back. Within one hunk both of those are counted line by line.
    if reverse && old_side {
        let Some(position) = plan.iter().position(|item| side_of(item.marker, true)) else {
            return hunk_start;
        };
        // The result is the file on disk minus the lines the patch takes out and
        // plus the ones it brings back, so the number is the position the line
        // has on disk, counted only over the lines that survive.
        let index = plan[position].index;
        let base = hunk.new_start.saturating_sub(1);
        let kept = hunk.lines[..index]
            .iter()
            .filter(|line| line.kind == LineKind::Context)
            .count() as u32;
        let restored = plan[..position]
            .iter()
            .filter(|item| item.marker == '-')
            .count() as u32;
        return base.saturating_add(kept).saturating_add(restored) + 1;
    }

    let number_of = |line: &Line| {
        if old_side { line.old_no } else { line.new_no }
    };
    let side_lines = |lines: &[Line]| {
        lines
            .iter()
            .filter(|line| {
                if old_side {
                    on_old_side(line.kind)
                } else {
                    on_new_side(line.kind)
                }
            })
            .count() as u32
    };

    if let Some(rendered) = plan.iter().find(|item| side_of(item.marker, old_side)) {
        let line = &hunk.lines[rendered.index];
        if let Some(number) = number_of(line) {
            return number;
        }
        // A hand-built hunk may carry no numbers; derive one from its position.
        return hunk_start.saturating_add(side_lines(&hunk.lines[..rendered.index]));
    }

    let first = plan.first().map_or(0, |item| item.index);
    hunk_start
        .saturating_add(side_lines(&hunk.lines[..first]))
        .saturating_sub(1)
}

/// Would the rendered slice append a line to a file whose last line has no
/// newline of its own?
///
/// Such a selection cannot be expressed as a diff: the newline that has to
/// separate the two lines only exists on the new side, so it can only be
/// introduced by deleting and re-adding the old last line. Emitting the slice
/// anyway makes git write the two lines glued together into one, which is
/// worse than doing nothing, so the slice is dropped instead.
fn glues_lines(hunk: &Hunk, plan: &[Rendered]) -> bool {
    let Some(last) = plan.last() else {
        return false;
    };
    let adds_without_newline = last.marker == '+'
        && hunk
            .lines
            .get(last.index + 1)
            .is_some_and(|next| next.kind == LineKind::NoNewline);
    if !adds_without_newline || plan.iter().any(|item| item.marker == '-') {
        return false;
    }

    // The old side ends without a newline when the hunk marks the line right
    // before the addition as end-of-file.
    hunk.lines[..last.index]
        .iter()
        .enumerate()
        .rev()
        .find(|(_, line)| line.kind != LineKind::NoNewline)
        .is_some_and(|(index, _)| {
            hunk.lines
                .get(index + 1)
                .is_some_and(|next| next.kind == LineKind::NoNewline)
        })
}

/// Render one hunk, header included, for the selected line `ranges`.
///
/// `None` means the slice would not change the file (a selected addition that
/// only repeats a line the unselected deletion would have removed, for
/// instance). git rejects such a hunk outright, so it is dropped instead.
fn render_hunk(hunk: &Hunk, ranges: &[RangeInclusive<usize>], reverse: bool) -> Option<String> {
    let plan = render_plan(hunk, ranges, reverse);
    let old_len = plan
        .iter()
        .filter(|item| side_of(item.marker, true))
        .count() as u32;
    let new_len = plan
        .iter()
        .filter(|item| side_of(item.marker, false))
        .count() as u32;
    let old_start = side_start(hunk, &plan, hunk.old_start, true, reverse);
    let new_start = side_start(hunk, &plan, hunk.new_start, false, reverse);

    let texts = |skip: char| -> Vec<&str> {
        plan.iter()
            .filter(|item| item.marker != skip)
            .map(|item| &*hunk.lines[item.index].text)
            .collect()
    };
    // `\ No newline at end of file` is emitted only after the last rendered
    // line, so that is the only place where it can express a change of its own.
    let trailing_marker = plan.last().is_some_and(|item| {
        hunk.lines
            .get(item.index + 1)
            .is_some_and(|next| next.kind == LineKind::NoNewline)
    });
    if !trailing_marker && texts('+') == texts('-') {
        return None;
    }
    if glues_lines(hunk, &plan) {
        return None;
    }

    let mut text = format!("@@ -{old_start},{old_len} +{new_start},{new_len} @@");
    if !hunk.section.is_empty() {
        text.push(' ');
        text.push_str(&hunk.section);
    }
    text.push('\n');

    for (position, item) in plan.iter().enumerate() {
        let line = &hunk.lines[item.index];
        text.push(item.marker);
        text.push_str(&line.text);
        text.push('\n');

        // `\ No newline at end of file` belongs to the line right before it
        // and says that line is the last one of the file on its own side. It
        // therefore travels with that line — git needs it to match a line at
        // end-of-file, and without it even a plain replacement of the last line
        // is refused. It is dropped only when the patch continues on the same
        // side, where the marker would contradict the patch itself.
        let side_continues = plan[position + 1..]
            .iter()
            .any(|later| later.marker == item.marker || later.marker == ' ' || item.marker == ' ');
        if !side_continues
            && let Some(next) = hunk.lines.get(item.index + 1)
            && next.kind == LineKind::NoNewline
        {
            text.push('\\');
            if !next.text.is_empty() {
                text.push(' ');
                text.push_str(&next.text);
            }
            text.push('\n');
        }
    }

    Some(text)
}

/// Build a patch that applies only the selected hunks/line ranges to the
/// content the diff was taken against. Selections may be in any order.
pub fn build(patch: &FilePatch, selections: &[HunkSelection]) -> Result<String, BuildError> {
    assemble(patch, selections, false)
}

/// Build the patch that undoes the selection.
///
/// It is still a plain patch from the content the diff was taken against to the
/// content on disk; what changes is which of the two sides an unselected change
/// is kept on. `git apply --reverse` then puts back what the selection took out
/// and takes out what it put back.
pub fn build_reverse(
    patch: &FilePatch,
    selections: &[HunkSelection],
) -> Result<String, BuildError> {
    assemble(patch, selections, true)
}

fn assemble(
    patch: &FilePatch,
    selections: &[HunkSelection],
    reverse: bool,
) -> Result<String, BuildError> {
    if patch.binary {
        return Err(BuildError::Binary);
    }
    if selections.is_empty() {
        return Err(BuildError::Empty);
    }

    // Selections are collected per hunk into the line ranges they cover: two
    // selections inside one hunk still travel as a single contiguous hunk (a
    // patch cannot express two disconnected slices of one hunk without filling
    // the gap with context), so the ranges are kept as they are and the gap is
    // rendered as context. Overlapping gestures simply select a line twice.
    let mut spans: Vec<Option<Vec<RangeInclusive<usize>>>> = vec![None; patch.hunks.len()];
    for selection in selections {
        let hunk = patch
            .hunks
            .get(selection.hunk)
            .ok_or(BuildError::NoSuchHunk(selection.hunk))?;
        let ranges = match &selection.lines {
            None => {
                if hunk.lines.is_empty() {
                    Vec::new()
                } else {
                    // `once` rather than `vec![0..=..]`: a single range in a
                    // literal reads like a mistake to clippy, and here the
                    // vector is the point.
                    std::iter::once(0..=hunk.lines.len() - 1).collect()
                }
            }
            Some(ranges) => ranges.clone(),
        };
        if ranges
            .iter()
            .any(|range| range.start() > range.end() || *range.end() >= hunk.lines.len())
        {
            return Err(BuildError::BadRange {
                hunk: selection.hunk,
                lines: hunk.lines.len(),
            });
        }
        if ranges.is_empty() {
            continue;
        }
        spans[selection.hunk]
            .get_or_insert_with(Vec::new)
            .extend(ranges);
    }

    let mut rendered: Vec<String> = Vec::new();
    for (index, hunk) in patch.hunks.iter().enumerate() {
        let Some(ranges) = spans[index].as_ref() else {
            continue;
        };
        // Context-only selections are a no-op for git, and a patch made of them
        // would either be rejected or rewrite nothing. They are dropped range by
        // range rather than span by span: a split-view drag selects the lines of
        // both sides of a context row, and that on its own changes nothing.
        let ranges: Vec<RangeInclusive<usize>> = ranges
            .iter()
            .filter(|range| {
                hunk.lines[*range.start()..=*range.end()]
                    .iter()
                    .any(|line| matches!(line.kind, LineKind::Add | LineKind::Del))
            })
            .cloned()
            .collect();
        if ranges.is_empty() {
            continue;
        }
        if let Some(hunk_text) = render_hunk(hunk, &ranges, reverse) {
            rendered.push(hunk_text);
        }
    }
    if rendered.is_empty() {
        return Err(BuildError::Empty);
    }

    let old_path = patch.old_path.as_deref().or(patch.new_path.as_deref());
    let new_path = patch.new_path.as_deref().or(patch.old_path.as_deref());
    let old_path = old_path.unwrap_or("");
    let new_path = new_path.unwrap_or("");

    let mut out = String::new();
    out.push_str(&format!(
        "diff --git {} {}\n",
        quoted_path("a/", old_path),
        quoted_path("b/", new_path)
    ));
    // Neither `--- /dev/null` nor `+++ /dev/null` is enough for git on its own:
    // a header whose two names differ is read as a rename (`dev/null => path`),
    // so the creation has to be announced explicitly, with the mode git picked —
    // an executable or a symlink must not come back as a plain file. A patch
    // applied in reverse creates nothing, though: it takes lines out of a file
    // that is already on disk, so it is named like any other patch.
    let added = patch.change == Some(Change::Added) && !reverse;
    if added {
        let mode = patch.mode.as_deref().unwrap_or("100644");
        out.push_str(&format!("new file mode {mode}\n"));
        out.push_str("--- /dev/null\n");
    } else {
        out.push_str(&format!("--- {}\n", quoted_path("a/", old_path)));
    }
    if patch.change == Some(Change::Deleted) {
        out.push_str("+++ /dev/null\n");
    } else {
        out.push_str(&format!("+++ {}\n", quoted_path("b/", new_path)));
    }
    for hunk in rendered {
        out.push_str(&hunk);
    }
    Ok(out)
}
