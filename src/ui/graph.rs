//! The Graph place: the commit topology gets its own roomy screen, with the
//! selected commit's full details beside it. History stays a dense list.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::App;
use crate::history::{relative, timestamp};
use crate::term::theme::Theme;
use crate::ui::history::{draw_inspector, lane_style, ref_labels, ref_spans, truncate};

const MIN_DETAIL_WIDTH: u16 = 100;
const GUTTER: u16 = 3;
const FIELD_WIDTH: usize = 7;

pub fn draw(frame: &mut Frame, app: &mut App, area: Rect) {
    if app.history.inspector.is_some() {
        draw_inspector(frame, app, area);
        return;
    }
    let theme = app.theme;
    let has_legend = show_legend(app);
    let top = if has_legend { 2 } else { 1 };
    let header = Rect { height: 1, ..area };
    let legend = Rect {
        y: area.y + 1,
        height: 1,
        ..area
    };
    let body = Rect {
        y: area.y + top,
        height: area.height.saturating_sub(top),
        ..area
    };
    let list = list_area(app, area);
    draw_header(frame, app, theme, header);
    if has_legend {
        draw_legend(frame, app, theme, legend);
    }

    if body.width >= MIN_DETAIL_WIDTH && !app.zoomed {
        let columns = Layout::horizontal([
            Constraint::Length(list.width),
            Constraint::Length(GUTTER),
            Constraint::Min(20),
        ])
        .split(body);
        draw_list(frame, app, columns[0]);
        crate::ui::layout::plain_divider(frame, columns[1], &theme);
        draw_detail(frame, app, columns[2]);
    } else {
        draw_list(frame, app, body);
    }
}

/// The left list rect, shared with the layout's click-row hit map.
pub fn list_area(app: &App, work: Rect) -> Rect {
    let top = if show_legend(app) { 2 } else { 1 };
    let body = Rect {
        y: work.y + top,
        height: work.height.saturating_sub(top),
        ..work
    };
    if body.width >= MIN_DETAIL_WIDTH && !app.zoomed {
        let min_detail = 20u16 + GUTTER;
        let width = (body.width as usize * 70 / 100)
            .max(52)
            .min(body.width.saturating_sub(min_detail) as usize) as u16;
        Rect { width, ..body }
    } else {
        body
    }
}

fn draw_header(frame: &mut Frame, app: &App, theme: Theme, area: Rect) {
    let history = &app.history;
    let mut spans = vec![
        Span::styled(" graph", theme.group.add_modifier(Modifier::BOLD)),
        Span::styled(
            format!(
                "  {} commit{}",
                history.commits.len(),
                if history.commits.len() == 1 { "" } else { "s" }
            ),
            theme.dim,
        ),
    ];
    if let Some(author) = &history.filter.author {
        spans.push(Span::styled(format!("  author:{author}"), theme.modified));
    }
    if let Some(grep) = &history.filter.grep {
        spans.push(Span::styled(format!("  grep:{grep}"), theme.modified));
    }
    if let Some(path) = &history.filter.path {
        spans.push(Span::styled(format!("  path:{path}"), theme.modified));
    }
    if let Some(pickaxe) = &history.filter.pickaxe
        && !pickaxe.is_empty()
    {
        spans.push(Span::styled(format!("  code:{pickaxe}"), theme.modified));
    }
    if let Some(branch) = &history.filter.branch {
        spans.push(Span::styled(format!("  ref:{branch}"), theme.modified));
    }
    if let Some(range) = &history.filter.range {
        spans.push(Span::styled(format!("  range:{range}"), theme.modified));
    }
    if let Some(since) = &history.filter.since {
        spans.push(Span::styled(format!("  since:{since}"), theme.modified));
    }
    if let Some(until) = &history.filter.until {
        spans.push(Span::styled(format!("  until:{until}"), theme.modified));
    }
    if let Some((start, end)) = history.selected_range() {
        spans.push(Span::styled(
            format!(
                "  range:{} commit{}",
                end - start + 1,
                if end == start { "" } else { "s" }
            ),
            theme.selected,
        ));
    }
    if history.loading {
        spans.push(Span::styled("  loading…", theme.dim));
    } else if !history.exhausted {
        spans.push(Span::styled("  j loads more", theme.dim));
    }
    if app.zoomed {
        spans.push(Span::styled("  zoom", theme.modified));
    }
    let hint = if history.filtered() {
        "  a author  / message  p path  esc clear  enter inspect"
    } else if app.zoomed {
        "  enter inspect  a author  / message  p path  B/R/d/D filters  b/t refs  M style  z unzoom  esc back"
    } else {
        "  enter inspect  a author  / message  p path  B/R/d/D filters  b/t refs  M style  z zoom  esc back"
    };
    spans.push(Span::styled(hint, theme.dim));
    frame.render_widget(Paragraph::new(vec![Line::from(spans)]), area);
}

