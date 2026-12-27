//! Scrollable patch for a selected history range.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};

use crate::app::{App, MouseAction};

pub fn draw(frame: &mut Frame, app: &mut App, title: &str, patch: &str, offset: usize, area: Rect) {
    let theme = app.theme;
    let width = area.width.saturating_sub(6).min(120);
    let height = area.height.saturating_sub(2).max(3).min(area.height);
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
        .title(Span::styled(title.to_owned(), theme.path));
    let inner = block.inner(panel);
    frame.render_widget(block, panel);
    if inner.height == 0 || inner.width < 4 {
        return;
    }
    app.mouse_hits
        .push((Rect { height: 1, ..panel }, MouseAction::CloseOverlay));
    let total = patch.lines().count();
    let rows = inner.height.saturating_sub(1) as usize;
    let max = total.saturating_sub(rows);
    let offset = offset.min(max);
    let mut lines = Vec::new();
    for line in patch.lines().skip(offset).take(rows) {
        lines.push(Line::from(Span::styled(
            line.to_owned(),
            patch_style(line, &theme),
        )));
    }
    frame.render_widget(Paragraph::new(lines).style(theme.panel), inner);
    let footer = format!(
        " j/k scroll · pgdn/pgup page · y copy patch · esc close · lines {}-{}/{}",
        if total == 0 { 0 } else { offset + 1 },
        total.min(offset + rows),
        total
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(footer, theme.dim))).style(theme.panel),
        Rect {
            y: inner.y + inner.height.saturating_sub(1),
            height: 1,
            ..inner
        },
    );
}

fn patch_style(line: &str, theme: &crate::term::theme::Theme) -> Style {
    if line.starts_with("+++") || line.starts_with("---") {
        theme.path
    } else if line.starts_with('+') {
        theme.added
    } else if line.starts_with('-') {
        theme.deleted
    } else if line.starts_with("diff --git") || line.starts_with("@@") || line.starts_with("index ")
    {
        theme.title
    } else {
        theme.panel
    }
}
