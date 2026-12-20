//! The worktree list: section headings plus one line per entry.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthChar;

use crate::app::{App, Group, HitArea, PaneScroll, Row};
use crate::git::numstat::Stat;
use crate::git::status::Kind;
use crate::term::theme::Theme;

/// The VS Code-style single list: no strip row of its own — the sidebar head
/// (title, branch, commit box) is drawn by the layout above this list, the
/// way the SCM panel carries its own header. Filter and mark state still
/// show, in the counts row the layout keeps under the body.
pub fn draw(frame: &mut Frame, area: Rect, app: &mut App) {
    let positions: Vec<usize> = (0..app.rows.len()).collect();
    app.list_height = area.height as usize;
    app.keep_cursor_visible();
    let mut scroll = PaneScroll {
        offset: app.list_offset,
        height: area.height as usize,
    };
    let mut hits = Vec::new();
    draw_rows(frame, area, app, &positions, &mut scroll, &mut hits, true);
    app.list_offset = scroll.offset;
    app.hit_lists.push(HitArea { area, rows: hits });
}

/// Draw one file pane: a titled strip, then the rows at `positions` (indices
/// into `app.rows`) windowed into `area`. `scroll` and `hits` belong to the
/// caller, so several panes can share a frame without sharing scroll state.
pub fn draw_rows(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    positions: &[usize],
    scroll: &mut PaneScroll,
    hits: &mut Vec<(u16, usize)>,
    vscode: bool,
) {
    if positions.is_empty() {
        draw_empty(frame, area, app);
        return;
    }
    let height = area.height as usize;
    scroll.height = height;
    let (lines, line_at) = list_lines(app, area.width, positions, vscode);
    // A resize can leave the offset past the new window; pull it back before
    // choosing which lines to show.
    scroll.offset = scroll.offset.min(line_at.len().saturating_sub(height));

    // Section gaps cost a row that belongs to no file, so the window is chosen
    // in line space and the cursor is what decides where it starts.
    let mut offset = scroll.offset.min(line_at.len().saturating_sub(1));
    let mut start = line_at.get(offset).copied().unwrap_or(0);
    let cursor_position = positions.iter().position(|row| *row == app.selected);
    let cursor = cursor_position
        .and_then(|position| line_at.get(position))
        .copied()
        .unwrap_or(0);
    while cursor >= start + height && offset + 1 < line_at.len() {
        offset += 1;
        start = line_at[offset];
    }
    while cursor < start && offset > 0 {
        offset -= 1;
        start = line_at[offset];
    }
    let visible = lines
        .into_iter()
        .skip(start)
        .take(height)
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(visible), area);
    scroll.offset = offset;
    // A click lands on a line, not a row: the section gaps belong to the row
    // above them, and the mapping is recorded with the frame that made it.
    hits.clear();
    hits.extend(
        (offset..line_at.len().min(offset + height))
            .map(|row| ((line_at[row].saturating_sub(start)) as u16, positions[row])),
    );
}

/// The one line a pane with no files shows. Kept in one place so every
/// structure says the same thing about an empty bucket or a clean tree.
pub fn draw_empty(frame: &mut Frame, area: Rect, app: &App) {
    let text = if app.filtering_list() {
        "No file matches that filter. Backspace edits it, esc clears it."
    } else if app.snapshot.head.is_unborn() {
        "No commits yet. Create a file and it will show up here."
    } else {
        "Working tree clean."
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(text, app.theme.dim))),
        area,
    );
}