/// Newest ref each lane carries in the loaded history: its legend identity.
fn lane_labels(app: &App) -> Vec<(usize, String)> {
    let history = &app.history;
    let Some(max_lane) = history.graph.rows.iter().map(|row| row.lane).max() else {
        return Vec::new();
    };
    let mut names: Vec<Option<String>> = vec![None; max_lane + 1];
    for (commit, row) in history.commits.iter().zip(&history.graph.rows) {
        if names[row.lane].is_some() {
            continue;
        }
        if let Some(label) = ref_labels(app, &commit.refs).first() {
            names[row.lane] = Some(label.text.clone());
        }
    }
    names
        .into_iter()
        .enumerate()
        .filter_map(|(lane, name)| name.map(|text| (lane, text)))
        .collect()
}

/// The legend is only useful when there is more than one lane to name.
fn show_legend(app: &App) -> bool {
    lane_labels(app).len() > 1
}

fn draw_legend(frame: &mut Frame, app: &App, theme: Theme, area: Rect) {
    let entries = lane_labels(app);
    if entries.len() < 2 {
        return;
    }
    let selected_lane = app
        .history
        .graph
        .rows
        .get(app.history.selected)
        .map(|row| row.lane);
    let width = area.width as usize;
    let mut spans: Vec<Span<'static>> = vec![Span::styled(" ", theme.dim)];
    let mut used = 1usize;
    let mut shown = 0usize;
    for (lane, text) in &entries {
        let separator = if shown > 0 { 2 } else { 0 };
        let available = width.saturating_sub(used + separator + 2);
        if available == 0 {
            break;
        }
        let clipped = if text.width() <= available {
            text.clone()
        } else if shown == 0 {
            truncate(text, available)
        } else {
            break;
        };
        if separator == 2 {
            spans.push(Span::raw("  "));
            used += 2;
        }
        let active = selected_lane == Some(*lane);
        let marker_style = lane_style(&theme, *lane).add_modifier(Modifier::BOLD);
        let text_style = if active { theme.title } else { theme.path };
        spans.push(Span::styled(
            crate::history::graph::NODE.to_string(),
            marker_style,
        ));
        spans.push(Span::raw(" "));
        used += 2 + clipped.width();
        spans.push(Span::styled(clipped, text_style));
        shown += 1;
    }
    let remaining = entries.len().saturating_sub(shown);
    if remaining > 0 {
        let overflow = format!("+{remaining}");
        if used + 2 + overflow.width() <= width {
            spans.push(Span::raw("  "));
            spans.push(Span::styled(overflow, theme.dim));
        }
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

pub fn row_height(app: &App, index: usize) -> usize {
    if app
        .history
        .graph
        .rows
        .get(index)
        .is_some_and(|row| row_has_connector(app, row))
    {
        2
    } else {
        1
    }
}

fn row_has_connector(app: &App, row: &crate::history::graph::Row) -> bool {
    if app.config.graph_style == crate::config::GraphStyle::Diagonal {
        !row.diagonal_connectors.is_empty()
    } else {
        !row.connectors.is_empty()
    }
}

fn draw_list(frame: &mut Frame, app: &mut App, area: Rect) {
    let theme = app.theme;
    // Rows are either one line (commit only) or two (commit + connector).
    // The minimum guaranteed count keeps the selected commit on screen before
    // the exact variable-height window is laid out below.
    let min_height = (area.height as usize / 2).max(1);
    app.history.ensure_visible(min_height);
    let diagonal = app.config.graph_style == crate::config::GraphStyle::Diagonal;
    let lane_width = if diagonal {
        crate::history::graph::DIAGONAL_LANE_WIDTH
    } else {
        crate::history::graph::LANE_WIDTH
    };
    let history = &app.history;

    if let Some(error) = &history.error {
        let message = Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled(format!("  {error}"), theme.deleted)),
            Line::from(Span::styled(
                "  press r to try again, esc back to the worktree",
                theme.dim,
            )),
        ]);
        frame.render_widget(message, area);
        return;
    }
    if history.is_empty() {
        let hint = if history.filtered() {
            "  no commits match this filter — esc clears it"
        } else {
            "  no commits yet — the first one appears after your first commit"
        };
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(""),
                Line::from(Span::styled(hint, theme.dim)),
            ]),
            area,
        );
        return;
    }

    let selected_lane = history.graph.rows.get(history.selected).map(|row| row.lane);
    let graph_width = if diagonal {
        history.graph.diagonal_width
    } else {
        history.graph.width
    };
    let lane_count = graph_width.div_ceil(lane_width);
    let mut lines = Vec::with_capacity(area.height as usize);
    let mut lane_hits: Vec<(Rect, usize)> = Vec::new();
    let mut shown = 0usize;
    let mut used = 0usize;
    let budget = area.height as usize;
    for index in history.offset..history.commits.len() {
        let connector = history
            .graph
            .rows
            .get(index)
            .is_some_and(|row| row_has_connector(app, row));
        let height = if connector { 2 } else { 1 };
        if used + height > budget {
            break;
        }
        for lane in 0..lane_count {
            let x = area.x.saturating_add(1 + (lane * lane_width) as u16);
            if x < area.x + area.width {
                let room = (area.x + area.width - x) as usize;
                lane_hits.push((
                    Rect {
                        x,
                        y: area.y + used as u16,
                        width: room.min(lane_width) as u16,
                        height: height as u16,
                    },
                    lane,
                ));
            }
        }
        let selected = index == history.selected;
        lines.push(commit_line(app, index, area.width, selected, selected_lane));
        if connector {
            lines.push(connector_line(app, index, selected_lane));
        }
        used += height;
        shown += 1;
    }
    app.history_height = shown.max(1);
    let offset = history.offset;
    let total = history.commits.len();
    frame.render_widget(Paragraph::new(lines), area);
    app.hit_graph_lanes.extend(lane_hits);
    crate::ui::layout::draw_scrollbar(frame, area, offset, shown.max(1), total, &theme);
}

