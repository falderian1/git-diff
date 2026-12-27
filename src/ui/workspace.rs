//! Workspace sidebar: one row per open repository tab.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use crate::app::App;
use crate::ui::history::truncate;

pub fn draw(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme;
    frame.buffer_mut().set_style(area, theme.sidebar_bg);
    if area.height == 0 || area.width == 0 {
        return;
    }
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            " workspace",
            theme.group.add_modifier(Modifier::BOLD),
        )))
        .style(theme.sidebar_bg),
        Rect { height: 1, ..area },
    );
    if area.height < 2 {
        return;
    }
    let tab_rows = area.height.saturating_sub(2) as usize;
    for (index, path) in app.workspace_tabs.iter().enumerate().take(tab_rows) {
        let y = area.y + 1 + index as u16;
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        let active = canonical == app.current_repo;
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let name_room = (area.width as usize).saturating_sub(4);
        let name = truncate(&name, name_room);
        let marker = if active { "›" } else { " " };
        let close_x = area.x + area.width.saturating_sub(1);
        let pad = (area.width as usize)
            .saturating_sub(3 + name.width())
            .max(1);
        let spans = vec![
            Span::styled(
                format!(" {marker} "),
                if active { theme.title } else { theme.dim },
            ),
            Span::styled(
                name,
                if active {
                    theme.title.add_modifier(Modifier::BOLD)
                } else {
                    theme.path
                },
            ),
            Span::raw(" ".repeat(pad)),
            Span::styled("×", theme.dim),
        ];
        let spans: Vec<Span<'static>> = if active {
            spans
                .into_iter()
                .map(|span| Span::styled(span.content, span.style.patch(theme.selected)))
                .collect()
        } else {
            spans
        };
        frame.render_widget(
            Paragraph::new(Line::from(spans).style(theme.sidebar_bg)),
            Rect {
                x: area.x,
                y,
                width: area.width,
                height: 1,
            },
        );
        app.hit_workspace_tabs.push((
            Rect {
                x: area.x,
                y,
                width: area.width,
                height: 1,
            },
            index,
        ));
        app.hit_workspace_close.push((
            Rect {
                x: close_x,
                y,
                width: 1,
                height: 1,
            },
            index,
        ));
    }
    if area.height >= 3 {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                truncate(" ctrl+o open", area.width as usize),
                theme.dim,
            )))
            .style(theme.sidebar_bg),
            Rect {
                y: area.y + area.height - 1,
                height: 1,
                ..area
            },
        );
    }
}