/// A row the way every list in the app draws one: a margin column that holds
/// the cursor bar, the row's own spans, then the selected wash to the edge.
fn with_cursor(
    spans: Vec<Span<'static>>,
    right: Vec<Span<'static>>,
    selected: bool,
    theme: &Theme,
    width: u16,
    vscode: bool,
) -> Line<'static> {
    let mut line = Vec::with_capacity(spans.len() + right.len() + 2);
    if selected {
        // VS Code's selected row is a wash to the edge with no bar; the older
        // structures keep the bar, which reads better at a glance there.
        line.push(Span::styled(
            if vscode { " " } else { "▌" },
            if vscode {
                theme.selected
            } else {
                theme.cursor_bar
            },
        ));
    }
    let text_width = |spans: &[Span<'static>]| -> usize {
        spans
            .iter()
            .flat_map(|span| span.content.chars())
            .map(|ch| ch.width().unwrap_or(0))
            .sum()
    };
    let right_width = text_width(&right);
    // The margin takes one column whether or not the bar is drawn, so paths line
    // up on both the cursor row and the rest.
    let room_for_text =
        (width as usize).saturating_sub(1 + right_width + usize::from(!right.is_empty()));
    let mut spans = spans;
    let mut used = text_width(&spans);
    if used > room_for_text {
        // Cut the tail of the path, not the counts: the numbers are the point.
        let mut budget = room_for_text.saturating_sub(1);
        let mut kept: Vec<Span<'static>> = Vec::with_capacity(spans.len());
        for span in spans.drain(..) {
            let mut content = String::new();
            for ch in span.content.chars() {
                let width = ch.width().unwrap_or(0);
                if budget < width {
                    break;
                }
                budget -= width;
                content.push(ch);
            }
            if !content.is_empty() {
                kept.push(Span::styled(content, span.style));
            }
            if budget == 0 {
                break;
            }
        }
        kept.push(Span::styled("…", theme.dim));
        spans = kept;
        used = text_width(&spans);
    }
    if selected {
        for span in spans {
            let style = span.style.patch(theme.selected);
            line.push(Span::styled(span.content, style));
        }
    } else {
        line.extend(spans);
    }
    let room = (width as usize).saturating_sub(1 + used + right_width);
    if room > 0 || (selected && right_width == 0) {
        let style = if selected {
            theme.selected
        } else {
            Style::default()
        };
        line.push(Span::styled(" ".repeat(room), style));
    }
    if selected {
        for span in right {
            let style = span.style.patch(theme.selected);
            line.push(Span::styled(span.content, style));
        }
    } else {
        line.extend(right);
    }
    Line::from(line)
}

/// `+3 −1` in the colours the diff uses, or `bin` when git counts no lines.
fn counts(stat: Option<Stat>, theme: &Theme) -> Vec<Span<'static>> {
    let Some(stat) = stat else {
        return Vec::new();
    };
    if stat.binary {
        return vec![Span::styled("bin", theme.dim), Span::raw(" ")];
    }
    let mut spans = Vec::with_capacity(3);
    if stat.added > 0 {
        spans.push(Span::styled(format!("+{}", stat.added), theme.added));
    }
    if stat.removed > 0 {
        if !spans.is_empty() {
            spans.push(Span::styled(" ", theme.dim));
        }
        spans.push(Span::styled(format!("-{}", stat.removed), theme.deleted));
    }
    // One column of air before the divider the sidebar draws.
    spans.push(Span::raw(" "));
    spans
}

