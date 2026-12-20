//! The history place: the commit list with its graph column, and the inspector.
//!
//! Both are painted from [`crate::history::History`]; nothing here calls git, so
//! a frame is reproducible from state alone.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::App;
use crate::history::{History, Inspector, relative, short, timestamp};
use crate::term::theme::Theme;
use crate::ui::diff as diffpane;
use crate::ui::layout::{GUTTER, divider, focus_treatment, pane_area};

/// Column widths of the non-subject blocks on a list row.
const AUTHOR_WIDTH: usize = 14;
const DATE_WIDTH: usize = 10;
/// "5y ago" — the widest relative label `relative` produces.
const AGO_WIDTH: usize = 8;
const SHA_WIDTH: usize = 7;
const STATS_WIDTH: usize = 11;

pub fn draw(frame: &mut Frame, app: &mut App, area: Rect) {
    if app.history.inspector.is_some() {
        draw_inspector(frame, app, area);
    } else {
        draw_list(frame, app, area);
    }
}

fn draw_list(frame: &mut Frame, app: &mut App, area: Rect) {
    let theme = &app.theme;
    let header = Rect { height: 1, ..area };
    let body = Rect {
        y: area.y + 1,
        height: area.height.saturating_sub(1),
        ..area
    };

    // Paging and cursor clamping happen in the key handler, which has no
    // terminal: the renderer records how many rows it can show.
    app.history_height = body.height as usize;
    // `reload` may have moved the cursor (it follows the same commit when a new
    // one lands) before the renderer knew the real height, leaving `offset`
    // past the selection. Clamp once here, before anything is borrowed, so the
    // row the cursor is on is always on screen.
    app.history.ensure_visible(app.history_height);
    let history = &app.history;
    draw_list_header(frame, history, theme, header);

    if let Some(error) = &history.error {
        let message = Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled(format!("  {error}"), theme.deleted)),
            Line::from(Span::styled(
                "  press r to try again, esc back to the worktree",
                theme.dim,
            )),
        ]);
        frame.render_widget(message, body);
        return;
    }
    if history.is_empty() {
        let hint = if history.filtered() {
            "  no commits match this filter — esc clears it"
        } else {
            "  no commits yet — the first one appears after your first commit"
        };
        let message = Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled(hint, theme.dim)),
        ]);
        frame.render_widget(message, body);
        return;
    }

    let height = body.height as usize;
    let mut lines = Vec::with_capacity(height);
    for index in history.offset..(history.offset + height).min(history.commits.len()) {
        lines.push(commit_line(
            app,
            index,
            body.width,
            index == history.selected,
        ));
    }
    frame.render_widget(Paragraph::new(lines), body);
}

fn draw_list_header(frame: &mut Frame, history: &History, theme: &Theme, area: Rect) {
    let mut spans = vec![Span::styled(
        " history",
        theme.group.add_modifier(Modifier::BOLD),
    )];
    spans.push(Span::styled(
        format!(
            "  {} commit{}",
            history.commits.len(),
            if history.commits.len() == 1 { "" } else { "s" }
        ),
        theme.dim,
    ));
    if let Some(author) = &history.filter.author {
        spans.push(Span::styled(format!("  author:{author}"), theme.modified));
    }
    if let Some(grep) = &history.filter.grep {
        spans.push(Span::styled(format!("  grep:{grep}"), theme.modified));
    }
    if let Some(path) = &history.filter.path {
        spans.push(Span::styled(format!("  path:{path}"), theme.modified));
    }
    // A pickaxe-only filter narrows the list too; show it so the reader knows
    // why the commits are missing and that `esc` will clear it.
    if let Some(pickaxe) = &history.filter.pickaxe
        && !pickaxe.is_empty()
    {
        spans.push(Span::styled(format!("  code:{pickaxe}"), theme.modified));
    }
    if history.loading {
        spans.push(Span::styled("  loading…", theme.dim));
    } else if !history.exhausted {
        spans.push(Span::styled("  j scrolls for more", theme.dim));
    }
    let hint = if history.filtered() {
        "  a author  / message  p path  esc clear  enter inspect  r refresh"
    } else {
        "  enter inspect  a author  / message  p path  b branch  t tag  x reset  esc back"
    };
    spans.push(Span::styled(hint, theme.dim));
    frame.render_widget(Paragraph::new(vec![Line::from(spans)]), area);
}

