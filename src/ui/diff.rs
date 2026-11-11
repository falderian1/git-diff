//! The diff pane: one file, one of three layouts.
//!
//! Everything expensive (parsing, word emphasis, syntax colours) happened when
//! the file was opened. Drawing walks the visible rows only: slice, style,
//! print.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use unicode_width::UnicodeWidthChar;

use crate::app::{App, DiffState};
use crate::diff::unified::LineKind;
use crate::diff::view::{Row, Side};
use crate::syntax::{Segment, Source};
use crate::term::theme::Theme;

pub fn draw(frame: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == crate::app::Focus::Diff;
    draw_patch(
        frame,
        app.diff.as_mut(),
        &app.theme,
        area,
        "Select a file and press enter to see its diff.",
        focused,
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
    focused: bool,
) {
    let Some(diff) = pane else {
        draw_placeholder(frame, theme, area, placeholder);
        return;
    };

    // A one-column margin so the gutter does not sit on the terminal edge, the
    // way the editor keeps a sliver of background left of its line numbers.
    let area = Rect {
        x: area.x + 1,
        width: area.width.saturating_sub(1),
        ..area
    };

    let search_height = u16::from(diff.searching || diff.query.is_some());
    let header_area = Rect { height: 1, ..area };
    let body_area = Rect {
        y: area.y + 1,
        height: area.height.saturating_sub(1 + search_height),
        ..area
    };

    diff.ensure_visible(body_area.height as usize);
    draw_header(frame, diff, theme, header_area, focused);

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
    // The strip keeps the pane's shape when nothing is open: the layout should
    // not move the moment a file is selected.
    let [strip, body] = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(area);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled("  patch", theme.dim))),
        strip,
    );
    let hint = Paragraph::new(vec![
        Line::from(""),
        Line::from(Span::styled(format!("  {hint}"), theme.dim)),
    ]);
    frame.render_widget(hint, body);
}

fn draw_header(frame: &mut Frame, diff: &DiffState, theme: &Theme, area: Rect, focused: bool) {
    // A breadcrumb, like the path VS Code shows above a diff: the state in
    // parentheses is the same word VS Code uses for the two sides.
    let side = diff.subtitle.clone().unwrap_or_else(|| {
        if diff.staged {
            "(Index)".to_owned()
        } else {
            "(Working Tree)".to_owned()
        }
    });
    let mut crumbs = String::new();
    for (index, part) in diff.path.split('/').enumerate() {
        if index > 0 {
            crumbs.push_str(" › ");
        }
        crumbs.push_str(part);
    }

    let mut right = String::new();
    // Sideways scrolling is invisible without a number: say which column the
    // left edge is on, only when it is not the first.
    if diff.pan > 0 {
        right.push_str(&format!("col {} ", diff.pan));
    }
    if diff.added > 0 {
        right.push_str(&format!("+{} ", diff.added));
    }
    if diff.deleted > 0 {
        right.push_str(&format!("-{} ", diff.deleted));
    }
    right.push_str(diff.model.layout.label());

    // The pane that owns the keys gets an accent bar and a bright breadcrumb;
    // everything else about it stays the same, so the header does not jump.
    let mut spans = vec![Span::styled(if focused { "▌ " } else { "  " }, theme.title)];
    spans.push(Span::styled(
        format!("{crumbs} "),
        if focused {
            theme.title
        } else {
            theme.dim.add_modifier(Modifier::BOLD)
        },
    ));
    spans.push(Span::styled(format!("{side} "), theme.dim));
    if diff.visual.is_some() {
        spans.push(Span::styled(
            " lines: space stage  d discard  esc cancel",
            theme.modified,
        ));
    } else if let Some(query) = &diff.query
        && !diff.searching
    {
        let result = match diff.model.find(query, diff.row) {
            Some(row) => format!(" /{query}  row {}", row + 1),
            None => format!(" /{query}  no match"),
        };
        spans.push(Span::styled(result, theme.modified));
    }

    let used: usize = spans
        .iter()
        .flat_map(|span| span.content.chars())
        .map(|ch| ch.width().unwrap_or(0))
        .sum();
    let room = (area.width as usize).saturating_sub(used + right.chars().count() + 1);
    if room > 0 {
        spans.push(Span::raw(" ".repeat(room)));
    }
    let style = if diff.added > 0 && diff.deleted == 0 {
        theme.added
    } else if diff.deleted > 0 && diff.added == 0 {
        theme.deleted
    } else {
        theme.dim
    };
    spans.push(Span::styled(right, style));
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

/// Gutter geometry: the change strip, the number, the sign and one space.
fn gutter_used(numbers: usize, marker: bool) -> usize {
    numbers + 3 + usize::from(marker)
}

fn render_rows(diff: &mut DiffState, theme: &Theme, area: Rect) -> Vec<Line<'static>> {
    let split = diff.model.layout.two_columns();
    // A one-column ruler on the right edge, like the diff marks down the side
    // of VS Code's overview ruler.
    let ruler = 1u16.min(area.width);
    let panes_width = area.width.saturating_sub(ruler);
    // A patch that only adds (or only removes) has one empty column in split
    // mode; giving the populated side both halves is what a person does by
    // hand, and it is the difference between 58 and 118 usable columns.
    let single = diff.model.single;
    let (left_width, right_width) = if single.is_some() {
        (panes_width, panes_width)
    } else if split {
        let half = panes_width.saturating_sub(1) / 2;
        (half, panes_width.saturating_sub(half + 1))
    } else {
        (panes_width, panes_width)
    };
    let numbers = diff.gutter_width();

    // How many text columns a line has once its gutter is taken out. The
    // narrowest of the panes is what clamps the sideways scroll, so a split
    // view cannot pan one side past its own edge.
    let text_columns = if split && single.is_none() {
        right_width
    } else {
        panes_width
    }
    .saturating_sub(gutter_used(numbers, true) as u16);
    diff.text_room = text_columns as usize;
    diff.clamp_pan();

    // The margin column is always there: it holds the cursor bar (and the `v`
    // markers). Older note kept for context: a permanent column would cost
    // every line a character, which is why the bar doubles as the only mark.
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
            Row::Note(text) => lines.push(Line::from(Span::styled(
                format!(
                    "  {text:<width$}",
                    width = area.width.saturating_sub(3) as usize
                ),
                theme.dim,
            ))),
            Row::Line { left, right } => {
                let mark = mark_of(index);
                // A row that only adds lines has no left side, so the marker
                // goes on whichever side exists — otherwise a line selection in
                // split view would be invisible on exactly the rows you select
                // to stage.
                let left_mark = if left.is_some() { mark } else { None };
                let right_mark = if left.is_some() { None } else { mark };
                let mut spans = match single {
                    // One column, full width, and the marker on the side that
                    // actually has the line.
                    Some(crate::diff::view::Pane::Right) => pane(
                        diff,
                        right.as_ref(),
                        false,
                        panes_width,
                        numbers,
                        theme,
                        selected,
                        mark,
                    ),
                    Some(crate::diff::view::Pane::Left) => pane(
                        diff,
                        left.as_ref(),
                        true,
                        panes_width,
                        numbers,
                        theme,
                        selected,
                        mark,
                    ),
                    None => {
                        let mut spans = pane(
                            diff,
                            left.as_ref(),
                            true,
                            left_width,
                            numbers,
                            theme,
                            selected,
                            left_mark,
                        );
                        if split {
                            spans.push(Span::styled("│", theme.dim));
                            spans.extend(pane(
                                diff,
                                right.as_ref(),
                                false,
                                right_width,
                                numbers,
                                theme,
                                selected,
                                right_mark,
                            ));
                        }
                        spans
                    }
                };
                let tick = row.kind();
                let (glyph, style) = match tick {
                    Some(LineKind::Add) => ('▌', theme.bar_add),
                    Some(LineKind::Del) => ('▌', theme.bar_del),
                    _ => (' ', Style::default()),
                };
                spans.push(Span::styled(glyph.to_string(), style));
                lines.push(Line::from(spans));
            }
        }
    }
    lines
}

