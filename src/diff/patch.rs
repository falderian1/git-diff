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

/// One hunk to include, optionally narrowed to a contiguous inclusive range of
/// line indexes into `Hunk::lines`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HunkSelection {
    pub hunk: usize,
    pub lines: Option<RangeInclusive<usize>>,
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
/// `start..=end` is the selection. It is widened forward until the next context
/// line because `git apply` treats a hunk without trailing context as anchored
/// at the end of the file (`match_end = !unidiff_zero && !trailing` in
/// apply.c), so a slice cut out of the middle of a file is only applicable when
/// at least one context line follows its last change. Widening does not change
/// what gets applied: an unselected addition is simply left out (dropping an
/// added line keeps both sides adjacent), and an unselected deletion becomes
/// context, which is exactly what it is for the file that is not changing.
fn render_plan(hunk: &Hunk, start: usize, end: usize) -> Vec<Rendered> {
    let mut plan = Vec::new();
    for index in start..=end {
        let marker = match hunk.lines[index].kind {
            LineKind::Context => ' ',
            LineKind::Del => '-',
            LineKind::Add => '+',
            // A marker line on its own carries no content; the emit loop below
            // re-attaches the markers that still apply to the truncated hunk.
            LineKind::NoNewline => continue,
        };
        plan.push(Rendered { index, marker });
    }

    let mut index = end + 1;
    while let Some(line) = hunk.lines.get(index) {
        match line.kind {
            LineKind::Add | LineKind::NoNewline => index += 1,
            LineKind::Del | LineKind::Context => {
                plan.push(Rendered { index, marker: ' ' });
                break;
            }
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
fn side_start(hunk: &Hunk, plan: &[Rendered], hunk_start: u32, old_side: bool) -> u32 {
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

/// Render one hunk, header included, for the inclusive line range `start..=end`.
///
/// `None` means the slice would not change the file (a selected addition that
/// only repeats a line the unselected deletion would have removed, for
/// instance). git rejects such a hunk outright, so it is dropped instead.
fn render_hunk(hunk: &Hunk, start: usize, end: usize) -> Option<String> {
    let plan = render_plan(hunk, start, end);
    let old_len = plan
        .iter()
        .filter(|item| side_of(item.marker, true))
        .count() as u32;
    let new_len = plan
        .iter()
        .filter(|item| side_of(item.marker, false))
        .count() as u32;
    let old_start = side_start(hunk, &plan, hunk.old_start, true);
    let new_start = side_start(hunk, &plan, hunk.new_start, false);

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
    if patch.binary {
        return Err(BuildError::Binary);
    }
    if selections.is_empty() {
        return Err(BuildError::Empty);
    }

    // Selections are merged per hunk: two selections inside one hunk still have
    // to travel as a single contiguous hunk (a patch cannot express two
    // disconnected slices of one hunk without inventing extra context), so the
    // smallest range covering both is what the person sees applied. The UI
    // produces one selection per hunk anyway — a click selects the whole hunk,
    // a drag selects one range — so merging only settles the edge case of
    // overlapping gestures and keeps the geometry honest.
    let mut spans: Vec<Option<(usize, usize)>> = vec![None; patch.hunks.len()];
    for selection in selections {
        let hunk = patch
            .hunks
            .get(selection.hunk)
            .ok_or(BuildError::NoSuchHunk(selection.hunk))?;
        let span = match &selection.lines {
            None => {
                if hunk.lines.is_empty() {
                    None
                } else {
                    Some((0, hunk.lines.len() - 1))
                }
            }
            Some(range) => {
                let (start, end) = (*range.start(), *range.end());
                if start > end || end >= hunk.lines.len() {
                    return Err(BuildError::BadRange {
                        hunk: selection.hunk,
                        lines: hunk.lines.len(),
                    });
                }
                Some((start, end))
            }
        };
        if let Some((start, end)) = span {
            let slot = &mut spans[selection.hunk];
            *slot = Some(match *slot {
                Some((known_start, known_end)) => (known_start.min(start), known_end.max(end)),
                None => (start, end),
            });
        }
    }

    let mut rendered: Vec<String> = Vec::new();
    for (index, hunk) in patch.hunks.iter().enumerate() {
        let Some((start, end)) = spans[index] else {
            continue;
        };
        // Context-only selections are a no-op for git, and a patch made of them
        // would either be rejected or rewrite nothing.
        let changes = hunk.lines[start..=end]
            .iter()
            .any(|line| matches!(line.kind, LineKind::Add | LineKind::Del));
        if !changes {
            continue;
        }
        if let Some(hunk) = render_hunk(hunk, start, end) {
            rendered.push(hunk);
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
    // an executable or a symlink must not come back as a plain file.
    let added = patch.change == Some(Change::Added);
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
