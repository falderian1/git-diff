//! The worktree list: section headings plus one line per entry.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, Paragraph};

use crate::app::{App, Row};
use crate::git::status::Kind;

pub fn draw(frame: &mut Frame, area: Rect, app: &mut App) {
    if app.rows.is_empty() {
        let text = if app.snapshot.head.is_unborn() {
            "No commits yet. Create a file and it will show up here."
        } else {
            "Working tree clean."
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(text, app.theme.dim))),
            area,
        );
        return;
    }

    let items = list_items(app);
    let highlight = app.theme.selected;
    let list = List::new(items).highlight_style(highlight);
    frame.render_stateful_widget(list, area, &mut app.list_state);
}

fn list_items(app: &App) -> Vec<ListItem<'static>> {
    let theme = &app.theme;
    let mut items = Vec::with_capacity(app.rows.len());

    for row in &app.rows {
        match row {
            Row::Header { group, count } => {
                // A blank line between sections, never before the first one:
                // four headings stacked flush are hard to scan.
                if !items.is_empty() {
                    items.push(ListItem::new(Line::default()));
                }
                items.push(ListItem::new(Line::from(vec![
                    Span::styled(group.title().to_owned(), theme.group),
                    Span::styled(format!(" ({count})"), theme.dim),
                ])));
            }
            Row::Entry { index, .. } => {
                let entry = &app.snapshot.entries[*index];
                let indicator = entry.indicator();
                let mut spans = vec![
                    Span::raw("  "),
                    Span::styled(indicator.to_string(), theme.for_status(indicator)),
                    Span::raw(" "),
                    Span::styled(entry.path.clone(), theme.path),
                ];

                if let Some(orig) = &entry.orig_path {
                    spans.push(Span::styled(format!("  <- {orig}"), theme.dim));
                }

                if entry.kind == Kind::Unmerged {
                    spans.push(Span::styled("  conflict", theme.conflict));
                }

                items.push(ListItem::new(Line::from(spans)));
            }
        }
    }

    items
}
