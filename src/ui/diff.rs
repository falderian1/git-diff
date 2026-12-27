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
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, DiffState};
use crate::diff::unified::LineKind;
use crate::diff::view::{Row, Side};
use crate::syntax::{Segment, Source};
use crate::term::theme::Theme;

pub fn draw(frame: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == crate::app::Focus::Diff;
    if area.height == 0 {
        return;
    }
    // The editor surface, painted first so every span below sits on it.
    fill(frame, area, app.theme.editor_bg);
    let [tab, body] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    draw_tab(frame, app, tab);
    let mut hits = Vec::new();
    draw_patch(
        frame,
        app.diff.as_mut(),
        &app.theme,
        body,
        "Select a file and press enter to see its diff.",
        focused,
        app.config.minimap,
        &mut hits,
    );
    app.mouse_hits.extend(
        hits.into_iter()
            .map(|(rect, row)| (rect, crate::app::MouseAction::DiffRow(row))),
    );
}

/// Fill a rect with one style's background, leaving glyphs and foregrounds.
fn fill(frame: &mut Frame, area: Rect, style: Style) {
    frame.buffer_mut().set_style(area, style);
}

/// The editor tabs: every file opened in this place, preview first-class.
/// The sidebar grey backs the row, the editor grey sits under the tab on
/// show, the way VS Code layers them. A preview tab (following the list
/// cursor) is dim until Enter pins it. Click targets land in
/// `app.hit_tabs` / `app.hit_tab_close` for `App::activate_tab`/`close_tab`.
fn draw_tab(frame: &mut Frame, app: &mut App, area: Rect) {
    let theme = &app.theme;
    fill(frame, area, theme.sidebar_bg);
    struct TabView {
        name: String,
        state: &'static str,
        preview: bool,
        active: bool,
    }
    let side_word = |staged: bool| if staged { "Staged" } else { "Working Tree" };
    let diff_key = app
        .diff
        .as_ref()
        .map(|diff| (diff.path.clone(), diff.staged));
    let views: Vec<TabView> = if app.open_tabs.is_empty() {
        let path = app
            .diff
            .as_ref()
            .map(|diff| diff.path.clone())
            .or_else(|| app.selected_entry().map(|entry| entry.path.clone()));
        match path {
            Some(path) => vec![TabView {
                name: path.rsplit('/').next().unwrap_or(&path).to_owned(),
                state: side_word(app.diff.as_ref().is_some_and(|diff| diff.staged)),
                preview: app.diff.is_none(),
                active: app.diff.is_some(),
            }],
            None => Vec::new(),
        }
    } else {
        app.open_tabs
            .iter()
            .map(|tab| TabView {
                name: tab.path.rsplit('/').next().unwrap_or(&tab.path).to_owned(),
                state: side_word(tab.staged),
                preview: tab.preview,
                active: diff_key
                    .as_ref()
                    .is_some_and(|(path, staged)| *path == tab.path && *staged == tab.staged),
            })
            .collect()
    };

    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut x = area.x;
    for (index, tab) in views.iter().enumerate() {
        let label = format!("{} ({})", tab.name, tab.state);
        let seg_w = (2 + label.width() + 2) as u16;
        if x >= area.x + area.width {
            break;
        }
        let visible_w = seg_w.min(area.x + area.width - x);
        let seg_rect = Rect {
            x,
            width: visible_w,
            ..area
        };
        app.hit_tabs.push((seg_rect, index));
        if visible_w == seg_w {
            app.hit_tab_close.push((
                Rect {
                    x: x + seg_w - 2,
                    width: 2,
                    ..area
                },
                index,
            ));
        }
        let bg = if tab.active {
            theme.editor_bg
        } else {
            theme.sidebar_bg
        };
        // The active tab carries a solid accent cell at its left edge, the
        // terminal spelling of VS Code's top border on the current tab.
        let marker = if tab.active { "▌ " } else { "  " };
        let marker_style = if tab.active {
            theme.title.patch(bg)
        } else {
            theme.sidebar_bg
        };
        spans.push(Span::styled(marker.to_owned(), marker_style));
        let name_style = match (tab.active, tab.preview) {
            (true, true) => theme.path.add_modifier(Modifier::BOLD).patch(bg),
            (true, false) => theme.path.add_modifier(Modifier::BOLD).patch(bg),
            (false, true) => theme.faint.patch(bg),
            (false, false) => theme.dim.patch(bg),
        };
        spans.push(Span::styled(tab.name.clone(), name_style));
        spans.push(Span::styled(
            format!(" ({})", tab.state),
            if tab.active {
                theme.dim.patch(bg)
            } else {
                theme.faint.patch(bg)
            },
        ));
        spans.push(Span::styled(" ×", theme.dim.patch(bg)));
        x += seg_w;
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Draw one patch pane. Shared with the history inspector, which shows a
/// commit's patch in exactly this view but with its own navigation state.
/// Visible model-row rectangles are appended to `hits` so the caller can wire
/// clicks to the right cursor.
#[allow(clippy::too_many_arguments)]
pub fn draw_patch(
    frame: &mut Frame,
    pane: Option<&mut DiffState>,
    theme: &Theme,
    area: Rect,
    placeholder: &str,
    focused: bool,
    minimap: bool,
    hits: &mut Vec<(Rect, usize)>,
) {
    let Some(diff) = pane else {
        draw_placeholder(frame, theme, area, placeholder);
        return;
    };
    fill(frame, area, theme.editor_bg);

    // A one-column margin so the gutter does not sit on the terminal edge, the
    // way the editor keeps a sliver of background left of its line numbers.
    let area = Rect {
        x: area.x + 1,
        width: area.width.saturating_sub(1),
        ..area
    };

    let search_height = u16::from(diff.searching || diff.query.is_some());
    let cols_height = u16::from(diff.model.layout.two_columns() && diff.model.single.is_none());
    let header_area = Rect { height: 1, ..area };
    let cols_area = Rect {
        y: area.y + 1,
        height: cols_height,
        ..area
    };
    let body_area = Rect {
        y: area.y + 1 + cols_height,
        height: area.height.saturating_sub(1 + cols_height + search_height),
        ..area
    };

    diff.ensure_visible(body_area.height as usize);
    draw_header(frame, diff, theme, header_area, focused);
    if cols_height > 0 {
        draw_cols_head(frame, diff, theme, cols_area, minimap);
    }

    let rows = render_rows(diff, theme, body_area, minimap, hits);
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
    let cols = diff
        .map(|diff| u16::from(diff.model.layout.two_columns() && diff.model.single.is_none()))
        .unwrap_or(0);
    area.height.saturating_sub(1 + cols + search) as usize
}

/// The two editor titles above a split patch: `layout.rs · Index` on the left
/// and `layout.rs · Working Tree` on the right, separated by the same seam as
/// the lines below so the two sides read as two files.
fn draw_cols_head(frame: &mut Frame, diff: &DiffState, theme: &Theme, area: Rect, minimap: bool) {
    if area.height == 0 || area.width < 12 {
        return;
    }
    fill(frame, area, theme.editor_bg);
    let base = diff.path.rsplit('/').next().unwrap_or(&diff.path);
    let new_side = diff
        .subtitle
        .as_deref()
        .map(|s| s.trim_matches(['(', ')']))
        .unwrap_or(if diff.staged { "Index" } else { "Working Tree" });
    let old_side = if diff.staged { "HEAD" } else { "Index" };
    let ruler = if minimap { 1u16.min(area.width) } else { 0 };
    let panes_width = area.width.saturating_sub(ruler);
    let half = panes_width.saturating_sub(1) / 2;
    let left_width = half;
    let right_width = panes_width.saturating_sub(half + 1);

    let fit = |text: &str, width: u16| -> String {
        let width = width as usize;
        let mut out = String::new();
        let mut used = 0usize;
        for ch in text.chars() {
            let w = ch.width().unwrap_or(0);
            if used + w > width {
                break;
            }
            out.push(ch);
            used += w;
        }
        if used < width {
            out.push_str(&" ".repeat(width - used));
        }
        out
    };
    let left = fit(&format!(" {base}  ·  {old_side}"), left_width);
    let right = fit(&format!(" {base}  ·  {new_side}"), right_width);
    let spans = vec![
        Span::styled(left, theme.path.add_modifier(Modifier::BOLD)),
        Span::styled("│", theme.dim),
        Span::styled(right, theme.path.add_modifier(Modifier::BOLD)),
    ];
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_placeholder(frame: &mut Frame, theme: &Theme, area: Rect, hint: &str) {
    // A blank strip keeps the pane's shape when nothing is open: the layout
    // should not move the moment a file is selected. The tab row above it
    // (drawn by `draw`) already names the file the preview is loading.
    let [strip, body] = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(area);
    fill(frame, strip, theme.editor_bg);
    frame.render_widget(Paragraph::new(Line::default()), strip);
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
    let parts: Vec<&str> = diff.path.split('/').collect();
    let last = parts.len().saturating_sub(1);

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
    if diff.ignore_whitespace {
        right.push_str("no-ws ");
    }
    if diff.wrap_lines {
        right.push_str("wrap ");
    }
    right.push_str(diff.model.layout.label());

    // Breadcrumb: directories dim, the file bright; the focused pane tints
    // the file with the accent, the way an editor focuses its tab.
    let mut spans = vec![Span::styled(" ", theme.dim)];
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(" › ", theme.gutter));
        }
        let style = if index == last {
            if focused {
                theme.title
            } else {
                theme.path.add_modifier(Modifier::BOLD)
            }
        } else {
            theme.dim
        };
        spans.push(Span::styled((*part).to_owned(), style));
    }
    spans.push(Span::styled(format!(" {side} "), theme.dim));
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
    let context_room = (area.width as usize).saturating_sub(used + right.width() + 2);
    spans.extend(context_spans(diff, context_room, theme));
    let used: usize = spans
        .iter()
        .flat_map(|span| span.content.chars())
        .map(|ch| ch.width().unwrap_or(0))
        .sum();
    let room = (area.width as usize).saturating_sub(used + right.width() + 1);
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

/// The cursor's pinned location, trimmed to whatever header room is left:
/// `fn handle_mouse · Ln 6011/6648`, falling back to just the line when the
/// symbol does not fit.
fn context_spans(diff: &DiffState, room: usize, theme: &Theme) -> Vec<Span<'static>> {
    let Some((line, total, symbol)) = diff.cursor_context() else {
        return Vec::new();
    };
    let location = format!("Ln {line}/{total}");
    let Some(symbol) = symbol else {
        return if 2 + location.width() <= room {
            vec![Span::styled(format!("  {location}"), theme.dim)]
        } else {
            Vec::new()
        };
    };
    let sep = " · ";
    let full = format!("  {symbol}{sep}{location}");
    if full.width() <= room {
        return vec![Span::styled(full, theme.dim)];
    }
    let fixed = 2 + sep.width() + location.width();
    if fixed + 14 <= room {
        let budget = room - fixed;
        let mut clipped = String::new();
        let mut used = 0;
        for ch in symbol.chars() {
            let width = ch.width().unwrap_or(0);
            if used + width + 1 > budget {
                break;
            }
            used += width;
            clipped.push(ch);
        }
        clipped.truncate(clipped.trim_end().len());
        clipped.push('…');
        return vec![Span::styled(
            format!("  {clipped}{sep}{location}"),
            theme.dim,
        )];
    }
    if 2 + location.width() <= room {
        vec![Span::styled(format!("  {location}"), theme.dim)]
    } else {
        Vec::new()
    }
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

fn render_rows(
    diff: &mut DiffState,
    theme: &Theme,
    area: Rect,
    minimap: bool,
    hits: &mut Vec<(Rect, usize)>,
) -> Vec<Line<'static>> {
    if diff.wrap_lines {
        return render_wrapped_rows(diff, theme, area, minimap, hits);
    }
    let split = diff.model.layout.two_columns();
    // A one-column ruler on the right edge when the minimap is enabled.
    let ruler = if minimap { 1u16.min(area.width) } else { 0 };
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
        hits.push((
            Rect {
                x: area.x,
                y: area.y + lines.len() as u16,
                width: area.width,
                height: 1,
            },
            index,
        ));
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
                if ruler > 0 {
                    let tick = row.kind();
                    let (glyph, style) = match tick {
                        Some(LineKind::Add) => ('▌', theme.bar_add),
                        Some(LineKind::Del) => ('▌', theme.bar_del),
                        _ => (' ', Style::default()),
                    };
                    spans.push(Span::styled(glyph.to_string(), style));
                }
                lines.push(Line::from(spans));
            }
        }
    }
    lines
}

