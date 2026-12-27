//! Git conflict markers, parsed and resolved without touching git.
//!
//! The resolver's whole job is a pure function of one string: a worktree file
//! with `<<<<<<<` blocks goes in, a file with the user's decisions goes out.
//! Keeping that here — no `std::fs`, no `Command` — makes it cheap to test and
//! impossible to corrupt a repository by accident; the caller owns the write.
//!
//! Two decisions the UI has to know about:
//!
//! * An unterminated block (`<<<<<<<` with no matching `>>>>>>>`) is not an
//!   error: git would have refused to produce it, so we cannot know what the
//!   author meant, and guessing would lose text. Its marker line is returned as
//!   ordinary [`Block::Common`] text, so the file still round-trips through
//!   [`File::render`] byte-for-byte; the block simply is not resolvable.
//! * `Both` is ours then theirs, matching `git merge-file --union`, so a union
//!   resolution of two append-only sides reads in history order rather than
//!   reversing the incoming side.
//!
//! Labels come from the first conflict in the file (`git merge` writes the same
//! label on every block). A file hand-edited into per-block labels still
//! resolves correctly, but its unresolved text normalises to the first labels.

use serde::{Deserialize, Serialize};

pub mod fine;
pub mod recipes;
pub mod result;

pub use fine::{FineLine, FineMerge, FineSource};
pub use result::ResultEditor;

/// What one conflict block should resolve to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Choice {
    Unresolved,
    Ours,
    Theirs,
    Both,
    Neither,
    Base,
}

impl Choice {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unresolved => "unresolved",
            Self::Ours => "ours",
            Self::Theirs => "theirs",
            Self::Both => "both",
            Self::Neither => "neither",
            Self::Base => "base",
        }
    }

    pub fn key(self) -> char {
        match self {
            Self::Unresolved => 'u',
            Self::Ours => 'o',
            Self::Theirs => 't',
            Self::Both => 'b',
            Self::Neither => 'x',
            Self::Base => 'r',
        }
    }
}

/// How the file ended its lines: preserved verbatim when the result is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eol {
    Lf,
    Crlf,
    /// Both endings occur. Lines carry their own `\r`, so none is normalised.
    Mixed,
}

impl Eol {
    fn as_str(self) -> &'static str {
        match self {
            Self::Lf | Self::Mixed => "\n",
            Self::Crlf => "\r\n",
        }
    }
}

/// One conflict: the three sides and what the user decided.
#[derive(Debug, Clone)]
pub struct Conflict {
    pub ours: Vec<String>,
    pub base: Vec<String>,
    pub theirs: Vec<String>,
    /// False for the two-way `<<<<<<<` / `=======` form, which carries no base.
    pub has_base: bool,
    pub choice: Choice,
    /// Per-line override chosen with the fine merge picker. `Some` resolves
    /// the block even when `choice` is `Unresolved`, and the lines render in
    /// this exact order.
    pub custom: Option<Vec<String>>,
    /// 0-based line in the file where the block began, for the UI.
    pub start: usize,
}

impl Conflict {
    pub fn is_unresolved(&self) -> bool {
        self.choice == Choice::Unresolved && self.custom.is_none()
    }

    /// The lines this conflict contributes to the result. Unresolved blocks
    /// contribute none: their marker frame is emitted by `render_inner`.
    pub fn resolved_lines(&self) -> Vec<&str> {
        if let Some(custom) = &self.custom {
            return custom.iter().map(String::as_str).collect();
        }
        chosen_lines(self)
    }
}

#[derive(Debug, Clone)]
pub enum Block {
    Common(Vec<String>),
    Conflict(Conflict),
}

