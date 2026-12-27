//! Recent commit messages offered to the composer.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::App;

pub fn draw(frame: &mut Frame, app: &mut App, selected: usize, area: Rect) {
    let theme = app.theme;
    let width = area.width.saturating_sub(8).min(88);
    let height = (app.recent_messages.len() as u16 + 5)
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
            " recent commit messages  ·  enter reuses subject/body  ·  esc returns ",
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
    let selected = selected.min(app.recent_messages.len().saturating_sub(1));
    let start = selected.saturating_sub(rows.saturating_sub(1));
    let mut lines = Vec::new();
    if app.recent_messages.is_empty() {
        lines.push(Line::from(Span::styled(
            "  no commit messages yet",
            theme.dim,
        )));
    }
    for (index, message) in app
        .recent_messages
        .iter()
        .enumerate()
        .skip(start)
        .take(rows)
    {
        let active = index == selected;
        let subject = message.lines().next().unwrap_or_default();
        let text = truncate(subject, inner.width.saturating_sub(4) as usize);
        let spans = vec![
            Span::styled(
                format!(" {} ", if active { "›" } else { " " }),
                if active { theme.selected } else { theme.dim },
            ),
            Span::styled(
                text,
                if active {
                    theme.selected.add_modifier(Modifier::BOLD)
                } else {
                    theme.path
                },
            ),
        ];
        lines.push(Line::from(spans).style(theme.panel));
        app.mouse_hits.push((
            Rect {
                x: inner.x,
                y: inner.y + (index - start) as u16,
                width: inner.width,
                height: 1,
            },
            crate::app::MouseAction::OverlayRow(index),
        ));
    }
    frame.render_widget(Paragraph::new(lines).style(theme.panel), inner);
    let footer = format!(
        " j/k move · enter use · esc back · {}/{}",
        app.recent_messages.len().min(selected + 1),
        app.recent_messages.len()
    );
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