/// Wrapped rendering: every row splits into as many visual lines as its
/// longest side needs, with blank gutters on continuation lines and both sides
/// of a split view advancing together.
fn render_wrapped_rows(
    diff: &mut DiffState,
    theme: &Theme,
    area: Rect,
    minimap: bool,
    hits: &mut Vec<(Rect, usize)>,
) -> Vec<Line<'static>> {
    let split = diff.model.layout.two_columns();
    let ruler = if minimap { 1u16.min(area.width) } else { 0 };
    let panes_width = area.width.saturating_sub(ruler);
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
    let left_room = left_width
        .saturating_sub(gutter_used(numbers, true) as u16)
        .max(1) as usize;
    let right_room = right_width
        .saturating_sub(gutter_used(numbers, true) as u16)
        .max(1) as usize;
    let full_room = panes_width
        .saturating_sub(gutter_used(numbers, true) as u16)
        .max(1) as usize;
    let text_columns = if split && single.is_none() {
        right_room
    } else {
        full_room
    };
    diff.text_room = text_columns;
    diff.clamp_pan();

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
    let tick_of = |row: &Row| match row.kind() {
        Some(LineKind::Add) => Some(('▌', theme.bar_add)),
        Some(LineKind::Del) => Some(('▌', theme.bar_del)),
        _ => None,
    };

    let mut lines = Vec::with_capacity(area.height as usize);
    for index in diff.visible_rows(area.height as usize) {
        let Some(row) = diff.model.rows.get(index) else {
            continue;
        };
        let selected = index == diff.row;
        match row {
            Row::Note(text) => {
                hits.push((
                    Rect {
                        x: area.x,
                        y: area.y + lines.len() as u16,
                        width: area.width,
                        height: 1,
                    },
                    index,
                ));
                lines.push(Line::from(Span::styled(
                    format!(
                        "  {text:<width$}",
                        width = area.width.saturating_sub(3) as usize
                    ),
                    theme.dim,
                )));
            }
            Row::Line { left, right } => {
                let mark = mark_of(index);
                let left_mark = if left.is_some() { mark } else { None };
                let right_mark = if left.is_some() { None } else { mark };
                let tick = tick_of(row);
                let single_column = match single {
                    Some(crate::diff::view::Pane::Right) => Some((right.as_ref(), false)),
                    Some(crate::diff::view::Pane::Left) => Some((left.as_ref(), true)),
                    None if !split => Some((left.as_ref(), true)),
                    None => None,
                };
                if let Some((side, old_side)) = single_column {
                    let chunks = wrap_chunk_count(side, full_room);
                    for chunk in 0..chunks {
                        let mut spans = pane_chunk(
                            diff,
                            side,
                            old_side,
                            panes_width,
                            numbers,
                            theme,
                            selected,
                            if old_side {
                                left_mark.or(right_mark)
                            } else {
                                right_mark.or(left_mark)
                            },
                            chunk,
                            full_room,
                        );
                        if chunk == 0 && ruler > 0 {
                            let (glyph, style) = tick.unwrap_or((' ', Style::default()));
                            spans.push(Span::styled(glyph.to_string(), style));
                        }
                        hits.push((
                            Rect {
                                x: area.x,
                                y: area.y + lines.len() as u16,
                                width: area.width,
                                height: 1,
                            },
                            index,
                        ));
                        lines.push(Line::from(spans));
                    }
                } else {
                    let left_chunks = wrap_chunk_count(left.as_ref(), left_room);
                    let right_chunks = wrap_chunk_count(right.as_ref(), right_room);
                    let chunks = left_chunks.max(right_chunks).max(1);
                    for chunk in 0..chunks {
                        let mut spans = pane_chunk(
                            diff,
                            left.as_ref(),
                            true,
                            left_width,
                            numbers,
                            theme,
                            selected,
                            left_mark,
                            chunk,
                            left_room,
                        );
                        spans.push(Span::styled("│", theme.dim));
                        spans.extend(pane_chunk(
                            diff,
                            right.as_ref(),
                            false,
                            right_width,
                            numbers,
                            theme,
                            selected,
                            right_mark,
                            chunk,
                            right_room,
                        ));
                        if chunk == 0 && ruler > 0 {
                            let (glyph, style) = tick.unwrap_or((' ', Style::default()));
                            spans.push(Span::styled(glyph.to_string(), style));
                        }
                        hits.push((
                            Rect {
                                x: area.x,
                                y: area.y + lines.len() as u16,
                                width: area.width,
                                height: 1,
                            },
                            index,
                        ));
                        lines.push(Line::from(spans));
                    }
                }
            }
        }
    }
    lines
}