/// One commit row: graph, ref pills, subject, then the right-hand columns.
fn commit_line(app: &App, index: usize, width: u16, selected: bool) -> Line<'static> {
    let history = &app.history;
    let theme = &app.theme;
    let Some(commit) = history.commits.get(index) else {
        return Line::default();
    };
    let row = history.graph.rows.get(index);
    let graph_width = history.graph.width.max(1);

    let mut spans: Vec<Span<'static>> = vec![if selected {
        Span::styled("▌", theme.cursor_bar)
    } else {
        Span::raw(" ")
    }];
    if let Some(row) = row {
        let cells = row.cells.iter().collect::<String>();
        // The node gets the branch colour; the rest of the lane plumbing stays
        // dim so a busy graph does not outshine the subjects it annotates.
        let mut rest = String::new();
        let mut node_seen = false;
        for (column, cell) in row.cells.iter().enumerate() {
            if column == row.lane && *cell == crate::history::graph::NODE {
                if !rest.is_empty() {
                    spans.push(Span::styled(std::mem::take(&mut rest), theme.dim));
                }
                spans.push(Span::styled(cell.to_string(), theme.branch));
                node_seen = true;
            } else {
                rest.push(*cell);
            }
        }
        if !rest.is_empty() {
            spans.push(Span::styled(rest, theme.dim));
        }
        if !node_seen {
            spans.push(Span::styled(cells, theme.dim));
        }
    }
    spans.push(Span::raw(
        " ".repeat(graph_width.saturating_sub(spans_width(&spans)) + 1),
    ));

    let (added, deleted) = history.stats.get(index).copied().unwrap_or((0, 0));
    // The absolute date is the fact; the relative one is what makes a list
    // scannable. Both, because either alone lies about something the reader
    // wants: "5y ago" hides the ordering, "2021-03-01" hides "that was ages ago".
    let right = format!(
        "{:<AUTHOR_WIDTH$} {:>DATE_WIDTH$} {:>AGO_WIDTH$} {:<SHA_WIDTH$} {:>STATS_WIDTH$}",
        truncate(&commit.author, AUTHOR_WIDTH),
        date_only(commit.time),
        relative(commit.time, now_seconds()),
        commit.short(),
        stats_label(added, deleted),
    );
    let right_width = AUTHOR_WIDTH + DATE_WIDTH + AGO_WIDTH + SHA_WIDTH + STATS_WIDTH + 4;

    let refs = ref_spans(app, &commit.refs);
    let refs_width: usize = refs
        .iter()
        .map(|span| span.content.width())
        .sum::<usize>()
        .saturating_add(refs.len().saturating_sub(1));
    let used = graph_width + 1 + refs_width + usize::from(!refs.is_empty()) + right_width + 1;
    let subject_room = (width as usize).saturating_sub(used);
    let subject = truncate(&commit.subject, subject_room);

    if !refs.is_empty() {
        spans.extend(refs);
        spans.push(Span::raw(" "));
    }
    // Padded so the right-hand columns line up whatever the subject length.
    spans.push(Span::styled(
        format!("{subject:<subject_room$}"),
        Style::default(),
    ));
    spans.push(Span::styled(right, theme.dim));

    let mut line = Line::from(spans);
    if selected {
        line = Line::from(
            line.spans
                .into_iter()
                .map(|span| Span::styled(span.content, span.style.add_modifier(Modifier::REVERSED)))
                .collect::<Vec<_>>(),
        );
    }
    line
}

/// `2021-03-01` — the list row has no room for the time of day, and the
/// inspector shows it in full.
fn date_only(seconds: i64) -> String {
    let stamp = timestamp(seconds);
    stamp.get(..10).unwrap_or(&stamp).to_owned()
}

fn stats_label(added: u64, deleted: u64) -> String {
    match (added, deleted) {
        (0, 0) => String::new(),
        (0, deleted) => format!("-{deleted}"),
        (added, 0) => format!("+{added}"),
        (added, deleted) => format!("+{added} -{deleted}"),
    }
}