#[derive(Debug, Clone)]
pub struct File {
    /// Never empty: a file without conflicts (including an empty one) is a
    /// single [`Block::Common`], so callers can always index block 0.
    pub blocks: Vec<Block>,
    pub eol: Eol,
    /// Text after `<<<<<<< `, usually `HEAD` or a branch name.
    pub ours_label: String,
    /// Text after `>>>>>>> `
    pub theirs_label: String,
    /// Text after `||||||| `; empty when no block had a base section. Kept so
    /// an unresolved diff3 block can be re-emitted exactly as parsed.
    pub base_label: String,
    /// Whether the input ended with a newline. `render` never invents one.
    pub trailing_newline: bool,
    /// Which of the first conflict's marker lines were CRLF (start, base,
    /// separator, end), so a Mixed file re-emits them exactly as parsed.
    marker_crlf: [bool; 4],
}

const START_MARKER: &str = "<<<<<<<";
const BASE_MARKER: &str = "|||||||";
const SEPARATOR: &str = "=======";
const END_MARKER: &str = ">>>>>>>";

pub fn parse(text: &str) -> File {
    let (lines, eol, trailing_newline) = split_lines(text);

    let mut blocks: Vec<Block> = Vec::new();
    let mut common: Vec<String> = Vec::new();
    let mut ours_label = String::new();
    let mut theirs_label = String::new();
    let mut base_label = String::new();
    let mut marker_crlf = [false; 4];
    let mut labels_taken = false;

    let mut index = 0;
    while index < lines.len() {
        // `parse_conflict` returns `None` for any line that is not a start
        // marker, so there is no separate lookahead here.
        if let Some(parsed) = parse_conflict(&lines, index) {
            if !labels_taken {
                labels_taken = true;
                ours_label.clone_from(&parsed.start_label);
                theirs_label.clone_from(&parsed.end_label);
                marker_crlf = parsed.marker_crlf;
            }
            if base_label.is_empty() && parsed.has_base {
                base_label.clone_from(&parsed.base_label);
            }
            if !common.is_empty() {
                blocks.push(Block::Common(std::mem::take(&mut common)));
            }
            blocks.push(Block::Conflict(Conflict {
                ours: parsed.ours,
                base: parsed.base,
                theirs: parsed.theirs,
                has_base: parsed.has_base,
                choice: Choice::Unresolved,
                custom: None,
                start: index,
            }));
            index = parsed.next;
            continue;
        }
        common.push(lines[index].clone());
        index += 1;
    }

    // The invariant "blocks is never empty" is what lets the UI index block 0
    // for an empty or conflict-only file; a trailing empty Common after a
    // conflict would be noise instead.
    if !common.is_empty() || blocks.is_empty() {
        blocks.push(Block::Common(common));
    }
    File {
        blocks,
        eol,
        ours_label,
        theirs_label,
        base_label,
        trailing_newline,
        marker_crlf,
    }
}

/// Split the input into lines while remembering the two things `render` needs
/// to be byte-exact: which endings appeared, and whether the last line had one
/// at all. `\r` stays in the content; comparisons strip it at the marker only,
/// so a Mixed file can be re-emitted verbatim.
fn split_lines(text: &str) -> (Vec<String>, Eol, bool) {
    let mut lines = Vec::new();
    let mut eol: Option<Eol> = None;
    let mut trailing_newline = false;

    for piece in text.split_inclusive('\n') {
        let (content, ended) = match piece.strip_suffix('\n') {
            Some(rest) => (rest, true),
            None => (piece, false),
        };
        if ended {
            let line_eol = if content.ends_with('\r') {
                Eol::Crlf
            } else {
                Eol::Lf
            };
            match eol {
                None => eol = Some(line_eol),
                Some(first) if first != line_eol => eol = Some(Eol::Mixed),
                _ => {}
            }
        }
        lines.push(content.to_owned());
        trailing_newline = ended;
    }

    (lines, eol.unwrap_or(Eol::Lf), trailing_newline)
}

/// The label on a marker line, or `None` when this is not that marker.
///
/// The label starts after exactly one space; a bare marker still counts, which
/// is why an empty label is a `Some`. A trailing `\r` belongs to the line
/// ending, not the label, so it is ignored for comparisons only.
fn marker_label<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let line = line.strip_suffix('\r').unwrap_or(line);
    let rest = line.strip_prefix(marker)?;
    if rest.is_empty() {
        Some("")
    } else {
        rest.strip_prefix(' ')
    }
}

