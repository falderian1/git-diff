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

    for (position, row) in app.rows.iter().enumerate() {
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
            Row::Dir {
                group,
                path,
                depth,
                count,
                open,
            } => {
                // Directories are what the tree exists for: the arrow says
                // whether it is folded, and the count says what folding hides.
                let marked = app
                    .marked
                    .iter()
                    .any(|mark| mark.group == *group && mark.path.starts_with(&format!("{path}/")));
                let name = path.rsplit('/').next().unwrap_or(path);
                let mut spans = vec![
                    Span::styled(if marked { "* " } else { "  " }, theme.selected),
                    Span::raw("  ".repeat(*depth)),
                    Span::styled(if *open { "▾ " } else { "▸ " }, theme.dim),
                    Span::styled(format!("{name}/"), theme.group),
                    Span::styled(format!(" {count}"), theme.dim),
                ];
                if !marked && app.marked.iter().any(|mark| mark.group == *group) {
                    spans.push(Span::styled(" ", theme.dim));
                }
                items.push(ListItem::new(Line::from(spans)));
            }
            Row::Entry { index, depth } => {
                let entry = &app.snapshot.entries[*index];
                let indicator = entry.indicator();
                // A one-character mark column: the list highlight is invisible
                // in the depth-independent `--frame` snapshots, and a mark has
                // to be testable there.
                // The row index decides the group, not the path: an `MM` file is
                // listed twice and only one of those rows can be marked.
                let group = app.group_at(position);
                let marked = app
                    .marked
                    .iter()
                    .any(|mark| mark.path == entry.path && Some(mark.group) == group);
                // In the tree the directory above already names the path, so
                // only the leaf is drawn, indented under its folder. Flat keeps
                // the whole path, which is what makes a rename readable there.
                let name = match app.layout {
                    crate::cli::Layout::Flat => entry.path.clone(),
                    crate::cli::Layout::Tree => entry
                        .path
                        .rsplit('/')
                        .next()
                        .unwrap_or(&entry.path)
                        .to_owned(),
                };
                let mut spans = vec![
                    Span::styled(if marked { "* " } else { "  " }, theme.selected),
                    Span::raw("  ".repeat(*depth)),
                    Span::styled(indicator.to_string(), theme.for_status(indicator)),
                    Span::raw(" "),
                    Span::styled(name, theme.path),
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
