//! Syntax highlighting for the lines you are actually looking at.
//!
//! Highlighting is **lazy and resumable**, because the two obvious designs both
//! fail:
//!
//! * Highlighting the whole file when it is opened costs ~45 µs per line
//!   (measured, see `tests/perf.rs`), so a 50 000-line rewrite would add 2.3 s
//!   before the first paint. Capping the work instead (`MAX_LINES`) threw the
//!   colours away exactly where a diff is hardest to read.
//! * Highlighting one line in isolation is wrong: syntect's parser is
//!   sequential, and a `/*` three hundred lines up decides what this line is.
//!
//! So each side of the patch is a line stream with a `ParseState`, and the state
//! is snapshotted every `CHECKPOINT_EVERY` lines. Scrolling forward costs one
//! line of parsing per new visible line; jumping backwards replays at most one
//! checkpoint (~9 ms). Results are cached per line, so a frame that redraws the
//! same rows does no parsing at all.
//!
//! The old and new side of a hunk are two different files: feeding `-old +new`
//! into one stream would produce nonsense scopes, so each side gets its own
//! pass. The `syntax` cargo feature can be turned off to drop syntect and
//! two-face (~1.7 MB).

use std::cell::{Ref, RefCell};
#[cfg(feature = "syntax")]
use std::sync::{Arc, OnceLock};

use crate::diff::unified::FilePatch;

/// A single line longer than this keeps its text but loses its colours: a
/// minified bundle is one enormous line, and the regex engine would spend the
/// whole frame budget on it. The line is still parsed, so the parser state stays
/// in sync with the file.
pub const MAX_LINE_LEN: usize = 4096;

/// How far back the parser can resume without re-reading from the top.
#[cfg(feature = "syntax")]
const CHECKPOINT_EVERY: usize = 200;

/// Furthest the parser will ever replay to reach a line (~2 000 × 45 µs ≈
/// 90 ms). Beyond this a jump restarts the parser at the target instead: the
/// scopes of multi-line constructs that began earlier can be wrong for a few
/// lines, but `G` in a 100 000-line file answers in milliseconds instead of
/// re-parsing the whole file for 4.5 s.
#[cfg(feature = "syntax")]
const MAX_REPLAY: usize = 2_000;

/// Which file a line belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// The pre-image: context and deleted lines.
    Old,
    /// The post-image: context and added lines.
    New,
}

/// One run of characters that shares a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub start: usize,
    pub end: usize,
    /// `None` means "no opinion": the caller uses its own colour for the line
    /// kind. Used when the line could not be parsed or was too long to paint.
    pub color: Option<Rgb>,
    pub bold: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

#[cfg(feature = "syntax")]
use imp::State;

/// Placeholder so `PatchStyles` has one shape with and without the `syntax`
/// feature.
#[cfg(not(feature = "syntax"))]
struct State;

/// Per-line styles for one patch, computed on demand.
///
/// `line()` takes `&self` and uses interior mutability: the render pass holds a
/// borrowed model row while asking for colours, and threading `&mut` through
/// that would fight the borrow checker for no benefit.
pub struct PatchStyles {
    state: RefCell<Option<State>>,
}

impl Default for PatchStyles {
    fn default() -> Self {
        Self {
            state: RefCell::new(None),
        }
    }
}

impl PatchStyles {
    /// Build the line streams for `patch`. Cheap: no parsing happens here.
    pub fn new(patch: &FilePatch, dark: bool) -> Self {
        Self {
            state: RefCell::new(make_state(patch, dark)),
        }
    }

    /// Colours for `[hunk][line]` on one side of the patch, parsing lazily.
    pub fn line(&self, source: Source, hunk: usize, index: usize) -> Ref<'_, [Segment]> {
        self.prepare(source, hunk, index);
        Ref::map(self.state.borrow(), |state| match state {
            Some(state) => state.line(source, hunk, index),
            None => &[],
        })
    }

    #[cfg(feature = "syntax")]
    fn prepare(&self, source: Source, hunk: usize, index: usize) {
        if let Some(state) = self.state.borrow_mut().as_mut() {
            state.prepare(source, hunk, index);
        }
    }

    #[cfg(not(feature = "syntax"))]
    fn prepare(&self, _source: Source, _hunk: usize, _index: usize) {}
}