fn marker_line(marker: &str, label: &str, crlf: bool) -> String {
    let mut line = if label.is_empty() {
        marker.to_owned()
    } else {
        format!("{marker} {label}")
    };
    if crlf {
        line.push('\r');
    }
    line
}

/// A complete conflict found at `start`, and the index just past its end marker.
struct ParsedBlock {
    next: usize,
    start_label: String,
    base_label: String,
    end_label: String,
    ours: Vec<String>,
    base: Vec<String>,
    theirs: Vec<String>,
    has_base: bool,
    /// `[start, base, separator, end]` line endings, for verbatim Mixed emission.
    marker_crlf: [bool; 4],
}

/// Try to read a whole conflict at `start`. `None` means the markers are
/// unbalanced and the caller should treat the line as ordinary text: a partial
/// guess would silently drop content, and git itself refuses such files.
fn parse_conflict(lines: &[String], start: usize) -> Option<ParsedBlock> {
    let start_crlf = lines[start].ends_with('\r');
    let start_label = marker_label(&lines[start], START_MARKER)?.to_owned();

    let mut ours = Vec::new();
    let mut base = Vec::new();
    let mut theirs = Vec::new();
    let mut has_base = false;
    let mut base_label = String::new();
    let mut base_crlf = false;
    let separator_crlf;
    let mut index = start + 1;

    // Ours (and the optional base) up to the separator.
    loop {
        let line = lines.get(index)?;
        if marker_label(line, SEPARATOR).is_some() {
            separator_crlf = line.ends_with('\r');
            index += 1;
            break;
        }
        if marker_label(line, START_MARKER).is_some() || marker_label(line, END_MARKER).is_some() {
            return None;
        }
        if !has_base && let Some(label) = marker_label(line, BASE_MARKER) {
            has_base = true;
            base_label = label.to_owned();
            base_crlf = line.ends_with('\r');
            index += 1;
            continue;
        }
        if has_base {
            base.push(line.clone());
        } else {
            ours.push(line.clone());
        }
        index += 1;
    }

    // Theirs up to the end marker. A second separator or start means these
    // markers are unbalanced too; fall back to text instead of merging them.
    loop {
        let line = lines.get(index)?;
        if let Some(label) = marker_label(line, END_MARKER) {
            return Some(ParsedBlock {
                next: index + 1,
                start_label,
                base_label,
                end_label: label.to_owned(),
                ours,
                base,
                theirs,
                has_base,
                marker_crlf: [start_crlf, base_crlf, separator_crlf, line.ends_with('\r')],
            });
        }
        if marker_label(line, SEPARATOR).is_some() || marker_label(line, START_MARKER).is_some() {
            return None;
        }
        theirs.push(line.clone());
        index += 1;
    }
}

/// Every line a choice contributes, in order. `Unresolved` contributes none:
/// its marker frame is emitted by `render_inner` instead.
fn chosen_lines(conflict: &Conflict) -> Vec<&str> {
    match conflict.choice {
        Choice::Ours => conflict.ours.iter().map(String::as_str).collect(),
        Choice::Theirs => conflict.theirs.iter().map(String::as_str).collect(),
        Choice::Both => conflict
            .ours
            .iter()
            .chain(conflict.theirs.iter())
            .map(String::as_str)
            .collect(),
        Choice::Base => conflict.base.iter().map(String::as_str).collect(),
        Choice::Neither | Choice::Unresolved => Vec::new(),
    }
}

impl File {
    pub fn conflicts(&self) -> usize {
        self.blocks
            .iter()
            .filter(|block| matches!(block, Block::Conflict(_)))
            .count()
    }

    pub fn unresolved(&self) -> usize {
        self.blocks
            .iter()
            .filter(|block| matches!(block, Block::Conflict(conflict) if conflict.is_unresolved()))
            .count()
    }

    /// True when no conflict is left undecided — including a file that never
    /// had one. "Resolved" here is the absence of pending decisions; a caller
    /// that needs "this *was* conflicted and is now done" asks `conflicts() > 0`
    /// as well.
    pub fn is_resolved(&self) -> bool {
        self.unresolved() == 0
    }

