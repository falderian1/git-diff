//! `Ctrl+O`: the recent-repositories picker.
//!
//! Entries are the repositories opened before, newest first; the current one
//! is marked. Enter switches the whole app, saving each repository's session.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};

use unicode_width::UnicodeWidthStr;

use crate::app::App;

fn name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn parent(path: &std::path::Path) -> String {
    path.parent()
        .map(|parent| parent.display().to_string())
        .unwrap_or_default()
}

pub fn draw(frame: &mut Frame, app: &mut App, selected: usize, area: Rect) {
    let theme = app.theme;
    let width = area.width.saturating_sub(8).min(78);
    let total_rows = app.recent_repos.len() + app.submodules.len() + 4;
    let height = (total_rows as u16 + 5)
        .min(area.height.saturating_sub(4).max(3))
        .min(area.height);
    let panel = Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    };
    frame.render_widget(ratatui::widgets::Clear, panel);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.dim)
        .style(theme.panel)
        .title(Span::styled(
            " repositories  ·  repo tabs + submodules  ·  ctrl+o  ·  esc closes ",
            theme.path,
        ));
    let inner = block.inner(panel);
    frame.render_widget(block, panel);
    if inner.height == 0 || inner.width < 4 {
        return;
    }
    app.mouse_hits.push((
        Rect { height: 1, ..panel },
        crate::app::MouseAction::CloseOverlay,
    ));

    let rows = inner.height.saturating_sub(1) as usize;
    let repo_count = app.recent_repos.len();
    let total = repo_count + app.submodules.len();
    let start = if rows == 0 {
        0
    } else {
        selected.saturating_sub(rows.saturating_sub(1))
    };
    let mut all_lines: Vec<Line<'static>> = Vec::new();
    all_lines.push(Line::from(Span::styled(
        " repo tabs",
        theme.group.add_modifier(Modifier::BOLD),
    )));
    if app.recent_repos.is_empty() {
        all_lines.push(Line::from(Span::styled(
            "   no repositories remembered yet",
            theme.dim,
        )));
    }
    for (index, path) in app.recent_repos.iter().enumerate() {
        let active = index == selected;
        let is_current = *path == app.current_repo;
        let marker = if is_current {
            "●"
        } else if active {
            "›"
        } else {
            " "
        };
        let name_style = if active {
            theme.selected.add_modifier(Modifier::BOLD)
        } else if is_current {
            theme.title
        } else {
            theme.path
        };
        let detail = parent(path);
        let room = inner.width.saturating_sub(2) as usize;
        let label = name(path);
        let name_width = label.width().min(room.saturating_sub(4));
        let mut spans = vec![
            Span::styled(
                format!(" {marker} "),
                if active { theme.selected } else { theme.title },
            ),
            Span::styled(format!("{label:<name_width$}"), name_style),
        ];
        if !detail.is_empty() && room > name_width + 4 {
            spans.push(Span::styled(
                format!("  {}", truncate(&detail, room - name_width - 2)),
                theme.dim,
            ));
        }
        all_lines.push(Line::from(spans).style(theme.panel));
    }
    all_lines.push(Line::from(Span::styled(
        " submodules",
        theme.group.add_modifier(Modifier::BOLD),
    )));
    if app.submodules.is_empty() {
        all_lines.push(Line::from(Span::styled(
            "   no submodules in this repository",
            theme.dim,
        )));
    }
    for (offset, sub) in app.submodules.iter().enumerate() {
        let index = repo_count + offset;
        let active = index == selected;
        let (glyph, label) = match sub.status {
            '+' => ('+', "different commit"),
            '-' => ('-', "not initialised"),
            'U' => ('!', "conflict"),
            _ => ('✓', "in sync"),
        };
        let mut spans = vec![
            Span::styled(
                format!(" {} ", if active { "›" } else { " " }),
                if active { theme.selected } else { theme.dim },
            ),
            Span::styled(format!("{glyph} "), theme.modified),
            Span::styled(
                sub.path.clone(),
                if active { theme.selected } else { theme.path },
            ),
            Span::styled(
                format!("  {} {}", crate::history::short(&sub.oid), label),
                theme.dim,
            ),
        ];
        if active {
            spans = spans
                .into_iter()
                .map(|span| Span::styled(span.content, span.style.patch(theme.selected)))
                .collect();
        }
        all_lines.push(Line::from(spans).style(theme.panel));
    }
    let visible: Vec<Line<'static>> = all_lines.into_iter().skip(start).take(rows).collect();
    frame.render_widget(Paragraph::new(visible).style(theme.panel), inner);
    for row in 0..rows.min(total) {
        let index = start + row;
        if index < total {
            app.mouse_hits.push((
                Rect {
                    x: inner.x,
                    y: inner.y + row as u16,
                    width: inner.width,
                    height: 1,
                },
                crate::app::MouseAction::OverlayRow(index),
            ));
        }
    }

    let footer = match &app.notice {
        Some(notice) => truncate(notice, inner.width as usize),
        None => format!(
            " ↑↓ select · enter switch/open · d remove recent · u update · s sync · {}/{} · esc closes",
            total.min(selected.saturating_add(1)),
            total
        ),
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            truncate(&footer, inner.width as usize),
            theme.dim,
        )))
        .style(theme.panel),
        Rect {
            y: inner.y + inner.height.saturating_sub(1),
            height: 1,
            ..inner
        },
    );
}

fn truncate(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(width.saturating_sub(1)).collect();
    out.push('…');
    out
}
