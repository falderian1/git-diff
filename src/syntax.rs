//! Syntax highlighting for the lines you are actually looking at.
//!
//! Highlighting is **lazy and resumable**, because the two obvious designs both
//! fail:
//!
//! * Highlighting the whole file when it is opened costs ~45 µs per line
//!   (measured, see `tests/perf.rs`), so a 50 000-line rewrite would add 2.3 s
//!   before the first paint. Capping the work instead threw the colours away
//!   exactly where a diff is hardest to read.
//! * Highlighting one line in isolation is wrong: syntect's parser is
//!   sequential, and a `/*` three hundred lines up decides what this line is.
//!
//! So each side gets the *real* pre- or post-image of the file (when it can be
//! obtained), a line stream with a `ParseState`, and checkpoints every
//! `CHECKPOINT_EVERY` lines. Scrolling forward costs one line of parsing per
//! new visible line; jumping backwards replays at most one checkpoint.
//! Results are cached per line, so a frame that redraws the same rows does no
//! parsing at all.
//!
//! A plain patch only carries hunk lines, which are not a file: a block comment
//! opened on a deleted line is missing from the new side, and a history patch
//! with three lines of context misses almost everything. Callers therefore pass
//! a [`SyntaxSource`] built from a full-context patch when one is available.
//! When it is not, the patch's own sides are used, which is exact for a
//! worktree diff read with full context.
//!
//! A jump further than `MAX_REPLAY` lines cannot replay in reasonable time
//! (~4.5 s for 100 000 lines). The parser restarts at the target, but the lines
//! it paints are deliberately **uncoloured** until the scope stack looks like
//! ordinary file scope again. A fresh state cannot know about a construct that
//! opened above the jump, and guessing would be worse than leaving the line to
//! the caller's diff wash.

use std::cell::{Ref, RefCell};
#[cfg(feature = "syntax")]
use std::sync::{Arc, OnceLock};

use crate::diff::unified::{FilePatch, Line, LineKind};

/// A single line longer than this keeps its text but loses its colours: a
/// minified bundle is one enormous line, and the regex engine would spend the
/// whole frame budget on it. The line is still parsed, so the parser state stays
/// in sync with the file.
pub const MAX_LINE_LEN: usize = 4096;

/// How far back the parser can resume without re-reading from the top.
#[cfg(feature = "syntax")]
const CHECKPOINT_EVERY: usize = 200;

/// Furthest the parser will parse forward in one jump before restarting. Past
/// this the work is measured in seconds, so the jumped-to lines are left
/// uncoloured instead of being coloured from a state that cannot be right.
#[cfg(feature = "syntax")]
const MAX_REPLAY: usize = 2_000;

/// How many lines after a restart must be painted without colour before the
/// parser is trusted again. Bounds the window in which a construct opened above
/// the jump could still be in scope.
#[cfg(feature = "syntax")]
const TRUST_AFTER: usize = 200;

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
    /// kind. Used when the line could not be parsed, was too long to paint, or
    /// was reached by a jump whose parser state cannot be trusted.
    pub color: Option<Rgb>,
    pub bold: bool,
}

/// The nine syntax colours a theme resolves to. Derived from the chosen UI
/// scheme so syntax highlighting changes with the family and mode instead of
/// painting the same Gruvbox hues on every theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntaxPalette {
    pub dark: bool,
    /// Terminal theme: emit ANSI 16 slots instead of fixed RGB hues so syntax
    /// follows the terminal's own palette.
    pub ansi16: bool,
    pub colors: [Rgb; 9],
}

