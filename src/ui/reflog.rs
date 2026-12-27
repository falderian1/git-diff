//! Undo-history overlay: `git reflog`, newest first.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::App;

pub fn draw(frame: &mut Frame, app: &mut App, selected: usize, area: Rect) {
    let theme = app.theme;
    let width = area.width.saturating_sub(8).min(92);
    let height = (app.reflog.len() as u16 + 5)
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
            " reflog  ·  enter selects · b branch · o checkout · y copy id · esc closes ",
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
    let start = selected.saturating_sub(rows.saturating_sub(1));
    let mut lines = Vec::new();
    if app.reflog.is_empty() {
        lines.push(Line::from(Span::styled("  the reflog is empty", theme.dim)));
    }
    for (index, entry) in app.reflog.iter().enumerate().skip(start).take(rows) {
        let active = index == selected;
        let style = if active {
            theme.panel.add_modifier(Modifier::BOLD)
        } else {
            theme.panel
        };
        let selector_width = 14;
        let sha_width = 8;
        let room = (inner.width as usize).saturating_sub(selector_width + sha_width + 8);
        let subject = truncate(&entry.subject, room);
        let mut spans = vec![
            Span::styled(
                format!(" {} ", if active { "›" } else { " " }),
                if active { theme.selected } else { theme.dim },
            ),
            Span::styled(
                format!(
                    "{:<selector_width$}",
                    truncate(&entry.selector, selector_width)
                ),
                if active { theme.title } else { theme.path },
            ),
            Span::styled(
                format!("{:<sha_width$}", crate::history::short(&entry.oid)),
                theme.branch,
            ),
            Span::styled(subject, theme.path),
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
            crate::app::MouseAction::OverlayRow(index),
        ));
    }
    frame.render_widget(Paragraph::new(lines).style(theme.panel), inner);
    let footer = format!(
        " j/k move · enter select · b branch · o checkout · y copy · r reload · {}/{}",
        app.reflog.len().min(selected.saturating_add(1)),
        app.reflog.len()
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
