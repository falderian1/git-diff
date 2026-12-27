//! Saved conflict-resolution recipes.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, MouseAction};

pub fn draw(frame: &mut Frame, app: &mut App, selected: usize, area: Rect) {
    let theme = app.theme;
    let width = area.width.saturating_sub(8).min(92);
    let height = (app.recipes.len() as u16 + 5)
        .min(area.height.saturating_sub(4).max(3))
        .min(area.height);
    let panel = Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, panel);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.dim)
        .style(theme.panel)
        .title(Span::styled(
            " merge recipes  ·  enter apply · d delete · esc closes ",
            theme.path,
        ));
    let inner = block.inner(panel);
    frame.render_widget(block, panel);
    if inner.height == 0 || inner.width < 4 {
        return;
    }
    app.mouse_hits
        .push((Rect { height: 1, ..panel }, MouseAction::CloseOverlay));
    let rows = inner.height.saturating_sub(1) as usize;
    let start = selected.saturating_sub(rows.saturating_sub(1));
    let mut lines = Vec::new();
    if app.recipes.is_empty() {
        lines.push(Line::from(Span::styled("  no saved recipes", theme.dim)));
    }
    for (index, recipe) in app.recipes.iter().enumerate().skip(start).take(rows) {
        let active = index == selected;
        let style = if active {
            theme.panel.add_modifier(Modifier::BOLD)
        } else {
            theme.panel
        };
        let name_width = ((inner.width as usize) * 2 / 5).clamp(8, 36);
        let room = (inner.width as usize).saturating_sub(name_width + 7);
        let mut spans = vec![
            Span::styled(
                format!(" {} ", if active { "›" } else { " " }),
                if active { theme.selected } else { theme.dim },
            ),
            Span::styled(
                format!("{:<name_width$}", truncate(&recipe.name, name_width)),
                if active { theme.title } else { theme.path },
            ),
            Span::styled(truncate(&recipe.summary(), room), theme.dim),
        ];
        if active {
            spans = spans
                .into_iter()
                .map(|span| Span::styled(span.content, span.style.patch(theme.selected)))
                .collect();
        }
        lines.push(Line::from(spans).style(style));
        app.mouse_hits.push((
            Rect {
                x: inner.x,
                y: inner.y + (index - start) as u16,
                width: inner.width,
                height: 1,
            },
            MouseAction::OverlayRow(index),
        ));
    }
    frame.render_widget(Paragraph::new(lines).style(theme.panel), inner);
    let footer = if let Some(notice) = &app.notice {
        format!(" {notice}")
    } else {
        format!(
            " j/k move · enter apply · d delete · esc close · {}/{}",
            if app.recipes.is_empty() {
                0
            } else {
                app.recipes.len().min(selected.saturating_add(1))
            },
            app.recipes.len()
        )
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