impl SyntaxPalette {
    /// The historical Gruvbox palette, kept as the default for callers that
    /// only care about dark/light (tests, perf harness).
    pub fn gruvbox(dark: bool) -> Self {
        const DARK: [Rgb; 9] = [
            Rgb {
                r: 0xfb,
                g: 0x49,
                b: 0x34,
            },
            Rgb {
                r: 0xfa,
                g: 0xbd,
                b: 0x2f,
            },
            Rgb {
                r: 0xb8,
                g: 0xbb,
                b: 0x26,
            },
            Rgb {
                r: 0x83,
                g: 0xa5,
                b: 0x98,
            },
            Rgb {
                r: 0x8e,
                g: 0xc0,
                b: 0x7c,
            },
            Rgb {
                r: 0xd3,
                g: 0x86,
                b: 0x9b,
            },
            Rgb {
                r: 0xfe,
                g: 0x80,
                b: 0x19,
            },
            Rgb {
                r: 0xeb,
                g: 0xdb,
                b: 0xb2,
            },
            Rgb {
                r: 0x92,
                g: 0x83,
                b: 0x74,
            },
        ];
        const LIGHT: [Rgb; 9] = [
            Rgb {
                r: 0x9d,
                g: 0x00,
                b: 0x06,
            },
            Rgb {
                r: 0xb5,
                g: 0x76,
                b: 0x14,
            },
            Rgb {
                r: 0x79,
                g: 0x74,
                b: 0x0e,
            },
            Rgb {
                r: 0x07,
                g: 0x66,
                b: 0x78,
            },
            Rgb {
                r: 0x42,
                g: 0x7b,
                b: 0x58,
            },
            Rgb {
                r: 0x8f,
                g: 0x3f,
                b: 0x71,
            },
            Rgb {
                r: 0xaf,
                g: 0x3a,
                b: 0x03,
            },
            Rgb {
                r: 0x3c,
                g: 0x38,
                b: 0x36,
            },
            Rgb {
                r: 0x92,
                g: 0x83,
                b: 0x74,
            },
        ];
        Self {
            dark,
            ansi16: false,
            colors: if dark { DARK } else { LIGHT },
        }
    }