/// Style graph cells by lane. The selected commit's lane stays bright while
/// other lanes dim, so the branch under the cursor stands out.
fn graph_cells_spans(
    theme: &Theme,
    cells: &[char],
    node_column: Option<usize>,
    selected_lane: Option<usize>,
    lane_width: usize,
    hover_lane: Option<usize>,
) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut run = String::new();
    let mut run_lane = 0usize;
    let mut run_node = false;
    let flush = |spans: &mut Vec<Span<'static>>, run: &mut String, lane: usize, node: bool| {
        if run.is_empty() {
            return;
        }
        let base = lane_style(theme, lane);
        let selected = selected_lane == Some(lane);
        let hovered = hover_lane == Some(lane);
        let style = match (selected || hovered, node) {
            (true, true) => base.add_modifier(Modifier::BOLD),
            (true, false) => {
                if hovered && !selected {
                    base.add_modifier(Modifier::UNDERLINED)
                } else {
                    base
                }
            }
            (false, true) => base,
            (false, false) => base.add_modifier(Modifier::DIM),
        };
        spans.push(Span::styled(std::mem::take(run), style));
    };
    for (column, cell) in cells.iter().enumerate() {
        let lane = column / lane_width;
        let node = node_column == Some(column) && *cell == crate::history::graph::NODE;
        if !run.is_empty() && (lane != run_lane || node != run_node) {
            flush(&mut spans, &mut run, run_lane, run_node);
        }
        run_lane = lane;
        run_node = node;
        run.push(*cell);
    }
    flush(&mut spans, &mut run, run_lane, run_node);
    spans
}

