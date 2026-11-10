//! The diff pane: one file, one of three layouts.
//!
//! Everything expensive (parsing, word emphasis, syntax colours) happened when
//! the file was opened. Drawing walks the visible rows only: slice, style,
//! print.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use unicode_width::UnicodeWidthChar;

use crate::app::{App, DiffState};
use crate::diff::unified::LineKind;
use crate::diff::view::{Row, Side};
use crate::syntax::{Segment, Source};
use crate::term::theme::Theme;

/// Lines moved by `Ctrl+U` / `Ctrl+D`.
pub const HALF_PAGE: usize = 10;

pub fn draw(frame: &mut Frame, app: &mut App, area: Rect) {
    draw_patch(
        frame,
        app.diff.as_mut(),
        &app.theme,
        area,
        "Select a file and press enter to see its diff.",
    );
}

/// Draw one patch pane. Shared with the history inspector, which shows a
/// commit's patch in exactly this view but with its own navigation state.
pub fn draw_patch(
    frame: &mut Frame,
    pane: Option<&mut DiffState>,
    theme: &Theme,
    area: Rect,
    placeholder: &str,
) {
    let Some(diff) = pane else {
        draw_placeholder(frame, theme, area, placeholder);
        return;
    };

    let search_height = u16::from(diff.searching || diff.query.is_some());
    let header_area = Rect { height: 1, ..area };
    let body_area = Rect {
        y: area.y + 1,
        height: area.height.saturating_sub(1 + search_height),
        ..area
    };

    diff.ensure_visible(body_area.height as usize);
    draw_header(frame, diff, theme, header_area);

    let rows = render_rows(diff, theme, body_area);
    Paragraph::new(rows).render(body_area, frame.buffer_mut());

    if search_height > 0 {
        draw_search(
            frame,
            diff,
            theme,
            Rect {
                y: body_area.y + body_area.height,
                height: 1,
                ..area
            },
        );
    }
}

/// How many body lines the pane can show right now.
pub fn body_height(diff: Option<&DiffState>, area: Rect) -> usize {
    let search = diff
        .map(|diff| u16::from(diff.searching || diff.query.is_some()))
        .unwrap_or(0);
    area.height.saturating_sub(1 + search) as usize
}

fn draw_placeholder(frame: &mut Frame, theme: &Theme, area: Rect, hint: &str) {
    let hint = Paragraph::new(vec![
        Line::from(""),
        Line::from(Span::styled(format!("  {hint}"), theme.dim)),
    ]);
    frame.render_widget(hint, area);
}

fn draw_header(frame: &mut Frame, diff: &DiffState, theme: &Theme, area: Rect) {
    let state = diff.subtitle.clone().unwrap_or_else(|| {
        if diff.staged {
            "staged".to_owned()
        } else {
            "unstaged".to_owned()
        }
    });
    let mut spans = vec![
        Span::styled(
            format!(" {}", diff.path),
            theme.path.add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("  {state}  {}", diff.model.layout.label()),
            theme.dim,
        ),
    ];

    if diff.added > 0 {
        spans.push(Span::styled(format!("  +{}", diff.added), theme.added));
    }
    if diff.deleted > 0 {
        spans.push(Span::styled(format!("  -{}", diff.deleted), theme.deleted));
    }
    if diff.visual.is_some() {
        spans.push(Span::styled(
            "  lines: space stage  d discard  esc cancel",
            theme.modified,
        ));
    }
    if let Some(query) = &diff.query
        && !diff.searching
    {
        let result = match diff.model.find(query, diff.row) {
            Some(row) => format!("  /{query}  row {}", row + 1),
            None => format!("  /{query}  no match"),
        };
        spans.push(Span::styled(result, theme.modified));
    }
    frame.render_widget(Paragraph::new(vec![Line::from(spans)]), area);
}

fn draw_search(frame: &mut Frame, diff: &DiffState, theme: &Theme, area: Rect) {
    let mut spans = vec![Span::styled("/", theme.dim)];
    if let Some(query) = &diff.query {
        spans.push(Span::styled(query.clone(), Style::default()));
    }
    let hint = if diff.searching {
        "  enter find  esc cancel"
    } else {
        "  n next match  esc close"
    };
    spans.push(Span::styled(hint, theme.dim));
    frame.render_widget(Paragraph::new(vec![Line::from(spans)]), area);
}

fn render_rows(diff: &DiffState, theme: &Theme, area: Rect) -> Vec<Line<'static>> {
    let split = diff.model.layout.two_columns();
    let half = area.width.saturating_sub(1) / 2;
    let (left_width, right_width) = if split {
        (half, area.width.saturating_sub(half + 1))
    } else {
        (area.width, area.width)
    };
    let numbers = diff.gutter_width();

    // Line-selection markers are only drawn while `v` is active: a permanent
    // column would cost every line a character of text width for a mode most
    // people never enter.
    let markers = diff.visual.map(|anchor| {
        let cursor = diff.row;
        move |index: usize| -> Option<char> {
            if index == cursor {
                Some('▸')
            } else if index >= anchor.min(cursor) && index <= anchor.max(cursor) {
                Some('▪')
            } else {
                None
            }
        }
    });
    let mark_of = |index: usize| markers.as_ref().and_then(|mark| mark(index));

    let mut lines = Vec::with_capacity(area.height as usize);
    for index in diff.visible_rows(area.height as usize) {
        let Some(row) = diff.model.rows.get(index) else {
            continue;
        };
        let selected = index == diff.row;
        match row {
            Row::Header { text, .. } => {
                let mut style = Style::default().add_modifier(Modifier::REVERSED);
                if selected {
                    style = style.add_modifier(Modifier::BOLD);
                }
                lines.push(Line::from(Span::styled(
                    format!(
                        " {text:<width$}",
                        width = area.width.saturating_sub(1) as usize
                    ),
                    style,
                )));
            }
            Row::Note(text) => lines.push(Line::from(Span::styled(format!("  {text}"), theme.dim))),
            Row::Line { left, right } => {
                let mark = mark_of(index);
                // A row that only adds lines has no left side, so the marker
                // goes on whichever side exists — otherwise a line selection in
                // split or aligned view would be invisible on exactly the rows
                // you select to stage.
                let left_mark = if left.is_some() { mark } else { None };
                let right_mark = if left.is_some() { None } else { mark };
                let mut spans = match left {
                    Some(side) => side_line(
                        diff, side, true, left_width, numbers, theme, selected, left_mark,
                    ),
                    None => Vec::new(),
                };
                if split {
                    pad_to_width(&mut spans, left_width as usize);
                    spans.push(Span::styled("│", theme.dim));
                    if let Some(side) = right {
                        spans.extend(side_line(
                            diff,
                            side,
                            false,
                            right_width,
                            numbers,
                            theme,
                            selected,
                            right_mark,
                        ));
                    }
                }
                lines.push(Line::from(spans));
            }
        }
    }
    lines
}