    /// ANSI-slot palette for the Terminal theme: exact xterm base colours so
    /// role mapping lands on stable slots (red/yellow/green/cyan/...).
    pub fn terminal() -> Self {
        const COLORS: [Rgb; 9] = [
            Rgb { r: 128, g: 0, b: 0 },
            Rgb {
                r: 128,
                g: 128,
                b: 0,
            },
            Rgb { r: 0, g: 128, b: 0 },
            Rgb {
                r: 0,
                g: 128,
                b: 128,
            },
            Rgb { r: 0, g: 128, b: 0 },
            Rgb {
                r: 128,
                g: 0,
                b: 128,
            },
            Rgb {
                r: 128,
                g: 128,
                b: 0,
            },
            Rgb {
                r: 192,
                g: 192,
                b: 192,
            },
            Rgb {
                r: 128,
                g: 128,
                b: 128,
            },
        ];
        Self {
            dark: true,
            ansi16: true,
            colors: COLORS,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// The full text of both sides of a diff, indexed by line number.
///
/// Built from a patch read with enough context to contain the whole file. A
/// navigational patch with three lines of context is not enough: its lines are
/// not a file, and parsing them produces scopes that do not belong to anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxSource {
    old: Option<String>,
    new: Option<String>,
    complete: bool,
}

impl SyntaxSource {
    /// No full text is available. The highlighter falls back to the patch's own
    /// sides, which are exact when the patch was read with full context.
    pub fn empty() -> Self {
        Self {
            old: None,
            new: None,
            complete: false,
        }
    }

    /// Reconstruct both sides from a patch. Holes in the line numbering (a file
    /// longer than the requested context) are filled with blank lines so the
    /// parser stays in step; `is_complete` reports whether that happened.
    pub fn from_patch(patch: &FilePatch) -> Self {
        let (old, old_complete) = side_text(patch, true);
        let (new, new_complete) = side_text(patch, false);
        Self {
            old,
            new,
            complete: old_complete && new_complete,
        }
    }

    /// Whether both sides contain every line of their file.
    pub fn is_complete(&self) -> bool {
        self.complete
    }
}

fn side_text(patch: &FilePatch, old_side: bool) -> (Option<String>, bool) {
    let number = |line: &Line| if old_side { line.old_no } else { line.new_no };
    let wanted = |line: &Line| {
        if old_side {
            matches!(line.kind, LineKind::Context | LineKind::Del)
        } else {
            matches!(line.kind, LineKind::Context | LineKind::Add)
        }
    };
    let max = patch
        .hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| wanted(line))
        .filter_map(number)
        .max()
        .unwrap_or(0) as usize;

    let lines = patch.hunks.iter().flat_map(|hunk| &hunk.lines);
    if max == 0 {
        let exists = lines.into_iter().any(wanted);
        return (exists.then(String::new), true);
    }

    let mut slots: Vec<Option<&str>> = vec![None; max];
    for line in patch.hunks.iter().flat_map(|hunk| &hunk.lines) {
        if line.kind == LineKind::NoNewline || !wanted(line) {
            continue;
        }
        if let Some(no) = number(line)
            && no > 0
            && (no as usize) <= max
        {
            slots[no as usize - 1] = Some(&line.text);
        }
    }
    let complete = slots.iter().all(Option::is_some);
    let mut text = String::new();
    for slot in slots {
        text.push_str(slot.unwrap_or(""));
        text.push('\n');
    }
    (Some(text), complete)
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
    /// Use the patch's own sides as the full image. This is exact for a patch
    /// read with full context; use [`Self::with_source`] when a richer source
    /// is available.
    pub fn new(patch: &FilePatch, dark: bool) -> Self {
        Self::with_palette(
            patch,
            &SyntaxSource::from_patch(patch),
            SyntaxPalette::gruvbox(dark),
        )
    }

    /// Build the line streams for `patch` from `source` using the historical
    /// Gruvbox dark/light palette.
    pub fn with_source(patch: &FilePatch, source: &SyntaxSource, dark: bool) -> Self {
        Self::with_palette(patch, source, SyntaxPalette::gruvbox(dark))
    }

    /// Build the line streams for `patch` from `source` using the active theme's
    /// syntax palette.
    pub fn with_palette(patch: &FilePatch, source: &SyntaxSource, palette: SyntaxPalette) -> Self {
        Self {
            state: RefCell::new(make_state(patch, source, palette)),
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
fn make_state(patch: &FilePatch, source: &SyntaxSource, palette: SyntaxPalette) -> Option<State> {
    State::new(patch, source, palette)
}

#[cfg(not(feature = "syntax"))]
impl State {
    fn line(&self, _source: Source, _hunk: usize, _index: usize) -> &[Segment] {
        &[]
    }
}

#[cfg(not(feature = "syntax"))]
fn make_state(
    _patch: &FilePatch,
    _source: &SyntaxSource,
    _palette: SyntaxPalette,
) -> Option<State> {
    None
}

#[cfg(feature = "syntax")]
mod imp {
    use super::{
        Arc, CHECKPOINT_EVERY, MAX_LINE_LEN, MAX_REPLAY, OnceLock, Rgb, Segment, Source,
        SyntaxPalette, SyntaxSource, TRUST_AFTER,
    };
    use crate::diff::unified::{FilePatch, Line};
    use syntect::highlighting::{Color, FontStyle, Highlighter, Theme, ThemeSet};
    use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};

    /// Fold every foreground colour in a syntect theme onto the active
    /// theme's nine syntax roles. Dark+ hues are classified to their role
    /// (keywords/deletions red, types/modifications amber, functions/strings
    /// green, variables/renames aqua, numbers/conflicts magenta, comments
    /// muted, plain text ink); anything unknown snaps to the nearest.
    const ROLES: [((u8, u8, u8), usize); 20] = [
        ((0x56, 0x9c, 0xd6), 0), // keyword blue -> red
        ((0xc5, 0x86, 0xc0), 0), // control flow -> red
        ((0x00, 0x00, 0xff), 0),
        ((0x4e, 0xc9, 0xb0), 1), // type teal -> amber
        ((0x26, 0x7f, 0x99), 1),
        ((0xdc, 0xdc, 0xaa), 2), // function yellow -> green
        ((0xd7, 0xba, 0x7d), 2),
        ((0xce, 0x91, 0x78), 2), // string orange -> green
        ((0xa3, 0x15, 0x15), 2),
        ((0x6a, 0x99, 0x55), 8), // comment green -> muted
        ((0x00, 0x80, 0x00), 8),
        ((0xb5, 0xce, 0xa8), 5), // number green -> magenta
        ((0x09, 0x86, 0x58), 5),
        ((0x9c, 0xdc, 0xfe), 3), // variable blue -> blue
        ((0x00, 0x10, 0x80), 3),
        ((0x4f, 0xc1, 0xff), 3),
        ((0xd4, 0xd4, 0xd4), 7), // plain -> ink
        ((0x00, 0x00, 0x00), 7),
        ((0xff, 0xff, 0xff), 7),
        ((0x80, 0x80, 0x80), 8),
    ];

    fn nearest(palette: &SyntaxPalette, fg: Color) -> Rgb {
        let mut best = palette.colors[7];
        let mut best_d = u32::MAX;
        for &p in &palette.colors {
            let dr = fg.r as i32 - p.r as i32;
            let dg = fg.g as i32 - p.g as i32;
            let db = fg.b as i32 - p.b as i32;
            let d = (dr * dr + dg * dg + db * db) as u32;
            if d < best_d {
                best_d = d;
                best = p;
            }
        }
        best
    }

    fn map_color(fg: Color, palette: &SyntaxPalette) -> Rgb {
        if palette.dark
            && let Some(role) = ROLES
                .iter()
                .find(|(src, _)| *src == (fg.r, fg.g, fg.b))
                .map(|(_, role)| *role)
        {
            return palette.colors[role];
        }
        nearest(palette, fg)
    }

    pub struct State {
        syntax_set: &'static SyntaxSet,
        theme: &'static Theme,
        palette: SyntaxPalette,
        old: SideState,
        new: SideState,
    }

    struct SideState {
        /// The side's own file, one line per stream entry, newline included.
        texts: Vec<Arc<str>>,
        /// `[hunk][line] -> stream index`; `None` when there is no line of
        /// this file at that number. Kept rectangular so lookups need no search.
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
        /// True while the parser was restarted at a deep target and may still
        /// be in a construct that opened above it.
        untrusted: bool,
        /// Line at which a restarted stream becomes eligible for trust again.
        trust_after: usize,
    }

    struct Checkpoint {
        at: usize,
        parser: ParseState,
        stack: ScopeStack,
        untrusted: bool,
        trust_after: usize,
    }

    impl State {
        pub fn new(
            patch: &FilePatch,
            source: &SyntaxSource,
            palette: SyntaxPalette,
        ) -> Option<Self> {
            let syntax_set = syntax_set();
            let theme = theme(palette.dark);
            let syntax = resolve_syntax(syntax_set, patch);

            Some(Self {
                syntax_set,
                theme,
                palette,
                old: SideState::new(patch, source.old.as_deref(), syntax, |line| line.old_no),
                new: SideState::new(patch, source.new.as_deref(), syntax, |line| line.new_no),
            })
        }

        /// Parse everything up to the requested line, if it is not cached yet.
        pub fn prepare(&mut self, source: Source, hunk: usize, index: usize) {
            let highlighter = Highlighter::new(self.theme);
            let palette = self.palette;
            let side = match source {
                Source::Old => &mut self.old,
                Source::New => &mut self.new,
            };
            side.prepare(&highlighter, self.syntax_set, hunk, index, palette);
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
            text: Option<&str>,
            syntax: &'static SyntaxReference,
            number: impl Fn(&Line) -> Option<u32>,
        ) -> Self {
            let texts: Vec<Arc<str>> = match text {
                Some(text) => text.split_inclusive('\n').map(Arc::from).collect(),
                None => Vec::new(),
            };
            let mut map = Vec::with_capacity(patch.hunks.len());
            for hunk in &patch.hunks {
                let mut row = Vec::with_capacity(hunk.lines.len());
                for line in &hunk.lines {
                    let flat = number(line)
                        .and_then(|no| no.checked_sub(1))
                        .filter(|index| *index < texts.len() as u32)
                        .map(|index| index as usize);
                    row.push(flat);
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
            palette: SyntaxPalette,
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
                palette,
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
                untrusted: false,
                trust_after: 0,
            }
        }

        /// Put the parser in a position to reach `target` correctly, or as
        /// cheaply as honesty allows. A checkpoint behind the target is always
        /// worth replaying: it is at most `CHECKPOINT_EVERY` lines away.
        fn seek(&mut self, target: usize) {
            if target >= self.cursor {
                if target - self.cursor <= MAX_REPLAY {
                    return;
                }
                self.restart_at(target);
                return;
            }
            if let Some(checkpoint) = self
                .checkpoints
                .iter()
                .rev()
                .find(|checkpoint| checkpoint.at <= target)
            {
                self.parser = checkpoint.parser.clone();
                self.stack = checkpoint.stack.clone();
                self.cursor = checkpoint.at;
                self.untrusted = checkpoint.untrusted;
                self.trust_after = checkpoint.trust_after;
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
            self.untrusted = true;
            self.trust_after = target + TRUST_AFTER;
        }

        /// Parse lines from `cursor` up to and including `upto`, caching each
        /// result and snapshotting the parser along the way.
        fn fold(
            &mut self,
            highlighter: &Highlighter<'_>,
            syntax_set: &SyntaxSet,
            palette: SyntaxPalette,
            texts: &[Arc<str>],
            results: &mut [Option<Vec<Segment>>],
            upto: usize,
        ) {
            while self.cursor <= upto && self.cursor < texts.len() {
                let text = &texts[self.cursor];
                let segments = paint(
                    highlighter,
                    syntax_set,
                    palette,
                    &mut self.parser,
                    &mut self.stack,
                    text,
                );
                let trusted = !self.untrusted;
                if self.untrusted && self.cursor >= self.trust_after && base_stack(&self.stack) {
                    self.untrusted = false;
                }
                results[self.cursor] = Some(if trusted { segments } else { single_span(text) });
                self.cursor += 1;
                if self.cursor.is_multiple_of(CHECKPOINT_EVERY)
                    && !self
                        .checkpoints
                        .iter()
                        .any(|checkpoint| checkpoint.at == self.cursor)
                {
                    self.checkpoints.push(Checkpoint {
                        at: self.cursor,
                        parser: self.parser.clone(),
                        stack: self.stack.clone(),
                        untrusted: self.untrusted,
                        trust_after: self.trust_after,
                    });
                }
            }
        }
    }

    /// A fresh parser cannot know about a construct opened above a jump. Once
    /// no comment, string or markup scope is active, ordinary scopes are safe
    /// to paint again.
    fn base_stack(stack: &ScopeStack) -> bool {
        !stack.as_slice().iter().any(|scope| {
            let name = scope.build_string();
            ["comment", "string", "markup", "text.html"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
        })
    }

    /// Colour one line, advancing the parser state.
    fn paint(
        highlighter: &Highlighter<'_>,
        syntax_set: &SyntaxSet,
        palette: SyntaxPalette,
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
                push(highlighter, palette, stack, &mut segments, region_start, at);
                region_start = at;
            }
            let _ = stack.apply(op);
        }
        if region_start < text.len() {
            push(
                highlighter,
                palette,
                stack,
                &mut segments,
                region_start,
                text.len(),
            );
        }
        trim_trailing_newline(&mut segments, text.trim_end_matches('\n').len());
        segments
    }

    /// Append `start..end` painted with the style the scope stack resolves to,
    /// merging with the previous segment when the colour repeats.
    fn push(
        highlighter: &Highlighter<'_>,
        palette: SyntaxPalette,
        stack: &ScopeStack,
        segments: &mut Vec<Segment>,
        start: usize,
        end: usize,
    ) {
        let style = highlighter.style_for_stack(stack.as_slice());
        let color = Some(map_color(style.foreground, &palette));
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

    fn dark_theme_set() -> &'static ThemeSet {
        static SET: OnceLock<ThemeSet> = OnceLock::new();
        SET.get_or_init(|| {
            let mut reader = std::io::Cursor::new(include_str!("../assets/dark-plus.tmTheme"));
            let theme =
                ThemeSet::load_from_reader(&mut reader).expect("bundled Dark+ theme must parse");
            let mut set = ThemeSet::new();
            set.themes.insert("Dark+".to_owned(), theme);
            set
        })
    }

    fn light_theme_set() -> &'static ThemeSet {
        static SET: OnceLock<ThemeSet> = OnceLock::new();
        SET.get_or_init(ThemeSet::load_defaults)
    }

    fn theme(dark: bool) -> &'static Theme {
        if dark {
            dark_theme_set()
                .themes
                .get("Dark+")
                .expect("bundled Dark+ theme name")
        } else {
            light_theme_set()
                .themes
                .get("InspiredGitHub")
                .expect("bundled light theme name")
        }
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
    fn full_source_seeds_state_from_lines_outside_the_hunk() {
        let full = crate::diff::unified::parse(
            "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1,4 +1,4 @@\n /* open\n-old\n+new\n inside\n */\n",
        )
        .unwrap();
        let source = SyntaxSource::from_patch(&full[0]);
        assert!(source.is_complete(), "full patch should cover both sides");

        let display = crate::diff::unified::parse(
            "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -2,2 +2,2 @@\n-old\n+new\n inside\n",
        )
        .unwrap();
        let styles = PatchStyles::with_source(&display[0], &source, true);
        // The context line at index 2 is line 3 of the new file: a comment
        // opened on line 1, which the display hunk never shows.
        let inside = styles.line(Source::New, 0, 2);
        assert!(
            inside.iter().any(|segment| segment.color
                == Some(Rgb {
                    r: 0x92,
                    g: 0x83,
                    b: 0x74
                })),
            "new-side context should inherit the comment colour: {inside:?}"
        );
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
    fn far_jumps_degrade_without_guessing_colours() {
        // Longer than MAX_REPLAY, so asking for the last line first has to
        // restart the parser at that line rather than read everything before.
        let count = MAX_REPLAY + 500;
        let patch = plain_file(count);
        let styles = PatchStyles::new(&patch, true);
        let last = count; // hunk line 0 is the deleted one

        let started = std::time::Instant::now();
        let tail = styles.line(Source::New, 0, last).to_vec();
        let elapsed = started.elapsed();
        assert!(!tail.is_empty(), "the jump target should still have a span");
        assert!(
            tail.iter().all(|segment| segment.color.is_none()),
            "a restarted parser must not guess colours: {tail:?}"
        );
        assert!(elapsed.as_millis() < 60, "far jump took {elapsed:?}");

        // Continuing forward from the restart point eventually trains the
        // parser again, and never freezes a frame.
        for index in (last - TRUST_AFTER)..last {
            let _ = styles.line(Source::New, 0, index).to_vec();
        }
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

#[cfg(all(test, feature = "syntax"))]
mod palette_tests {
    use super::*;
    use crate::diff::unified;

    /// Colours syntect's Rust grammar produces for a line, as `#rrggbb`.
    fn colours(line: &str) -> Vec<(String, String)> {
        let patch =
            format!("diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -0,0 +1 @@\n+{line}\n");
        let files = unified::parse(&patch).expect("fixture parses");
        let styles = PatchStyles::new(&files[0], true);
        let segments = styles.line(Source::New, 0, 0);
        segments
            .iter()
            .filter_map(|segment| {
                let color = segment.color?;
                Some((
                    line.get(segment.start..segment.end)?.to_owned(),
                    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b),
                ))
            })
            .collect()
    }

    #[test]
    fn colours_follow_the_terminal_palette() {
        let keyword = colours("fn main() {}");
        assert!(
            keyword
                .iter()
                .any(|(text, hex)| text == "fn" && hex == "#fb4934"),
            "`fn` should be a Gruvbox red keyword: {keyword:?}"
        );
        assert!(
            keyword
                .iter()
                .any(|(text, hex)| text == "main" && hex == "#b8bb26"),
            "a function name should be green: {keyword:?}"
        );

        let string = colours("let name = \"value\";");
        assert!(
            string
                .iter()
                .any(|(text, hex)| text == "\"value\"" && hex == "#b8bb26"),
            "a string should be olive green: {string:?}"
        );

        let number = colours("let count = 42;");
        assert!(
            number
                .iter()
                .any(|(text, hex)| text == "42" && hex == "#d3869b"),
            "a number should be magenta: {number:?}"
        );

        let comment = colours("// a note");
        assert_eq!(
            comment,
            vec![("// a note".to_owned(), "#928374".to_owned())],
            "a comment should be the terminal grey"
        );

        let control = colours("if ready { return 1; }");
        assert!(
            control
                .iter()
                .any(|(text, hex)| text == "if" && hex == "#fb4934"),
            "control flow should be red: {control:?}"
        );
    }
}