fn commit_line(
    app: &App,
    index: usize,
    width: u16,
    selected: bool,
    selected_lane: Option<usize>,
) -> Line<'static> {
    let history = &app.history;
    let theme = &app.theme;
    let Some(commit) = history.commits.get(index) else {
        return Line::default();
    };
    let in_range = history
        .selected_range()
        .is_some_and(|(start, end)| index >= start && index <= end);
    let mut spans: Vec<Span<'static>> = vec![if selected {
        Span::styled("▌", theme.cursor_bar)
    } else if in_range {
        Span::styled("▪", theme.modified)
    } else {
        Span::raw(" ")
    }];

    let row = history.graph.rows.get(index);
    let mut graph_cells = 0usize;
    let diagonal = app.config.graph_style == crate::config::GraphStyle::Diagonal;
    if let Some(row) = row {
        if diagonal {
            spans.extend(graph_cells_spans(
                theme,
                &row.diagonal_cells,
                Some(row.diagonal_node_column()),
                selected_lane,
                crate::history::graph::DIAGONAL_LANE_WIDTH,
                app.hover_lane,
            ));
            graph_cells = history.graph.diagonal_width.max(row.diagonal_cells.len());
            let pad = graph_cells.saturating_sub(row.diagonal_cells.len());
            if pad > 0 {
                spans.push(Span::raw(" ".repeat(pad)));
            }
        } else {
            spans.extend(graph_cells_spans(
                theme,
                &row.cells,
                Some(row.node_column()),
                selected_lane,
                crate::history::graph::LANE_WIDTH,
                app.hover_lane,
            ));
            graph_cells = history.graph.width.max(row.cells.len());
            let pad = graph_cells.saturating_sub(row.cells.len());
            if pad > 0 {
                spans.push(Span::raw(" ".repeat(pad)));
            }
        }
    }
    // Every row's subject starts after the widest lane, so the text column
    // stays straight instead of jumping with each row's lane count.
    spans.push(Span::raw("  "));
    let graph_used = 1 + graph_cells + 2;

    let remaining = (width as usize).saturating_sub(graph_used);
    let min_subject = match width as usize {
        w if w >= 100 => 24,
        w if w >= 70 => 16,
        _ => 8,
    };
    let refs = ref_spans(app, &commit.refs, remaining.saturating_sub(min_subject));
    let refs_width: usize = refs.iter().map(|span| span.content.width()).sum();
    let refs_extra = if refs.is_empty() { 0 } else { refs_width + 1 };
    let subject_room = remaining.saturating_sub(refs_extra);
    let subject = truncate(&commit.subject, subject_room);

    if !refs.is_empty() {
        spans.extend(refs);
        spans.push(Span::raw(" "));
    }
    spans.push(Span::styled(
        format!("{subject:<subject_room$}"),
        Style::default(),
    ));

    let mut line = Line::from(spans);
    if selected {
        line = Line::from(
            line.spans
                .into_iter()
                .map(|span| Span::styled(span.content, span.style.patch(theme.selected)))
                .collect::<Vec<_>>(),
        );
    }
    line
}

fn connector_line(app: &App, index: usize, selected_lane: Option<usize>) -> Line<'static> {
    let history = &app.history;
    let theme = &app.theme;
    let Some(row) = history.graph.rows.get(index) else {
        return Line::default();
    };
    let diagonal = app.config.graph_style == crate::config::GraphStyle::Diagonal;
    let (cells, lane_width) = if diagonal {
        (
            &row.diagonal_connectors,
            crate::history::graph::DIAGONAL_LANE_WIDTH,
        )
    } else {
        (&row.connectors, crate::history::graph::LANE_WIDTH)
    };
    if cells.is_empty() {
        return Line::default();
    }
    let mut spans = vec![Span::raw(" ")];
    spans.extend(graph_cells_spans(
        theme,
        cells,
        None,
        selected_lane,
        lane_width,
        app.hover_lane,
    ));
    Line::from(spans)
}