/// One side of a row, padded to `width` so the wash reaches the pane edge like
/// the editor background does. A `None` side is the empty counterpart of an
/// insertion or a deletion: blank, no number, no strip.
#[allow(clippy::too_many_arguments)]
fn pane(
    diff: &DiffState,
    side: Option<&Side>,
    old_side: bool,
    width: u16,
    numbers: usize,
    theme: &Theme,
    selected: bool,
    mark: Option<char>,
) -> Vec<Span<'static>> {
    let Some(side) = side else {
        return vec![Span::raw(" ".repeat(width as usize))];
    };

    let (base, sign) = match side.kind {
        LineKind::Add => (theme.add_bg, '+'),
        LineKind::Del => (theme.del_bg, '-'),
        _ => (Style::default(), ' '),
    };
    let numbers_style = if selected {
        theme.cursor_gutter
    } else {
        theme.gutter
    };
    // A row that carries no diff wash gets a faint one of its own so the line
    // reads as a block; a washed row keeps its red or green and is picked out by
    // the bar and the bright numbers instead.
    let base = if selected && matches!(side.kind, LineKind::Context) {
        base.patch(theme.cursor_row)
    } else {
        base
    };

    let mut spans = Vec::with_capacity(8);
    // One column in the margin: `▸`/`▪` while `v` selects lines, a bar on the
    // row the cursor is on, blank otherwise. VS Code has no strip column in the
    // gutter, so the cursor needs a mark of its own somewhere.
    let marker = match (mark, selected) {
        (Some(mark), _) => Span::styled(mark.to_string(), theme.selected),
        (None, true) => Span::styled("▌", theme.cursor_bar),
        (None, false) => Span::raw(" "),
    };
    spans.push(marker);
    let number = match side.no {
        Some(no) => format!("{no:>numbers$}"),
        None => " ".repeat(numbers),
    };
    spans.push(Span::styled(format!("{number}{sign} "), numbers_style));

    // Lazily parsed and cached inside `PatchStyles`; only rows on screen are
    // ever asked for, which is what keeps a 50k-line file interactive.
    let source = if old_side { Source::Old } else { Source::New };
    let segments = diff.styles.line(source, side.source.0, side.source.1);
    let used = gutter_used(numbers, true);
    let room = (width as usize).saturating_sub(used);
    // Each side stops panning where its own text ends: a short line in a split
    // view must not slide out of its column just because the other side is
    // long — that would look like the line vanished.
    let line_width = crate::diff::view::display_width(&side.text);
    let pan = diff.pan.min(line_width.saturating_sub(room));
    let text = text_spans(
        &side.text,
        &segments,
        &side.emphasis,
        base,
        theme,
        pan,
        room,
    );
    let text_width: usize = text
        .iter()
        .flat_map(|span| span.content.chars())
        .map(|ch| ch.width().unwrap_or(0))
        .sum();
    spans.extend(text);

    // The wash runs to the pane edge, which is what makes a block read as a
    // block rather than as coloured text.
    let padding = room.saturating_sub(text_width);
    if padding > 0 {
        spans.push(Span::styled(" ".repeat(padding), base));
    }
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
            next = next.patch(if base.bg == theme.add_bg.bg {
                theme.add_word
            } else {
                theme.del_word
            });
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