#[cfg(feature = "syntax")]
fn make_state(patch: &FilePatch, dark: bool) -> Option<State> {
    State::new(patch, dark)
}

#[cfg(not(feature = "syntax"))]
impl State {
    fn line(&self, _source: Source, _hunk: usize, _index: usize) -> &[Segment] {
        &[]
    }
}

#[cfg(not(feature = "syntax"))]
fn make_state(_patch: &FilePatch, _dark: bool) -> Option<State> {
    None
}

#[cfg(feature = "syntax")]
mod imp {
    use super::{Arc, CHECKPOINT_EVERY, MAX_LINE_LEN, MAX_REPLAY, OnceLock, Rgb, Segment, Source};
    use crate::diff::unified::{FilePatch, LineKind};
    use syntect::highlighting::{FontStyle, Highlighter, Theme, ThemeSet};
    use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};

    pub struct State {
        syntax_set: &'static SyntaxSet,
        theme: &'static Theme,
        old: SideState,
        new: SideState,
    }

    struct SideState {
        /// The side's own file, one line per stream entry, newline included.
        texts: Vec<Arc<str>>,
        /// `[hunk][line] -> stream index`; `None` when the line belongs to the
        /// other side. Kept rectangular so lookups need no search.
        map: Vec<Vec<Option<usize>>>,
        results: Vec<Option<Vec<Segment>>>,
        stream: Stream,
    }

    struct Stream {
        syntax: &'static SyntaxReference,
        parser: ParseState,
        stack: ScopeStack,
        /// Next stream index to parse.
        cursor: usize,
        checkpoints: Vec<Checkpoint>,
    }

    struct Checkpoint {
        at: usize,
        parser: ParseState,
        stack: ScopeStack,
    }

    impl State {
        pub fn new(patch: &FilePatch, dark: bool) -> Option<Self> {
            let syntax_set = syntax_set();
            let theme_set = theme_set();
            let name = if dark {
                "base16-ocean.dark"
            } else {
                "InspiredGitHub"
            };
            let theme = theme_set.themes.get(name)?;
            let syntax = resolve_syntax(syntax_set, patch);

            Some(Self {
                syntax_set,
                theme,
                old: SideState::new(patch, syntax, |kind| {
                    matches!(kind, LineKind::Context | LineKind::Del)
                }),
                new: SideState::new(patch, syntax, |kind| {
                    matches!(kind, LineKind::Context | LineKind::Add)
                }),
            })
        }

        /// Parse everything up to the requested line, if it is not cached yet.
        pub fn prepare(&mut self, source: Source, hunk: usize, index: usize) {
            let highlighter = Highlighter::new(self.theme);
            let side = match source {
                Source::Old => &mut self.old,
                Source::New => &mut self.new,
            };
            side.prepare(&highlighter, self.syntax_set, hunk, index);
        }

        pub fn line(&self, source: Source, hunk: usize, index: usize) -> &[Segment] {
            let side = match source {
                Source::Old => &self.old,
                Source::New => &self.new,
            };
            side.line(hunk, index)
        }
    }

    impl SideState {
        fn new(
            patch: &FilePatch,
            syntax: &'static SyntaxReference,
            wanted: impl Fn(LineKind) -> bool,
        ) -> Self {
            let mut texts = Vec::new();
            let mut map = Vec::with_capacity(patch.hunks.len());
            for hunk in &patch.hunks {
                let mut row = Vec::with_capacity(hunk.lines.len());
                for line in &hunk.lines {
                    if wanted(line.kind) {
                        // `LinesWithEndings` keeps the newline: syntect's
                        // parsers use it to decide whether a construct
                        // continues onto the next line.
                        let mut text = String::with_capacity(line.text.len() + 1);
                        text.push_str(&line.text);
                        text.push('\n');
                        row.push(Some(texts.len()));
                        texts.push(Arc::from(text.as_str()));
                    } else {
                        row.push(None);
                    }
                }
                map.push(row);
            }
            let results = vec![None; texts.len()];
            Self {
                texts,
                map,
                results,
                stream: Stream::new(syntax),
            }
        }

        fn prepare(
            &mut self,
            highlighter: &Highlighter<'_>,
            syntax_set: &SyntaxSet,
            hunk: usize,
            index: usize,
        ) {
            let Some(Some(flat)) = self.map.get(hunk).and_then(|row| row.get(index)).copied()
            else {
                return;
            };
            if self.results[flat].is_some() {
                return;
            }
            self.stream.seek(flat);
            self.stream.fold(
                highlighter,
                syntax_set,
                &self.texts,
                &mut self.results,
                flat,
            );
        }

        fn line(&self, hunk: usize, index: usize) -> &[Segment] {
            let Some(Some(flat)) = self.map.get(hunk).and_then(|row| row.get(index)).copied()
            else {
                return &[];
            };
            self.results[flat].as_deref().unwrap_or(&[])
        }
    }

    impl Stream {
        fn new(syntax: &'static SyntaxReference) -> Self {
            Self {
                syntax,
                parser: ParseState::new(syntax),
                stack: ScopeStack::new(),
                cursor: 0,
                checkpoints: Vec::new(),
            }
        }

        /// Put the parser in a position to reach `target` in as few lines as
        /// possible: stay put if the target is ahead and close, rewind through a
        /// checkpoint if it is behind and close, restart at the target if it is
        /// far away in either direction.
        fn seek(&mut self, target: usize) {
            if target >= self.cursor {
                if target - self.cursor <= MAX_REPLAY {
                    return;
                }
                self.restart_at(target);
                return;
            }
            if self.cursor - target <= MAX_REPLAY
                && let Some(checkpoint) = self
                    .checkpoints
                    .iter()
                    .rev()
                    .find(|checkpoint| checkpoint.at <= target)
            {
                self.parser = checkpoint.parser.clone();
                self.stack = checkpoint.stack.clone();
                self.cursor = checkpoint.at;
                return;
            }
            if self.cursor - target <= MAX_REPLAY {
                let syntax = self.syntax;
                *self = Self::new(syntax);
                return;
            }
            self.restart_at(target);
        }

        fn restart_at(&mut self, target: usize) {
            let syntax = self.syntax;
            *self = Self::new(syntax);
            self.cursor = target;
            self.checkpoints.clear();
        }

        /// Parse lines from `cursor` up to and including `upto`, caching each
        /// result and snapshotting the parser along the way.
        fn fold(
            &mut self,
            highlighter: &Highlighter<'_>,
            syntax_set: &SyntaxSet,
            texts: &[Arc<str>],
            results: &mut [Option<Vec<Segment>>],
            upto: usize,
        ) {
            while self.cursor <= upto && self.cursor < texts.len() {
                let text = &texts[self.cursor];
                let segments = paint(
                    highlighter,
                    syntax_set,
                    &mut self.parser,
                    &mut self.stack,
                    text,
                );
                results[self.cursor] = Some(segments);
                self.cursor += 1;
                if self.cursor.is_multiple_of(CHECKPOINT_EVERY)
                    && self
                        .checkpoints
                        .iter()
                        .all(|checkpoint| checkpoint.at != self.cursor)
                {
                    self.checkpoints.push(Checkpoint {
                        at: self.cursor,
                        parser: self.parser.clone(),
                        stack: self.stack.clone(),
                    });
                }
            }
        }
    }

    /// Colour one line, advancing the parser state.
    fn paint(
        highlighter: &Highlighter<'_>,
        syntax_set: &SyntaxSet,
        parser: &mut ParseState,
        stack: &mut ScopeStack,
        text: &str,
    ) -> Vec<Segment> {
        let Ok(ops) = parser.parse_line(text, syntax_set) else {
            *stack = ScopeStack::new();
            return single_span(text);
        };
        if text.len() > MAX_LINE_LEN {
            for (_, op) in &ops {
                let _ = stack.apply(op);
            }
            return single_span(text);
        }

        let mut segments = Vec::new();
        let mut region_start = 0;
        for (offset, op) in &ops {
            let at = (*offset).min(text.len());
            if at > region_start {
                push(highlighter, stack, &mut segments, region_start, at);
                region_start = at;
            }
            let _ = stack.apply(op);
        }
        if region_start < text.len() {
            push(highlighter, stack, &mut segments, region_start, text.len());
        }
        trim_trailing_newline(&mut segments, text.trim_end_matches('\n').len());
        segments
    }

    /// Append `start..end` painted with the style the current scope stack
    /// resolves to, merging with the previous segment when the colour repeats.
    fn push(
        highlighter: &Highlighter<'_>,
        stack: &ScopeStack,
        segments: &mut Vec<Segment>,
        start: usize,
        end: usize,
    ) {
        let style = highlighter.style_for_stack(stack.as_slice());
        let color = Some(Rgb {
            r: style.foreground.r,
            g: style.foreground.g,
            b: style.foreground.b,
        });
        let bold = style.font_style.contains(FontStyle::BOLD);
        if let Some(last) = segments.last_mut()
            && last.end == start
            && last.color == color
            && last.bold == bold
        {
            last.end = end;
            return;
        }
        segments.push(Segment {
            start,
            end,
            color,
            bold,
        });
    }

    fn single_span(text: &str) -> Vec<Segment> {
        vec![Segment {
            start: 0,
            end: text.trim_end_matches('\n').len(),
            color: None,
            bold: false,
        }]
    }

    fn trim_trailing_newline(segments: &mut Vec<Segment>, len: usize) {
        if let Some(last) = segments.last_mut()
            && last.end > len
        {
            last.end = len;
        }
        segments.retain(|segment| segment.end > segment.start);
    }

    fn syntax_set() -> &'static SyntaxSet {
        static SET: OnceLock<SyntaxSet> = OnceLock::new();
        SET.get_or_init(two_face::syntax::extra_newlines)
    }

    fn theme_set() -> &'static ThemeSet {
        static SET: OnceLock<ThemeSet> = OnceLock::new();
        SET.get_or_init(ThemeSet::load_defaults)
    }

    fn resolve_syntax(set: &'static SyntaxSet, patch: &FilePatch) -> &'static SyntaxReference {
        let path = std::path::Path::new(patch.syntax_path());
        set.find_syntax_for_file(path)
            .ok()
            .flatten()
            .or_else(|| {
                path.extension()
                    .and_then(|extension| extension.to_str())
                    .and_then(|extension| set.find_syntax_by_extension(extension))
            })
            .unwrap_or_else(|| set.find_syntax_plain_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_styles_are_harmless() {
        let styles = PatchStyles::default();
        assert!(styles.line(Source::Old, 0, 0).is_empty());
        assert!(styles.line(Source::New, 9, 9).is_empty());
    }

    #[test]
    fn missing_lines_are_harmless() {
        let patch = crate::diff::unified::parse(
            "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-a\n+b\n",
        )
        .unwrap();
        let styles = PatchStyles::new(&patch[0], true);
        assert!(styles.line(Source::Old, 7, 7).is_empty());
        assert!(styles.line(Source::New, 0, 9).is_empty());
    }

    #[cfg(feature = "syntax")]
    #[test]
    fn rust_source_gets_colours() {
        let patch = crate::diff::unified::parse(
            "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-fn main() {}\n+fn main() { println!(\"hi\"); }\n",
        )
        .unwrap();
        let styles = PatchStyles::new(&patch[0], true);
        // The added line is the second line of the hunk, on the new side.
        let added = styles.line(Source::New, 0, 1);
        assert!(!added.is_empty(), "added line should be coloured");
        assert!(added.iter().any(|segment| segment.color.is_some()));
        assert!(
            added
                .iter()
                .all(|segment| segment.end <= patch[0].hunks[0].lines[1].text.len())
        );
    }

    #[cfg(feature = "syntax")]
    #[test]
    fn context_lines_belong_to_both_sides() {
        let patch = crate::diff::unified::parse(
            "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1,2 +1,2 @@\n let a = 1;\n-old\n+new\n",
        )
        .unwrap();
        let styles = PatchStyles::new(&patch[0], true);
        assert!(!styles.line(Source::Old, 0, 0).is_empty());
        assert!(!styles.line(Source::New, 0, 0).is_empty());
        assert!(styles.line(Source::Old, 0, 2).is_empty());
        assert!(styles.line(Source::New, 0, 1).is_empty());
    }

    #[cfg(feature = "syntax")]
    #[test]
    fn resuming_from_a_checkpoint_matches_a_forward_pass() {
        // Long enough to cross several checkpoints, and starting with a block
        // comment: a line's colour depends on state from hundreds of lines
        // above, which is exactly what replaying from a checkpoint must keep.
        let patch = block_comment_file();
        let last = patch.hunks[0].lines.len() - 1;
        let forward = {
            let styles = PatchStyles::new(&patch, true);
            (0..=last)
                .map(|index| styles.line(Source::New, 0, index).to_vec())
                .collect::<Vec<_>>()
        };
        let backward = {
            let styles = PatchStyles::new(&patch, true);
            let mut seen = (0..=last)
                .rev()
                .map(|index| styles.line(Source::New, 0, index).to_vec())
                .collect::<Vec<_>>();
            seen.reverse();
            seen
        };
        assert_eq!(forward, backward, "checkpoint replay changed the styling");

        // And the state really was carried: lines inside the comment share the
        // comment colour, which differs from a code line.
        let styles = PatchStyles::new(&patch, true);
        let inside = styles.line(Source::New, 0, 3).to_vec();
        let deep_inside = styles
            .line(Source::New, 0, 2 + CHECKPOINT_EVERY * 3)
            .to_vec();
        let code = styles
            .line(Source::New, 0, 4 + CHECKPOINT_EVERY * 3)
            .to_vec();
        assert_eq!(inside, deep_inside);
        assert_ne!(inside, code);
    }

    #[cfg(feature = "syntax")]
    #[test]
    fn far_jumps_still_colour_instead_of_replaying_the_whole_file() {
        // Longer than MAX_REPLAY, so asking for the last line first has to
        // restart the parser at that line rather than read everything before.
        let count = MAX_REPLAY + 500;
        let patch = plain_file(count);
        let styles = PatchStyles::new(&patch, true);
        let last = count; // hunk line 0 is the deleted one

        let started = std::time::Instant::now();
        let tail = styles.line(Source::New, 0, last).to_vec();
        let elapsed = started.elapsed();
        assert!(!tail.is_empty(), "the jump target should be painted");
        assert!(tail.iter().any(|segment| segment.color.is_some()));
        // A fresh parse of one line is microseconds; replaying MAX_REPLAY lines
        // would be ~90 ms, the whole file an order of magnitude more.
        assert!(elapsed.as_millis() < 60, "far jump took {elapsed:?}");

        // Continuing forward from the restart point keeps working.
        let before = styles.line(Source::New, 0, last - 1).to_vec();
        assert!(!before.is_empty());
    }

    #[cfg(feature = "syntax")]
    fn plain_file(count: usize) -> crate::diff::unified::FilePatch {
        let mut lines = Vec::with_capacity(count);
        lines.extend(std::iter::repeat_n("    let x = 1;", count));
        patch_from(lines)
    }

    #[cfg(feature = "syntax")]
    fn patch_from(lines: Vec<&str>) -> crate::diff::unified::FilePatch {
        let count = lines.len();
        let mut patch = format!(
            "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1,1 +1,{count} @@\n-old\n"
        );
        for line in lines {
            patch.push('+');
            patch.push_str(line);
            patch.push('\n');
        }
        crate::diff::unified::parse(&patch).unwrap().remove(0)
    }

    #[cfg(feature = "syntax")]
    fn block_comment_file() -> crate::diff::unified::FilePatch {
        let mut lines = vec!["fn main() {", "    /* block comment"];
        lines.extend(std::iter::repeat_n(
            "    still inside the comment",
            CHECKPOINT_EVERY * 3,
        ));
        lines.push("    */");
        lines.push("    let x = 1;");
        lines.push("}");

        let count = lines.len();
        let mut patch = format!(
            "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1,1 +1,{count} @@\n-old\n"
        );
        for line in lines {
            patch.push('+');
            patch.push_str(line);
            patch.push('\n');
        }
        crate::diff::unified::parse(&patch).unwrap().remove(0)
    }
}