fn draw_detail(frame: &mut Frame, app: &mut App, area: Rect) {
    let theme = app.theme;
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut copies: Vec<(Rect, String, &'static str)> = Vec::new();
    let width = (area.width as usize).saturating_sub(2).max(10);

    lines.push(Line::from(Span::styled(
        " commit details",
        theme.group.add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::default());

    let Some(commit) = app.history.selected_commit() else {
        lines.push(Line::from(Span::styled("  no commit selected", theme.dim)));
        frame.render_widget(Paragraph::new(lines), area);
        app.hit_copy.extend(copies);
        return;
    };
    let (added, deleted) = app
        .history
        .stats
        .get(app.history.selected)
        .copied()
        .unwrap_or((0, 0));

    let sha_line = lines.len();
    lines.push(Line::from(vec![
        Span::styled(" ", theme.dim),
        Span::styled(commit.oid.clone(), theme.path.add_modifier(Modifier::BOLD)),
    ]));
    let sha_y = area.y + sha_line as u16;
    if sha_y < area.y + area.height {
        copies.push((
            Rect {
                y: sha_y,
                height: 1,
                ..area
            },
            commit.oid.clone(),
            "the commit id",
        ));
    }
    lines.push(Line::default());

    push_field(
        &mut lines,
        "author",
        &format!("{} <{}>", commit.author, commit.email),
        width,
        &theme,
        Style::default(),
    );
    let when = timestamp(commit.time);
    let ago = relative(commit.time, crate::history::now());
    push_field(
        &mut lines,
        "date",
        &format!("{when}  ({ago})"),
        width,
        &theme,
        Style::default(),
    );
    let parents = if commit.parents.is_empty() {
        "root commit".to_owned()
    } else {
        commit
            .parents
            .iter()
            .map(|oid| crate::history::short(oid))
            .collect::<Vec<_>>()
            .join(" ")
    };
    push_field(
        &mut lines,
        "parents",
        &parents,
        width,
        &theme,
        Style::default(),
    );
    let refs: Vec<String> = ref_labels(app, &commit.refs)
        .into_iter()
        .map(|label| label.text)
        .collect();
    if !refs.is_empty() {
        let start = lines.len();
        let joined = refs.join("  ");
        push_field(&mut lines, "refs", &joined, width, &theme, Style::default());
        let end = lines.len();
        let y = area.y + start as u16;
        let height = (end - start).min((area.y + area.height).saturating_sub(y) as usize);
        if height > 0 {
            copies.push((
                Rect {
                    y,
                    height: height as u16,
                    ..area
                },
                joined,
                "the refs",
            ));
        }
    }
    if let Some(base) = &app.web_base {
        let link = crate::history::web_link(base, commit);
        let start = lines.len();
        push_field(&mut lines, "link", &link, width, &theme, theme.title);
        let end = lines.len();
        let y = area.y + start as u16;
        let height = (end - start).min((area.y + area.height).saturating_sub(y) as usize);
        if height > 0 {
            copies.push((
                Rect {
                    y,
                    height: height as u16,
                    ..area
                },
                link,
                "the commit link",
            ));
        }
    }
    if added > 0 || deleted > 0 {
        let mut parts = Vec::new();
        if added > 0 {
            parts.push(format!("+{added}"));
        }
        if deleted > 0 {
            parts.push(format!("-{deleted}"));
        }
        push_field(
            &mut lines,
            "changes",
            &parts.join(" "),
            width,
            &theme,
            Style::default(),
        );
    }
    lines.push(Line::default());
    let subject_width = width.saturating_sub(1);
    let mut wrapped = Vec::new();
    wrap_into(&commit.subject, subject_width, &mut wrapped);
    for text in wrapped {
        lines.push(Line::from(Span::styled(
            format!(" {text}"),
            theme.path.add_modifier(Modifier::BOLD),
        )));
    }
    if !commit.body.trim().is_empty() {
        lines.push(Line::default());
        let mut wrapped = Vec::new();
        wrap_into(commit.body.trim_end(), subject_width, &mut wrapped);
        for text in wrapped {
            lines.push(Line::from(Span::styled(format!(" {text}"), theme.dim)));
        }
    }
    lines.push(Line::default());
    lines.push(Line::from(Span::styled(
        "  enter opens files and patch",
        theme.faint,
    )));
    frame.render_widget(Paragraph::new(lines), area);
    app.hit_copy.extend(copies);
}

fn push_field(
    lines: &mut Vec<Line<'static>>,
    label: &str,
    value: &str,
    width: usize,
    theme: &Theme,
    style: Style,
) {
    let prefix = format!(" {label:<FIELD_WIDTH$} ");
    let value_width = width.saturating_sub(prefix.width()).max(1);
    let mut wrapped = Vec::new();
    wrap_into(value, value_width, &mut wrapped);
    if wrapped.is_empty() {
        wrapped.push(String::new());
    }
    for (index, text) in wrapped.into_iter().enumerate() {
        let lead = if index == 0 {
            prefix.clone()
        } else {
            " ".repeat(prefix.width())
        };
        lines.push(Line::from(vec![
            Span::styled(lead, theme.dim),
            Span::styled(text, style),
        ]));
    }
}

fn wrap_into(text: &str, width: usize, out: &mut Vec<String>) {
    let width = width.max(1);
    for paragraph in text.split('\n') {
        if paragraph.trim().is_empty() {
            out.push(String::new());
            continue;
        }
        let mut line = String::new();
        let mut used = 0usize;
        for word in paragraph.split_whitespace() {
            let mut remaining = word;
            loop {
                let word_width = remaining.width();
                if used == 0 {
                    if word_width <= width {
                        line.push_str(remaining);
                        used = word_width;
                        break;
                    }
                    let mut cut = 0usize;
                    let mut columns = 0usize;
                    for (index, ch) in remaining.char_indices() {
                        let w = ch.width().unwrap_or(0);
                        if columns + w > width {
                            break;
                        }
                        columns += w;
                        cut = index + ch.len_utf8();
                    }
                    if cut == 0 {
                        cut = remaining
                            .chars()
                            .next()
                            .map_or(remaining.len(), char::len_utf8);
                    }
                    out.push(remaining[..cut].to_owned());
                    remaining = &remaining[cut..];
                    if remaining.is_empty() {
                        break;
                    }
                    continue;
                }
                if used + 1 + word_width <= width {
                    line.push(' ');
                    line.push_str(remaining);
                    used += 1 + word_width;
                    break;
                }
                out.push(std::mem::take(&mut line));
                used = 0;
            }
        }
        if !line.is_empty() {
            out.push(line);
        }
    }
}