    /// False when `index` is out of range or points at a [`Block::Common`].
    pub fn choose(&mut self, index: usize, choice: Choice) -> bool {
        match self.blocks.get_mut(index) {
            Some(Block::Conflict(conflict)) => {
                conflict.choice = choice;
                conflict.custom = None;
                true
            }
            _ => false,
        }
    }

    /// Replace a conflict with an exact ordered set of lines from the fine
    /// merge picker. The choice is snapped to the matching whole-side answer
    /// when there is one, so recipes and the three columns still show it.
    pub fn set_custom(&mut self, index: usize, lines: Vec<String>) -> bool {
        let Some(Block::Conflict(conflict)) = self.blocks.get_mut(index) else {
            return false;
        };
        conflict.choice = if lines.is_empty() {
            Choice::Neither
        } else if lines == conflict.ours {
            Choice::Ours
        } else if lines == conflict.theirs {
            Choice::Theirs
        } else if lines == conflict.base && conflict.has_base {
            Choice::Base
        } else if lines
            == conflict
                .ours
                .iter()
                .chain(conflict.theirs.iter())
                .cloned()
                .collect::<Vec<_>>()
        {
            Choice::Both
        } else {
            Choice::Unresolved
        };
        conflict.custom = Some(lines);
        true
    }

    /// The text to write. `Unresolved` blocks keep their markers exactly as
    /// parsed, so saving a half-finished file cannot lose a side.
    pub fn render(&self) -> String {
        self.render_inner(false)
    }

    /// Like [`File::render`], but every conflict keeps its start/end markers
    /// even when chosen: the chosen lines sit *inside* the marker frame. This
    /// is for previews of a choice that is not on disk yet, where dropping the
    /// markers would make a decision look like saved text.
    pub fn render_with_markers(&self) -> String {
        self.render_inner(true)
    }

    pub fn block_at(&self, index: usize) -> Option<&Block> {
        self.blocks.get(index)
    }

    fn render_inner(&self, keep_markers: bool) -> String {
        let sep = self.eol.as_str();
        let mut out = String::new();
        let mut wrote = false;

        for block in &self.blocks {
            match block {
                Block::Common(lines) => {
                    for line in lines {
                        emit(&mut out, self.eol, sep, &mut wrote, line);
                    }
                }
                Block::Conflict(conflict) => {
                    let unresolved = conflict.is_unresolved();
                    if unresolved || keep_markers {
                        let start =
                            marker_line(START_MARKER, &self.ours_label, self.marker_crlf[0]);
                        emit(&mut out, self.eol, sep, &mut wrote, &start);
                        if unresolved {
                            for line in &conflict.ours {
                                emit(&mut out, self.eol, sep, &mut wrote, line);
                            }
                            if conflict.has_base {
                                let base =
                                    marker_line(BASE_MARKER, &self.base_label, self.marker_crlf[1]);
                                emit(&mut out, self.eol, sep, &mut wrote, &base);
                                for line in &conflict.base {
                                    emit(&mut out, self.eol, sep, &mut wrote, line);
                                }
                            }
                            let middle = if self.marker_crlf[2] {
                                "=======\r"
                            } else {
                                SEPARATOR
                            };
                            emit(&mut out, self.eol, sep, &mut wrote, middle);
                            for line in &conflict.theirs {
                                emit(&mut out, self.eol, sep, &mut wrote, line);
                            }
                        } else {
                            for line in conflict.resolved_lines() {
                                emit(&mut out, self.eol, sep, &mut wrote, line);
                            }
                        }
                        let end = marker_line(END_MARKER, &self.theirs_label, self.marker_crlf[3]);
                        emit(&mut out, self.eol, sep, &mut wrote, &end);
                    } else {
                        for line in conflict.resolved_lines() {
                            emit(&mut out, self.eol, sep, &mut wrote, line);
                        }
                    }
                }
            }
        }

        if self.trailing_newline && wrote {
            out.push_str(sep);
        }
        out
    }
}