fn list_lines(
    app: &App,
    width: u16,
    positions: &[usize],
    vscode: bool,
) -> (Vec<Line<'static>>, Vec<usize>) {
    let theme = &app.theme;
    let mut lines = Vec::with_capacity(positions.len() + 4);
    // Position in `positions` → line index: a section gap is a line no row owns.
    let mut row_lines = Vec::with_capacity(positions.len());
    // VS Code folds untracked files into Changes, so the classic sidebar
    // suppresses the Untracked heading when a Changes heading is in the same
    // list. The other structures keep their own headings.
    let folds_untracked = vscode
        && positions.iter().any(|&position| {
            matches!(
                app.rows[position],
                Row::Header {
                    group: Group::Changes,
                    ..
                }
            )
        });

    for &position in positions {
        let row = &app.rows[position];
        let selected = position == app.selected;
        match row {
            Row::Header { group, count } => {
                // One line per row, always: the cursor is a row index, and a
                // spacer row would put the bar on the wrong file. The section
                // mark does the separating instead.
                if !lines.is_empty() {
                    lines.push(Line::default());
                }
                if vscode && *group == Group::Untracked && folds_untracked {
                    // Folded into Changes above: the gap is the only trace.
                    row_lines.push(lines.len());
                    lines.push(Line::default());
                    continue;
                }
                if vscode {
                    let title = match group {
                        Group::Staged => "STAGED CHANGES",
                        Group::Changes => "CHANGES",
                        Group::Conflicts => "MERGE CONFLICTS",
                        Group::Untracked => "UNTRACKED",
                    };
                    let shown = if *group == Group::Changes && folds_untracked {
                        count + app.counts.untracked
                    } else {
                        *count
                    };
                    let spans = vec![
                        Span::styled(" ", theme.dim),
                        Span::styled(title.to_owned(), theme.path.add_modifier(Modifier::BOLD)),
                        Span::styled(" ", theme.dim),
                        Span::styled(format!(" {shown} "), theme.dim.patch(theme.chip_bg)),
                    ];
                    let action = match group {
                        Group::Staged => "− ⋯ ",
                        Group::Changes => "+ ⋯ ",
                        _ => "",
                    };
                    let right = if action.is_empty() {
                        Vec::new()
                    } else {
                        vec![Span::styled(action.to_owned(), theme.dim)]
                    };
                    row_lines.push(lines.len());
                    lines.push(with_cursor(spans, right, false, theme, width, vscode));
                    continue;
                }
                let spans = vec![
                    Span::styled(" ", theme.dim),
                    Span::styled("▎ ", theme.group),
                    Span::styled(group.title().to_owned(), theme.group),
                    Span::styled(format!(" ({count})"), theme.dim),
                ];
                let right = counts(app.group_stat(*group), theme);
                row_lines.push(lines.len());
                lines.push(with_cursor(spans, right, false, theme, width, vscode));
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
                    if marked {
                        Span::styled("* ", theme.title)
                    } else {
                        Span::raw("  ")
                    },
                    Span::raw("  ".repeat(*depth)),
                    Span::styled(if *open { "▾ " } else { "▸ " }, theme.dim),
                    Span::styled(format!("{name}/"), theme.group),
                    Span::styled(format!(" {count}"), theme.dim),
                ];
                if !marked && app.marked.iter().any(|mark| mark.group == *group) {
                    spans.push(Span::styled(" ", theme.dim));
                }
                let right = if vscode {
                    Vec::new()
                } else {
                    counts(app.stat_of(path, *group, true), theme)
                };
                row_lines.push(lines.len());
                lines.push(with_cursor(spans, right, selected, theme, width, vscode));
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
                let mut spans = if vscode {
                    // VS Code's row, without the icon/extension chip: the
                    // mark prefix, indentation, bright basename, directory dim
                    // after it and the status letter at the edge. Line counts
                    // leave the row (the editor head carries them); the mark
                    // prefix stays so a marked file is visible in a text dump.
                    let leaf = entry
                        .path
                        .rsplit('/')
                        .next()
                        .unwrap_or(&entry.path)
                        .to_owned();
                    let mut spans = vec![
                        if marked {
                            Span::styled("* ", theme.title)
                        } else {
                            Span::raw("  ")
                        },
                        Span::raw("  ".repeat(*depth)),
                        Span::styled(leaf.clone(), theme.path),
                    ];
                    if app.layout == crate::cli::Layout::Flat
                        && let Some(dir) = entry.path.rsplit_once('/').map(|(dir, _)| dir)
                        && !dir.is_empty()
                    {
                        spans.push(Span::styled(format!(" {dir}"), theme.dim));
                    }
                    spans
                } else {
                    vec![
                        if marked {
                            Span::styled("* ", theme.title)
                        } else {
                            Span::raw("  ")
                        },
                        Span::raw("  ".repeat(*depth)),
                        Span::styled(indicator.to_string(), theme.for_status(indicator)),
                        Span::raw(" "),
                        Span::styled(name.clone(), theme.path),
                    ]
                };

                if let Some(orig) = &entry.orig_path {
                    spans.push(Span::styled(format!("  <- {orig}"), theme.dim));
                }

                if entry.kind == Kind::Unmerged {
                    spans.push(Span::styled("  conflict", theme.conflict));
                }

                let side = group.unwrap_or(Group::Changes);
                let right = if vscode {
                    // The edited file's size is part of its row, like the
                    // `+3 −1` beside a file in an editor's SCM view; hover
                    // actions stay at the tail so their click targets do not
                    // move. The selected row is the hovered one.
                    let mut right = counts(app.stat_of(&entry.path, side, false), theme);
                    if selected {
                        right.push(Span::styled("+ × ", theme.dim));
                    }
                    right.push(Span::styled(
                        indicator.to_string(),
                        theme.for_status(indicator),
                    ));
                    right
                } else {
                    counts(app.stat_of(&entry.path, side, false), theme)
                };
                row_lines.push(lines.len());
                lines.push(with_cursor(spans, right, selected, theme, width, vscode));
            }
        }
    }

    (lines, row_lines)
}

pub fn draw_strip(frame: &mut Frame, area: Rect, title: &str, focused: bool, app: &App) {
    let theme = &app.theme;
    let mut spans = vec![Span::styled(
        if focused { "▐ " } else { "  " },
        theme.selected,
    )];
    spans.push(Span::styled(
        title,
        if focused { theme.title } else { theme.dim },
    ));
    if focused {
        spans.push(Span::styled(" ▐", theme.selected));
    }
    if app.filtering_list() {
        spans.push(Span::styled(format!("  /{}", app.filter), theme.modified));
    }
    if !app.marked.is_empty() {
        spans.push(Span::styled(
            format!("  {} marked", app.marked.len()),
            theme.selected,
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}
