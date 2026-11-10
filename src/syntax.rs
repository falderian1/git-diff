//! Syntax highlighting, computed once per file and cached.
//!
//! Two things matter here and both are about **not** doing work per frame:
//!
//! * Highlighting is computed for the whole patch when the file is opened, not
//!   while scrolling. Scrolling then costs nothing but drawing.
//! * The old and new side of a hunk are two different files. Syntect's parser is
//!   sequential, so each side gets its own pass over the lines git gave us;
//!   feeding `-old +new` into one stream would produce nonsense scopes.
//!
//! Above `MAX_LINES` the pass is skipped entirely and the panel header says so.
//! The number comes from measurement, not taste: syntect's regex engine costs
//! roughly 45 µs per line here, so 2 000 patch lines is ≈ 90 ms — about as much
//! latency as opening a file may add before the first paint. A whole-file
//! rewrite of a 50 000-line file takes 2.3 s, which is why there is a cap at all.
//! The `syntax` cargo feature can be turned off to drop syntect (~1.5 MB).

use crate::diff::unified::FilePatch;
#[cfg(feature = "syntax")]
use crate::diff::unified::LineKind;

pub const MAX_LINES: usize = 2_000;

/// One run of characters that shares a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub start: usize,
    pub end: usize,
    /// `None` means "no opinion": the caller uses its own colour for the line
    /// kind. Syntect reports plain-text lines as the theme's default
    /// foreground, and painting every context line in a hard-coded grey would
    /// fight the terminal's own palette.
    pub color: Option<Rgb>,
    pub bold: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// Per-line styles for one patch: `[hunk][line]` for each side.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PatchStyles {
    old: Vec<Vec<Vec<Segment>>>,
    added: Vec<Vec<Vec<Segment>>>,
    /// Set when highlighting was skipped, so the UI can say why.
    pub skipped: Option<&'static str>,
}

impl PatchStyles {
    pub fn removed(&self, hunk: usize, line: usize) -> &[Segment] {
        self.old
            .get(hunk)
            .and_then(|lines| lines.get(line))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn added(&self, hunk: usize, line: usize) -> &[Segment] {
        self.added
            .get(hunk)
            .and_then(|lines| lines.get(line))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
}

#[cfg(feature = "syntax")]
pub fn highlight(patch: &FilePatch, dark: bool) -> PatchStyles {
    if patch.line_count() > MAX_LINES {
        return PatchStyles {
            skipped: Some("syntax highlighting off: file too large"),
            ..PatchStyles::default()
        };
    }

    let syntax_set = two_face::syntax::extra_newlines();
    let theme_set = syntect::highlighting::ThemeSet::load_defaults();
    let theme_name = if dark {
        "base16-ocean.dark"
    } else {
        "InspiredGitHub"
    };
    let Some(theme) = theme_set.themes.get(theme_name) else {
        return PatchStyles {
            skipped: Some("syntax highlighting off: theme unavailable"),
            ..PatchStyles::default()
        };
    };
    let syntax = syntax_set
        .find_syntax_for_file(std::path::Path::new(patch.syntax_path()))
        .ok()
        .flatten()
        .or_else(|| {
            std::path::Path::new(patch.syntax_path())
                .extension()
                .and_then(|ext| ext.to_str())
                .and_then(|ext| syntax_set.find_syntax_by_extension(ext))
        })
        .unwrap_or_else(|| syntax_set.find_syntax_plain_text());

    // Two independent passes; see the module comment.
    let old = pass(&syntax_set, theme, syntax, patch, |kind| {
        matches!(kind, LineKind::Context | LineKind::Del)
    });
    let new = pass(&syntax_set, theme, syntax, patch, |kind| {
        matches!(kind, LineKind::Context | LineKind::Add)
    });

    PatchStyles {
        old,
        added: new,
        skipped: None,
    }
}

#[cfg(feature = "syntax")]
fn pass(
    syntax_set: &syntect::parsing::SyntaxSet,
    theme: &syntect::highlighting::Theme,
    syntax: &syntect::parsing::SyntaxReference,
    patch: &FilePatch,
    wanted: impl Fn(LineKind) -> bool,
) -> Vec<Vec<Vec<Segment>>> {
    use syntect::easy::HighlightLines;

    let mut highlight = HighlightLines::new(syntax, theme);
    // Styles must stay aligned with the hunk's own line indexes, so lines that
    // do not belong to this side get an empty entry instead of being skipped.
    patch
        .hunks
        .iter()
        .map(|hunk| {
            hunk.lines
                .iter()
                .map(|line| {
                    if !wanted(line.kind) {
                        return Vec::new();
                    }
                    // `LinesWithEndings` keeps the newline: syntect's parsers
                    // use it to decide whether a construct continues.
                    let mut text = String::with_capacity(line.text.len() + 1);
                    text.push_str(&line.text);
                    text.push('\n');
                    let Ok(ranges) = highlight.highlight_line(&text, syntax_set) else {
                        return single_span(&text);
                    };
                    let mut segments = Vec::new();
                    let mut offset = 0;
                    for (style, piece) in ranges {
                        let end = offset + piece.len();
                        segments.push(Segment {
                            start: offset,
                            end,
                            color: Some(Rgb {
                                r: style.foreground.r,
                                g: style.foreground.g,
                                b: style.foreground.b,
                            }),
                            bold: style
                                .font_style
                                .contains(syntect::highlighting::FontStyle::BOLD),
                        });
                        offset = end;
                    }
                    trim_trailing_newline(&mut segments, line.text.len());
                    segments
                })
                .collect()
        })
        .collect()
}

#[cfg(feature = "syntax")]
fn single_span(text: &str) -> Vec<Segment> {
    vec![Segment {
        start: 0,
        end: text.strip_suffix('\n').map_or(text.len(), str::len),
        color: None,
        bold: false,
    }]
}

#[cfg(feature = "syntax")]
fn trim_trailing_newline(segments: &mut Vec<Segment>, len: usize) {
    if let Some(last) = segments.last_mut()
        && last.end > len
    {
        last.end = len;
    }
    segments.retain(|segment| segment.end > segment.start);
}

#[cfg(not(feature = "syntax"))]
pub fn highlight(_patch: &FilePatch, _dark: bool) -> PatchStyles {
    PatchStyles::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_styles_are_harmless() {
        let styles = PatchStyles::default();
        assert!(styles.removed(0, 0).is_empty());
        assert!(styles.added(9, 9).is_empty());
    }

    #[cfg(feature = "syntax")]
    #[test]
    fn rust_source_gets_colours() {
        let patch = crate::diff::unified::parse(
            "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-fn main() {}\n+fn main() { println!(\"hi\"); }\n",
        )
        .unwrap();
        let styles = highlight(&patch[0], true);
        assert!(styles.skipped.is_none());
        let added = styles.added(0, 1);
        assert!(!added.is_empty(), "added line should be coloured");
        assert!(added.iter().any(|segment| segment.color.is_some()));
        assert!(
            added
                .iter()
                .all(|segment| segment.end <= patch[0].hunks[0].lines[1].text.len())
        );
    }
}
