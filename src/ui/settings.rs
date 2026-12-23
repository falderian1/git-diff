//! The settings popup: nine options, changed in place and written straight
//! away.
//!
//! It is a small opaque panel rather than a full-screen modal — the list and the
//! patch stay on screen around it and redraw as a value cycles, so changing
//! `diff pane` shows the patch relaid out before anything is closed.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Widget};
use unicode_width::UnicodeWidthStr;

use crate::app::App;
use crate::config::{self, Setting};

/// Wide enough for a label, a value and a hint; narrow enough to leave the
/// screen readable around it.
const WIDTH: u16 = 72;

/// Settings matched by the F1 search query, in display order.
pub fn visible_indices(query: &str, config: &config::Config) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return (0..Setting::ALL.len()).collect();
    }
    Setting::ALL
        .iter()
        .enumerate()
        .filter(|(_, setting)| {
            let haystack = format!(
                "{} {} {}",
                setting.label(),
                setting.value(config),
                setting.hint()
            )
            .to_lowercase();
            haystack.contains(&needle) || {
                let mut chars = haystack.chars();
                needle.chars().all(|want| chars.any(|have| have == want))
            }
        })
        .map(|(index, _)| index)
        .collect()
}

pub fn draw(frame: &mut Frame, app: &mut App, area: Rect, selected: usize) {
    let theme = app.theme;
    // A border above and below, one row per setting, and one for the hint.
    // Never grow taller than the terminal: short frames clip instead of
    // drawing outside the buffer.
    let height = (Setting::ALL.len() as u16 + 4).min(area.height);
    let width = WIDTH.min(area.width);
    let popup = Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    };

    // Opaque, not translucent: the popup is drawn one cell at a time over
    // whatever was already there.
    frame.render_widget(Clear, popup);

    let title = if app.can_save {
        " settings  ·  saved as you change them "
    } else {
        " settings  ·  read only (--no-config or --frame) "
    };
    let block = Block::bordered()
        .title(title)
        .border_style(theme.dim)
        .style(theme.panel);
    let inner = block.inner(popup);
    block.render(popup, frame.buffer_mut());
    app.mouse_hits.push((
        Rect { height: 1, ..popup },
        crate::app::MouseAction::CloseOverlay,
    ));

    if inner.height == 0 || inner.width < 4 {
        return;
    }
    // One column of air on each side, so hints never touch the border.
    let inner = Rect {
        x: inner.x + 1,
        width: inner.width - 2,
        ..inner
    };

    // The value sits in a column of its own, so the eye can run down it.
    let label_width = Setting::ALL
        .iter()
        .map(|setting| setting.label().len())
        .max()
        .unwrap_or(0)
        + 2;
    let value_width = 11;
    let hint_width = inner
        .width
        .saturating_sub(label_width as u16 + value_width as u16 + 2) as usize;

    let rows = inner.height.saturating_sub(2) as usize;
    let visible = visible_indices(&app.settings_query, &app.config);
    let position = visible
        .iter()
        .position(|index| *index == selected)
        .unwrap_or(0);
    let first = position.saturating_sub(rows.saturating_sub(1));
    let mut lines: Vec<Line<'static>> = Vec::with_capacity(rows);
    if visible.is_empty() {
        lines.push(
            Line::from(Span::styled(
                format!(" no settings match /{}", app.settings_query.trim()),
                theme.dim,
            ))
            .style(theme.panel),
        );
    }
    for (offset, index) in visible.into_iter().skip(first).take(rows).enumerate() {
        let setting = &Setting::ALL[index];
        let is_selected = index == selected;
        let row_y = inner.y + offset as u16;
        let value_x = inner.x + 2 + label_width as u16;
        let forward_width = (value_width as u16).div_ceil(2);
        app.mouse_hits.push((
            Rect {
                x: inner.x,
                y: row_y,
                width: inner.width,
                height: 1,
            },
            crate::app::MouseAction::SettingRow(index),
        ));
        app.mouse_hits.push((
            Rect {
                x: value_x,
                y: row_y,
                width: forward_width,
                height: 1,
            },
            crate::app::MouseAction::SettingValue(index, false),
        ));
        app.mouse_hits.push((
            Rect {
                x: value_x + forward_width,
                y: row_y,
                width: (value_width as u16).saturating_sub(forward_width),
                height: 1,
            },
            crate::app::MouseAction::SettingValue(index, true),
        ));
        let line = Line::from(vec![
            Span::styled(
                format!("{} ", if is_selected { "›" } else { " " }),
                theme.selected,
            ),
            Span::styled(
                format!("{:<label_width$}", setting.label()),
                if is_selected {
                    theme.panel.add_modifier(Modifier::BOLD)
                } else {
                    theme.panel
                },
            ),
            Span::styled(
                format!("{:<value_width$}", setting.value(&app.config)),
                if is_selected {
                    theme.selected.add_modifier(Modifier::BOLD)
                } else {
                    theme.path.patch(theme.panel)
                },
            ),
            Span::styled(truncate(setting.hint(), hint_width), theme.dim),
        ]);
        lines.push(line.style(theme.panel));
    }

    lines.push(
        Line::from(vec![
            Span::styled(" theme ", theme.dim),
            Span::styled("██", theme.branch),
            Span::raw(" "),
            Span::styled("██", theme.modified),
            Span::raw(" "),
            Span::styled("██", theme.added),
            Span::raw(" "),
            Span::styled("██", theme.deleted),
            Span::raw(" "),
            Span::styled("██", theme.renamed),
            Span::raw(" "),
            Span::styled("██", theme.conflict),
            Span::styled(
                "  branch · change · add · delete · rename · conflict",
                theme.dim,
            ),
        ])
        .style(theme.panel),
    );

    let footer = if app.settings_searching {
        format!(" /{}_   enter keep · esc clear", app.settings_query)
    } else if !app.settings_query.is_empty() {
        format!(
            " /{}  ·  space/←/→ change · j/k move · esc clears · ? keys",
            app.settings_query.trim()
        )
    } else {
        " space or ←/→ change · j/k move · / search · esc closes · ? keys".to_owned()
    };
    let footer_y = inner.y + (lines.len() as u16).min(inner.height.saturating_sub(1));
    if let Some(byte) = footer.find("/ search") {
        let x = inner.x + footer[..byte].width() as u16;
        let width = "/ search".width() as u16;
        app.mouse_hits.push((
            Rect {
                x,
                y: footer_y,
                width: width.min((inner.x + inner.width).saturating_sub(x)),
                height: 1,
            },
            crate::app::MouseAction::StartOverlaySearch,
        ));
    }
    lines.push(Line::from(Span::styled(footer, theme.dim)).style(theme.panel));

    Paragraph::new(lines)
        .style(theme.panel)
        .render(inner, frame.buffer_mut());
}

/// Where the settings are stored — `None` when the file cannot be located.
pub fn location() -> Option<std::path::PathBuf> {
    config::path(None)
}

/// Cut a hint to the room it has, marking what was cut.
fn truncate(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(width.saturating_sub(1)).collect();
    cut.push('…');
    cut
}