/// A uniform CRLF file carries `\r` in every line; emit it once via the
/// separator. Mixed files keep each line's own ending verbatim.
fn emit(out: &mut String, eol: Eol, sep: &str, wrote: &mut bool, line: &str) {
    if *wrote {
        out.push_str(sep);
    }
    let line = if eol == Eol::Crlf {
        line.strip_suffix('\r').unwrap_or(line)
    } else {
        line
    };
    out.push_str(line);
    *wrote = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_WAY: &str = "\
before
<<<<<<< HEAD
ours line
=======
theirs line
>>>>>>> feature
after
";

    const DIFF3: &str = "\
top
<<<<<<< HEAD
ours
||||||| merged common ancestors
base
=======
theirs
>>>>>>> topic
bottom
";

    fn choose_in(text: &str, block: usize, choice: Choice) -> String {
        let mut file = parse(text);
        assert!(
            file.choose(block, choice),
            "block {block} should be a conflict"
        );
        file.render()
    }

    #[test]
    fn two_way_block_parses_sides_and_labels() {
        let file = parse(TWO_WAY);
        assert_eq!(file.conflicts(), 1);
        assert_eq!(file.ours_label, "HEAD");
        assert_eq!(file.theirs_label, "feature");
        assert_eq!(file.base_label, "");

        let Block::Conflict(conflict) = file.block_at(1).expect("block 1") else {
            panic!("block 1 should be a conflict");
        };
        assert_eq!(conflict.ours, ["ours line"]);
        assert_eq!(conflict.theirs, ["theirs line"]);
        assert!(!conflict.has_base);
        assert!(conflict.base.is_empty());
        assert_eq!(conflict.choice, Choice::Unresolved);
        assert_eq!(conflict.start, 1);
    }

    #[test]
    fn diff3_block_parses_the_base() {
        let file = parse(DIFF3);
        assert_eq!(file.ours_label, "HEAD");
        assert_eq!(file.theirs_label, "topic");
        assert_eq!(file.base_label, "merged common ancestors");

        let Block::Conflict(conflict) = file.block_at(1).expect("block 1") else {
            panic!("block 1 should be a conflict");
        };
        assert!(conflict.has_base);
        assert_eq!(conflict.ours, ["ours"]);
        assert_eq!(conflict.base, ["base"]);
        assert_eq!(conflict.theirs, ["theirs"]);
    }

    #[test]
    fn common_lines_before_and_after_keep_their_order() {
        let file = parse(DIFF3);
        assert_eq!(file.blocks.len(), 3);
        let Block::Common(head) = &file.blocks[0] else {
            panic!("first block should be common");
        };
        assert_eq!(head, &["top"]);
        let Block::Common(tail) = &file.blocks[2] else {
            panic!("last block should be common");
        };
        assert_eq!(tail, &["bottom"]);
    }

    #[test]
    fn unresolved_two_way_round_trips() {
        assert_eq!(parse(TWO_WAY).render(), TWO_WAY);
    }

    #[test]
    fn unresolved_diff3_round_trips() {
        assert_eq!(parse(DIFF3).render(), DIFF3);
    }

    #[test]
    fn round_trip_without_a_trailing_newline() {
        let text = "a\n<<<<<<< HEAD\nours\n||||||| base\nbase\n=======\ntheirs\n>>>>>>> side\nz";
        let file = parse(text);
        assert!(!file.trailing_newline);
        assert!(file.render().ends_with('z'));
        assert_eq!(file.render(), text);
    }

    #[test]
    fn round_trip_crlf_diff3() {
        let text = "a\r\n<<<<<<< HEAD\r\nours\r\n||||||| base\r\nbase\r\n=======\r\ntheirs\r\n>>>>>>> side\r\nb\r\n";
        let file = parse(text);
        assert_eq!(file.eol, Eol::Crlf);
        assert_eq!(file.render(), text);
    }

    #[test]
    fn mixed_eol_conflict_round_trips_verbatim() {
        // Separator is CRLF but the end marker is LF: the two must not share
        // a CRLF flag, or the end marker is emitted with the wrong ending.
        let text = "a\r\n<<<<<<< HEAD\nb\r\n||||||| base\nc\n=======\r\nd\n>>>>>>> side\nz\n";
        let file = parse(text);
        assert_eq!(file.eol, Eol::Mixed);
        assert_eq!(file.render(), text);
    }

    #[test]
    fn bare_markers_are_recognised() {
        let text = "<<<<<<<\nours\n|||||||\nbase\n=======\ntheirs\n>>>>>>>\n";
        let file = parse(text);
        assert_eq!(file.conflicts(), 1);
        assert_eq!(file.ours_label, "");
        assert_eq!(file.base_label, "");
        assert_eq!(file.theirs_label, "");
        assert_eq!(file.render(), text);
    }

    #[test]
    fn ours_choice_renders_exactly_ours() {
        assert_eq!(
            choose_in(TWO_WAY, 1, Choice::Ours),
            "before\nours line\nafter\n"
        );
    }

    #[test]
    fn theirs_choice_renders_exactly_theirs() {
        assert_eq!(
            choose_in(TWO_WAY, 1, Choice::Theirs),
            "before\ntheirs line\nafter\n"
        );
    }

    #[test]
    fn both_keeps_ours_before_theirs() {
        assert_eq!(
            choose_in(TWO_WAY, 1, Choice::Both),
            "before\nours line\ntheirs line\nafter\n"
        );
    }

    #[test]
    fn neither_and_base_render_the_expected_text() {
        assert_eq!(choose_in(TWO_WAY, 1, Choice::Neither), "before\nafter\n");
        assert_eq!(choose_in(DIFF3, 1, Choice::Base), "top\nbase\nbottom\n");
    }

    #[test]
    fn base_without_a_base_section_resolves_to_nothing() {
        let file = parse(TWO_WAY);
        assert_eq!(choose_in(TWO_WAY, 1, Choice::Base), "before\nafter\n");
        assert!(!matches!(file.block_at(1), Some(Block::Conflict(c)) if c.has_base));
    }

    #[test]
    fn choose_rejects_common_and_out_of_range_blocks() {
        let mut file = parse(TWO_WAY);
        assert!(!file.choose(0, Choice::Ours), "block 0 is common");
        assert!(!file.choose(2, Choice::Ours), "block 2 is common");
        assert!(!file.choose(99, Choice::Ours), "out of range");
        assert!(file.choose(1, Choice::Theirs), "block 1 is a conflict");
    }

    #[test]
    fn counts_three_conflicts_with_one_resolved() {
        let text = "\
<<<<<<< HEAD
1
=======
1t
>>>>>>> side
mid
<<<<<<< HEAD
2
=======
2t
>>>>>>> side
mid2
<<<<<<< HEAD
3
=======
3t
>>>>>>> side
";
        let mut file = parse(text);
        assert_eq!(file.conflicts(), 3);
        assert_eq!(file.unresolved(), 3);
        assert!(!file.is_resolved());

        assert!(file.choose(2, Choice::Ours));
        assert_eq!(file.conflicts(), 3);
        assert_eq!(file.unresolved(), 2);
        assert!(!file.is_resolved());
    }

    #[test]
    fn file_without_markers_is_one_common_block() {
        let text = "one\ntwo\nthree\n";
        let file = parse(text);
        assert_eq!(file.conflicts(), 0);
        assert_eq!(file.blocks.len(), 1);
        assert!(matches!(file.blocks[0], Block::Common(_)));
        assert!(file.is_resolved());
        assert_eq!(file.render(), text);
    }

    #[test]
    fn empty_file_round_trips() {
        let file = parse("");
        assert_eq!(file.conflicts(), 0);
        assert_eq!(file.blocks.len(), 1);
        assert_eq!(file.render(), "");
    }

    #[test]
    fn crlf_render_has_no_stray_carriage_returns() {
        let text = "a\r\n<<<<<<< HEAD\r\nours\r\n=======\r\ntheirs\r\n>>>>>>> side\r\nb\r\n";
        let mut file = parse(text);
        assert_eq!(file.eol, Eol::Crlf);
        assert!(file.choose(1, Choice::Ours));
        assert_eq!(file.render(), "a\r\nours\r\nb\r\n");
        // Every `\r` must be part of a `\r\n`, never a lone one from a label.
        assert!(!file.render().replace("\r\n", "").contains('\r'));
    }

    #[test]
    fn unterminated_marker_does_not_panic_and_round_trips() {
        for text in [
            "a\n<<<<<<< HEAD\nb\nc\n",
            "a\n<<<<<<< HEAD\nb\n=======\nc\n",
            "<<<<<<< HEAD\nours\n",
        ] {
            let file = parse(text);
            assert_eq!(file.conflicts(), 0, "unbalanced markers stay text");
            assert_eq!(file.render(), text);
        }
    }

    #[test]
    fn unmatched_end_marker_is_ordinary_text() {
        let text = "a\n>>>>>>> stray\nb\n";
        let file = parse(text);
        assert_eq!(file.conflicts(), 0);
        assert_eq!(file.render(), text);
    }

    #[test]
    fn render_with_markers_frames_a_chosen_block() {
        let mut file = parse(TWO_WAY);
        assert!(file.choose(1, Choice::Theirs));
        assert_eq!(file.render(), "before\ntheirs line\nafter\n");
        assert_eq!(
            file.render_with_markers(),
            "before\n<<<<<<< HEAD\ntheirs line\n>>>>>>> feature\nafter\n"
        );
    }

    #[test]
    fn render_with_markers_matches_render_while_unresolved() {
        let file = parse(DIFF3);
        assert_eq!(file.render_with_markers(), file.render());
        assert_eq!(file.render_with_markers(), DIFF3);
    }

    #[test]
    fn a_custom_line_pick_resolves_and_renders_its_order() {
        let mut file = parse(TWO_WAY);
        assert_eq!(file.unresolved(), 1);
        assert!(file.set_custom(1, vec!["theirs line".to_owned(), "ours line".to_owned()]));
        assert_eq!(file.unresolved(), 0);
        assert!(file.is_resolved());
        assert_eq!(file.render(), "before\ntheirs line\nours line\nafter\n");
        // Saving a custom pick inside markers still frames the exact lines.
        assert_eq!(
            file.render_with_markers(),
            "before\n<<<<<<< HEAD\ntheirs line\nours line\n>>>>>>> feature\nafter\n"
        );
        // A normal whole-side choice replaces the fine pick.
        assert!(file.choose(1, Choice::Ours));
        assert_eq!(file.render(), "before\nours line\nafter\n");
    }

    #[test]
    fn an_empty_custom_pick_resolves_to_neither() {
        let mut file = parse(TWO_WAY);
        assert!(file.set_custom(1, Vec::new()));
        assert_eq!(file.unresolved(), 0);
        assert_eq!(file.render(), "before\nafter\n");
        let Block::Conflict(conflict) = file.block_at(1).expect("block 1") else {
            panic!("block 1 should be a conflict");
        };
        assert_eq!(conflict.choice, Choice::Neither);
        assert!(
            conflict
                .custom
                .as_deref()
                .is_some_and(|lines| lines.is_empty())
        );
    }

    #[test]
    fn choice_labels_and_keys_are_stable() {
        assert_eq!(Choice::Unresolved.label(), "unresolved");
        assert_eq!(Choice::Ours.label(), "ours");
        assert_eq!(Choice::Theirs.label(), "theirs");
        assert_eq!(Choice::Both.label(), "both");
        assert_eq!(Choice::Neither.label(), "neither");
        assert_eq!(Choice::Base.label(), "base");

        assert_eq!(Choice::Unresolved.key(), 'u');
        assert_eq!(Choice::Ours.key(), 'o');
        assert_eq!(Choice::Theirs.key(), 't');
        assert_eq!(Choice::Both.key(), 'b');
        assert_eq!(Choice::Neither.key(), 'x');
        assert_eq!(Choice::Base.key(), 'r');
    }
}