#[allow(clippy::too_many_arguments)]
fn side_line(
    diff: &DiffState,
    side: &Side,
    old_side: bool,
    width: u16,
    numbers: usize,
    theme: &Theme,
    selected: bool,
    mark: Option<char>,
) -> Vec<Span<'static>> {
    let sign = match side.kind {
        LineKind::Add => '+',
        LineKind::Del => '-',
        _ => ' ',
    };
    let mut base = match side.kind {
        LineKind::Add => theme.added,
        LineKind::Del => theme.deleted,
        _ => Style::default(),
    };
    if selected {
        base = base.add_modifier(Modifier::BOLD);
    }

    let number = match side.no {
        Some(no) => format!("{no:>numbers$}"),
        None => " ".repeat(numbers),
    };
    let gutter = match mark {
        Some(mark) => format!("{mark}{number} {sign} "),
        None => format!("{number} {sign} "),
    };
    let mut spans = vec![Span::styled(gutter, theme.dim)];

    // Lazily parsed and cached inside `PatchStyles`; only rows on screen are
    // ever asked for, which is what keeps a 50k-line file interactive.
    let source = if old_side { Source::Old } else { Source::New };
    let segments = diff.styles.line(source, side.source.0, side.source.1);
    let used = numbers + 3 + usize::from(mark.is_some());
    let room = width.saturating_sub(used as u16) as usize;
    spans.extend(text_spans(
        &side.text,
        &segments,
        &side.emphasis,
        base,
        theme,
        diff.pan,
        room,
    ));
    spans
}

/// One line of text as styled spans: syntax colours, word emphasis, pan and
/// clipping applied while walking characters once.
fn text_spans(
    text: &str,
    segments: &[Segment],
    emphasis: &[std::ops::Range<usize>],
    base: Style,
    theme: &Theme,
    pan: usize,
    room: usize,
) -> Vec<Span<'static>> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut buffer = String::new();
    let mut style = base;
    let mut column = 0usize;
    let mut seen = 0usize;

    for (offset, ch) in text.char_indices() {
        if seen < pan {
            seen += 1;
            continue;
        }
        let width = if ch == '\t' {
            4
        } else {
            ch.width().unwrap_or(0)
        };
        if column + width > room {
            break;
        }
        column += width;
        seen += 1;

        let mut next = base;
        if let Some(segment) = segment_at(segments, offset) {
            if let Some(color) = segment.color.and_then(|rgb| theme.syntax(rgb)) {
                next = next.fg(color);
            }
            if segment.bold {
                next = next.add_modifier(Modifier::BOLD);
            }
        }
        if emphasis.iter().any(|range| range.contains(&offset)) {
            next = next.add_modifier(Modifier::UNDERLINED);
        }

        if next != style && !buffer.is_empty() {
            spans.push(Span::styled(std::mem::take(&mut buffer), style));
        }
        style = next;
        if ch == '\t' {
            buffer.push_str("    ");
        } else {
            buffer.push(ch);
        }
    }

    if !buffer.is_empty() {
        spans.push(Span::styled(buffer, style));
    }
    spans
}

fn segment_at(segments: &[Segment], offset: usize) -> Option<&Segment> {
    segments
        .iter()
        .find(|segment| segment.start <= offset && offset < segment.end)
}

fn pad_to_width(spans: &mut Vec<Span<'static>>, width: usize) {
    let used: usize = spans
        .iter()
        .flat_map(|span| span.content.chars())
        .map(|ch| ch.width().unwrap_or(0))
        .sum();
    if used < width {
        spans.push(Span::raw(" ".repeat(width - used)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::{Rgb, Segment};
    use crate::term::theme::ColorDepth;

    fn colored() -> Vec<Segment> {
        vec![Segment {
            start: 0,
            end: 2,
            color: Some(Rgb { r: 1, g: 2, b: 3 }),
            bold: false,
        }]
    }

    #[test]
    fn syntax_colours_reach_truecolor_terminals() {
        let theme = Theme::new(ColorDepth::TrueColor);
        let spans = text_spans("ab", &colored(), &[], Style::default(), &theme, 0, 10);
        assert_eq!(
            spans.first().and_then(|span| span.style.fg),
            Some(ratatui::style::Color::Rgb(1, 2, 3))
        );
    }

    #[test]
    fn mono_terminals_keep_the_diff_colour() {
        let theme = Theme::new(ColorDepth::Mono);
        let spans = text_spans("ab", &colored(), &[], Style::default(), &theme, 0, 10);
        assert_eq!(spans.first().and_then(|span| span.style.fg), None);
    }
}