fn wrap_chunk_count(side: Option<&Side>, room: usize) -> usize {
    let Some(side) = side else {
        return 0;
    };
    let width = crate::diff::view::display_width(&side.text);
    if width == 0 {
        1
    } else {
        width.div_ceil(room.max(1))
    }
}

#[allow(clippy::too_many_arguments)]
fn pane_chunk(
    diff: &DiffState,
    side: Option<&Side>,
    old_side: bool,
    width: u16,
    numbers: usize,
    theme: &Theme,
    selected: bool,
    mark: Option<char>,
    chunk: usize,
    room: usize,
) -> Vec<Span<'static>> {
    let Some(side) = side else {
        return vec![Span::raw(" ".repeat(width as usize))];
    };
    let first = chunk == 0;
    let washed = !theme.colorblind;
    let (base, sign) = match side.kind {
        LineKind::Add if washed => (theme.add_bg, '+'),
        LineKind::Add => (theme.path, '+'),
        LineKind::Del if washed => (theme.del_bg, '-'),
        LineKind::Del => (theme.path, '-'),
        _ => (theme.path, ' '),
    };
    let base = if selected && first && matches!(side.kind, LineKind::Context) {
        base.patch(theme.cursor_row)
    } else {
        base
    };
    let numbers_style = if selected && first {
        theme.cursor
    } else if theme.colorblind && matches!(side.kind, LineKind::Add | LineKind::Del) {
        theme.path.add_modifier(Modifier::BOLD)
    } else {
        theme.gutter
    };
    let mut spans = Vec::new();
    let marker = if first {
        match (mark, selected) {
            (Some(mark), _) => Span::styled(mark.to_string(), theme.selected),
            (None, true) => Span::styled("▌", theme.cursor_bar),
            (None, false) => Span::raw(" "),
        }
    } else {
        Span::raw(" ")
    };
    spans.push(marker);
    if first {
        let number = match side.no {
            Some(no) => format!("{no:>numbers$}"),
            None => " ".repeat(numbers),
        };
        spans.push(Span::styled(format!("{number}{sign} "), numbers_style));
    } else {
        spans.push(Span::raw(" ".repeat(numbers + 2)));
    }
    let source = match side.kind {
        LineKind::Add => Source::New,
        LineKind::Del => Source::Old,
        _ if old_side => Source::Old,
        _ => Source::New,
    };
    let segments = diff.styles.line(source, side.source.0, side.source.1);
    let emphasis: &[std::ops::Range<usize>] = if diff.word_emphasis {
        &side.emphasis
    } else {
        &[]
    };
    let text = text_spans(
        &side.text,
        &segments,
        emphasis,
        base,
        theme,
        chunk * room,
        room,
    );
    let text_width: usize = text
        .iter()
        .flat_map(|span| span.content.chars())
        .map(|ch| ch.width().unwrap_or(0))
        .sum();
    spans.extend(text);
    let used = gutter_used(numbers, true) + text_width;
    let padding = (width as usize).saturating_sub(used);
    let mut padding = padding;
    if first && let Some(blame) = blame_annotation(diff, side) {
        let room = padding.saturating_sub(1);
        let clipped = clip_annotation(&blame, room);
        let clipped_width = clipped.width();
        if clipped_width > 0 && clipped_width <= padding {
            spans.push(Span::styled(" ".repeat(padding - clipped_width), base));
            spans.push(Span::styled(clipped, theme.faint.patch(base)));
            padding = 0;
        }
    }
    if padding > 0 {
        spans.push(Span::styled(" ".repeat(padding), base));
    }
    spans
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
        _ => (theme.path, ' '),
    };
    let numbers_style = if selected { theme.cursor } else { theme.gutter };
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
    // Inline rows all live in the left pane, so the pane cannot decide which
    // file a line came from: an added line belongs to the new stream even
    // when it is drawn on the left.
    let source = match side.kind {
        LineKind::Add => Source::New,
        LineKind::Del => Source::Old,
        _ if old_side => Source::Old,
        _ => Source::New,
    };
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
    let mut padding = padding;
    if let Some(blame) = blame_annotation(diff, side) {
        let space = padding.saturating_sub(1);
        let clipped = clip_annotation(&blame, space);
        let clipped_width = clipped.width();
        if clipped_width > 0 && clipped_width <= padding {
            spans.push(Span::styled(" ".repeat(padding - clipped_width), base));
            spans.push(Span::styled(clipped, theme.faint.patch(base)));
            padding = 0;
        }
    }
    if padding > 0 {
        spans.push(Span::styled(" ".repeat(padding), base));
    }
    spans
}