fn ref_spans(app: &App, refs: &[String]) -> Vec<Span<'static>> {
    let theme = &app.theme;
    let mut spans = Vec::new();
    for reference in refs {
        if !spans.is_empty() {
            spans.push(Span::raw(" "));
        }
        if let Some(branch) = reference.strip_prefix("HEAD -> ") {
            spans.push(Span::styled(
                "HEAD",
                theme.selected.add_modifier(Modifier::BOLD),
            ));
            spans.push(Span::styled("→", theme.dim));
            spans.push(Span::styled(branch.to_owned(), theme.branch));
        } else if let Some(tag) = reference.strip_prefix("tag: ") {
            spans.push(Span::styled(tag.to_owned(), theme.renamed));
        } else if *reference == "HEAD" {
            spans.push(Span::styled("HEAD", theme.selected));
        } else if reference.contains('/') {
            spans.push(Span::styled(reference.clone(), theme.modified));
        } else {
            spans.push(Span::styled(reference.clone(), theme.branch));
        }
    }
    spans
}

fn spans_width(spans: &[Span<'static>]) -> usize {
    spans.iter().map(|span| span.content.width()).sum()
}

fn now_seconds() -> i64 {
    crate::history::now()
}

fn truncate(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if text.width() <= width {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let w = ch.width().unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

fn draw_inspector(frame: &mut Frame, app: &mut App, area: Rect) {
    app.history_height = area.height.saturating_sub(1) as usize;
    let theme = app.theme;
    let header_area = Rect { height: 1, ..area };
    let body = Rect {
        y: area.y + 1,
        height: area.height.saturating_sub(1),
        ..area
    };
    // Which pane has the keys, and which one has the room: `z` decides the
    // second, nothing else.
    let focused = app.focus == crate::app::Focus::Inspector;
    if app.zoomed {
        let Some(inspector) = app.history.inspector.as_mut() else {
            return;
        };
        draw_inspector_header(frame, inspector, &theme, header_area, focused);
        diffpane::draw_patch(
            frame,
            inspector.patch.as_mut(),
            &theme,
            body,
            "No file selected.",
            focused,
        );
        return;
    }
    let left_width = (area.width / 3)
        .clamp(26, 46)
        .min(area.width.saturating_sub(12 + GUTTER));
    let columns = Layout::horizontal([
        Constraint::Length(left_width),
        Constraint::Length(GUTTER),
        Constraint::Min(10),
    ])
    .split(body);

    // In this place the commit list is `Worktree` focus and the inspector is
    // `Inspector`: the file column belongs to the first.
    let on_files = app.focus == crate::app::Focus::Worktree;
    let style = app.config.focus;
    let files_area = pane_area(columns[0], style);
    let patch_area = pane_area(columns[2], style);
    // The seam samples the patch, so it must be drawn before the inspector is
    // borrowed mutably for its own columns.
    divider(frame, columns[1], on_files, app);
    let Some(inspector) = app.history.inspector.as_mut() else {
        return;
    };
    draw_inspector_header(frame, inspector, &theme, header_area, true);
    draw_inspector_side(frame, inspector, &theme, files_area, on_files);
    diffpane::draw_patch(
        frame,
        inspector.patch.as_mut(),
        &theme,
        patch_area,
        "No file selected.",
        focused,
    );
    focus_treatment(frame, columns[0], on_files, style, &theme);
    focus_treatment(frame, columns[2], !on_files, style, &theme);
}

fn draw_inspector_header(
    frame: &mut Frame,
    inspector: &Inspector,
    theme: &Theme,
    area: Rect,
    focused: bool,
) {
    let mut spans = vec![Span::styled(
        if focused { "▸" } else { " " },
        theme.selected,
    )];
    spans.push(Span::styled(
        format!(" {}", short(&inspector.oid)),
        theme.branch.add_modifier(Modifier::BOLD),
    ));
    if let Some(detail) = &inspector.detail {
        spans.push(Span::styled(
            format!("  {}", detail.commit.subject),
            Style::default().add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            format!(
                "  {}  {}",
                detail.commit.author,
                timestamp(detail.commit.time)
            ),
            theme.dim,
        ));
    }
    frame.render_widget(Paragraph::new(vec![Line::from(spans)]), area);
}

fn draw_inspector_side(
    frame: &mut Frame,
    inspector: &Inspector,
    theme: &Theme,
    area: Rect,
    focused: bool,
) {
    let [strip, area] = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(area);
    let mut title = vec![Span::styled(if focused { "▌ " } else { "  " }, theme.title)];
    title.push(Span::styled(
        "files",
        if focused { theme.title } else { theme.dim },
    ));
    if let Some(detail) = &inspector.detail {
        title.push(Span::styled(
            format!("  {} changed", detail.files.len()),
            theme.dim,
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(title)), strip);

    let mut lines: Vec<Line<'static>> = Vec::new();
    let Some(detail) = &inspector.detail else {
        let message = inspector
            .error
            .clone()
            .unwrap_or_else(|| "could not read this commit".to_owned());
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(""),
                Line::from(Span::styled(format!("  {message}"), theme.deleted)),
            ]),
            area,
        );
        return;
    };

    lines.push(Line::from(Span::styled(
        format!("commit {}", detail.commit.oid),
        theme.dim,
    )));
    lines.push(Line::from(vec![
        Span::styled("Author: ", theme.dim),
        Span::styled(detail.commit.author.clone(), Style::default()),
        Span::styled(format!(" <{}>", detail.commit.email), theme.dim),
    ]));
    lines.push(Line::from(vec![
        Span::styled("Date:   ", theme.dim),
        Span::styled(timestamp(detail.commit.time), Style::default()),
        Span::styled(
            format!("  {}", relative(detail.commit.time, now_seconds())),
            theme.dim,
        ),
    ]));
    if !detail.commit.refs.is_empty() {
        lines.push(Line::from(vec![
            Span::styled("Refs:   ", theme.dim),
            Span::styled(detail.commit.refs.join(", "), theme.branch),
        ]));
    }
    lines.push(Line::default());
    let wrap = area.width.saturating_sub(2) as usize;
    for line in wrap_text(&detail.commit.body, wrap) {
        lines.push(Line::from(Span::styled(
            format!(" {line}"),
            Style::default(),
        )));
    }
    lines.push(Line::default());
    lines.push(Line::from(vec![
        Span::styled(
            format!("Files {}  ", detail.files.len()),
            theme.group.add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("+{}", detail.insertions), theme.added),
        Span::raw(" "),
        Span::styled(format!("-{}", detail.deletions), theme.deleted),
        Span::styled("   j/k pick  enter open", theme.dim),
    ]));

    let available = area.height as usize;
    let visible = available.saturating_sub(lines.len());
    if visible == 0 {
        frame.render_widget(Paragraph::new(lines), area);
        return;
    }
    let start = inspector
        .offset
        .min(detail.files.len().saturating_sub(visible));
    for (index, file) in detail.files.iter().enumerate().skip(start).take(visible) {
        let selected = index == inspector.selected;
        let flag = if file.binary {
            "B"
        } else if file.insertions > 0 && file.deletions == 0 {
            "A"
        } else if file.deletions > 0 && file.insertions == 0 {
            "D"
        } else {
            "M"
        };
        let counts = if file.binary {
            "binary".to_owned()
        } else {
            format!("+{} -{}", file.insertions, file.deletions)
        };
        let mut style = match flag {
            "A" => theme.added,
            "D" => theme.deleted,
            _ => theme.modified,
        };
        if selected {
            style = style.add_modifier(Modifier::REVERSED);
        }
        lines.push(Line::from(vec![
            if selected {
                Span::styled("▌", theme.cursor_bar)
            } else {
                Span::raw(" ")
            },
            Span::styled(format!(" {flag} "), style),
            Span::styled(truncate(&file.path, wrap.saturating_sub(16)), style),
            Span::styled(format!("  {counts}"), theme.dim),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

/// Greedy word wrap for the commit message; commit bodies are short enough that
/// a simple split on spaces is honest and allocation-free beyond the line.
fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        if paragraph.trim().is_empty() {
            out.push(String::new());
            continue;
        }
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            if line.is_empty() {
                line.push_str(word);
            } else if line.width() + 1 + word.width() <= width {
                line.push(' ');
                line.push_str(word);
            } else {
                out.push(std::mem::take(&mut line));
                line.push_str(word);
            }
        }
        out.push(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_on_words_not_characters() {
        assert_eq!(
            wrap_text("the quick brown foxes jump", 12),
            vec![
                "the quick".to_owned(),
                "brown foxes".to_owned(),
                "jump".to_owned()
            ]
        );
    }

    #[test]
    fn keeps_intentional_blank_lines() {
        assert_eq!(wrap_text("a\n\nb", 20), vec!["a", "", "b"]);
    }

    #[test]
    fn truncation_marks_what_it_cut() {
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("abc", 4), "abc");
    }

    #[test]
    fn stats_labels_omit_a_zero_side() {
        assert_eq!(stats_label(3, 0), "+3");
        assert_eq!(stats_label(0, 2), "-2");
        assert_eq!(stats_label(3, 2), "+3 -2");
        assert_eq!(stats_label(0, 0), "");
    }
}