/// Annotation for one line: only the new-side file has a blame line.
fn blame_annotation(diff: &DiffState, side: &Side) -> Option<String> {
    if !diff.inline_blame || side.kind == LineKind::Del {
        return None;
    }
    let line = side.no? as usize;
    let blame = diff.blame_lines.iter().find(|blame| blame.line == line)?;
    let author: String = blame.author.chars().take(12).collect();
    Some(format!("{author} · {}", crate::history::short(&blame.oid)))
}

fn clip_annotation(text: &str, room: usize) -> String {
    if room < 4 || text.width() <= room {
        return if text.width() <= room {
            text.to_owned()
        } else {
            String::new()
        };
    }
    let mut out = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let width = ch.width().unwrap_or(0);
        if used + width + 1 > room {
            break;
        }
        out.push(ch);
        used += width;
    }
    out.push('…');
    out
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
        let width = if ch == '\t' {
            4
        } else {
            ch.width().unwrap_or(0)
        };
        // `pan` is in display columns (the unit `model.width` and `pan_by`
        // clamp against), so count columns here, not characters. A wide
        // character straddling the boundary is drawn at the left edge.
        if seen + width <= pan {
            seen += width;
            continue;
        }
        if column + width > room {
            break;
        }
        column += width;
        seen += width;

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
            next = if theme.colorblind {
                next.add_modifier(Modifier::UNDERLINED | Modifier::BOLD)
            } else {
                next.add_modifier(Modifier::BOLD)
            };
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
    fn colorblind_emphasis_uses_underline_without_colour_washes() {
        let mut theme = Theme::new(ColorDepth::TrueColor);
        theme.colorblind = true;
        let range = 0usize..2;
        let emphasis = std::slice::from_ref(&range);
        let spans = text_spans("ab", &colored(), emphasis, Style::default(), &theme, 0, 10);
        assert!(
            spans
                .iter()
                .any(|span| span.style.add_modifier.contains(Modifier::UNDERLINED)),
            "emphasis must not rely on colour: {spans:?}"
        );
        assert!(
            spans.iter().all(|span| span.style.bg.is_none()),
            "colorblind mode keeps washes off: {spans:?}"
        );
    }

    #[test]
    fn mono_terminals_keep_the_diff_colour() {
        let theme = Theme::new(ColorDepth::Mono);
        let spans = text_spans("ab", &colored(), &[], Style::default(), &theme, 0, 10);
        assert_eq!(spans.first().and_then(|span| span.style.fg), None);
    }
}
