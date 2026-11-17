//! Screen frame: a two-line header, the sidebar and diff panes, a footer.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::symbols;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::app::{
    App, Confirm, Focus, Group, HitArea, Overlay, PaneScroll, Place, Row, WorktreePane,
};
use crate::cli::{Chrome, FrameStyle, Layout as SidebarLayout, WorktreeStructure};
use crate::git::jobs::JobState;
use crate::git::status::{Counts, Head};
use crate::term::theme::Theme;
use crate::ui::{branches, commit, diff, help, history, merge, settings, stash, worktree};

/// The sidebar is sized for real paths (`src/parse/normalize.rs` fits) without
/// eating the diff pane on a narrow terminal.
fn sidebar_width(width: u16, diff_open: bool) -> u16 {
    // The list always stays on screen — it is how you pick the next file — but
    // a side-by-side patch needs columns, so it narrows to a reading column
    // while a diff is open.
    if diff_open {
        (width / 6).clamp(24, 30).min(width.saturating_sub(48))
    } else {
        (width / 3).clamp(20, 40).min(width.saturating_sub(24))
    }
}

/// Three cells between panes: air, a rule, air. The rule stays heavy while the
/// pane on its left owns the keys, so focus is still visible at a glance.
pub(crate) const GUTTER: u16 = 3;

fn rule_style(owns_keys: bool, theme: &Theme) -> Style {
    if owns_keys { theme.title } else { theme.dim }
}

/// A vertical divider centred in its gutter.
pub(crate) fn divider(frame: &mut Frame, area: Rect, owns_keys: bool, theme: &Theme) {
    if area.width == 0 {
        return;
    }
    let line = Rect {
        x: area.x + area.width / 2,
        width: 1,
        ..area
    };
    let block = Block::new()
        .borders(Borders::LEFT)
        .border_set(if owns_keys {
            symbols::border::Set {
                vertical_left: "┃",
                ..symbols::border::PLAIN
            }
        } else {
            symbols::border::PLAIN
        })
        .border_style(rule_style(owns_keys, theme));
    frame.render_widget(block, line);
}

/// A horizontal divider centred in its gutter, for panes stacked vertically.
pub(crate) fn horizontal_divider(frame: &mut Frame, area: Rect, owns_keys: bool, theme: &Theme) {
    if area.height == 0 {
        return;
    }
    let line = Rect {
        y: area.y + area.height / 2,
        height: 1,
        ..area
    };
    let block = Block::new()
        .borders(Borders::TOP)
        .border_set(if owns_keys {
            symbols::border::Set {
                horizontal_top: "━",
                ..symbols::border::PLAIN
            }
        } else {
            symbols::border::PLAIN
        })
        .border_style(rule_style(owns_keys, theme));
    frame.render_widget(block, line);
}

/// A rule at the bottom of the gutter. A zero-height gutter (`tight`) draws
/// nothing; `hairline` is one dim row, `spaced` adds air above it, and `heavy`
/// adds air plus an accented double rule.
fn section_rule(frame: &mut Frame, gutter: Rect, style: FrameStyle, theme: &Theme) {
    if gutter.height == 0 {
        return;
    }
    let line = Rect {
        y: gutter.y + gutter.height - 1,
        height: 1,
        ..gutter
    };
    let block = match style {
        FrameStyle::Heavy => Block::new()
            .borders(Borders::TOP)
            .border_set(symbols::border::Set {
                horizontal_top: "━",
                ..symbols::border::PLAIN
            })
            .border_style(theme.title),
        FrameStyle::Hairline | FrameStyle::Spaced => {
            Block::new().borders(Borders::TOP).border_style(theme.dim)
        }
        FrameStyle::Tight => return,
    };
    frame.render_widget(block, line);
}

/// Draw one titled file pane and hand its scroll and click map back to the
/// caller, so several panes can share a frame without sharing scroll state.
fn file_pane(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    focused: bool,
    positions: &[usize],
    scroll: PaneScroll,
    app: &App,
) -> (PaneScroll, HitArea) {
    let [strip, list] = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(area);
    worktree::draw_strip(frame, strip, title, focused, app);
    let mut scroll = scroll;
    let mut rows = Vec::new();
    worktree::draw_rows(frame, list, app, positions, &mut scroll, &mut rows);
    (scroll, HitArea { area: list, rows })
}

/// Dispatch the changes body to the chosen structure.
fn draw_changes(frame: &mut Frame, body: Rect, app: &mut App) {
    match app.structure {
        WorktreeStructure::Classic => draw_classic(frame, body, app),
        WorktreeStructure::SectionRail => draw_section_rail(frame, body, app),
        WorktreeStructure::HorizontalBand => draw_horizontal_band(frame, body, app),
        WorktreeStructure::StackedWorkbench => draw_stacked(frame, body, app),
    }
}

/// Today's single file list beside the patch, moved here verbatim.
fn draw_classic(frame: &mut Frame, body: Rect, app: &mut App) {
    let width = sidebar_width(body.width, app.diff.is_some());
    let panes = Layout::horizontal([
        Constraint::Length(width),
        Constraint::Length(GUTTER),
        Constraint::Min(10),
    ])
    .split(body);

    worktree::draw(frame, panes[0], app);
    let list_owns_keys = app.focus == Focus::Worktree && app.diff.is_some();
    divider(frame, panes[1], list_owns_keys, &app.theme);
    app.hit_diff = Some(panes[2]);
    diff::draw(frame, app, panes[2]);
}

/// Buckets in a narrow rail, one bucket's files in the column, patch unchanged.
fn draw_section_rail(frame: &mut Frame, body: Rect, app: &mut App) {
    let rail_width = if body.width < 80 { 12 } else { 24 };
    let file_width = sidebar_width(
        body.width.saturating_sub(rail_width + 2 * GUTTER),
        app.diff.is_some(),
    );
    let panes = Layout::horizontal([
        Constraint::Length(rail_width),
        Constraint::Length(GUTTER),
        Constraint::Length(file_width),
        Constraint::Length(GUTTER),
        Constraint::Min(10),
    ])
    .split(body);

    let bucket_focused = app.focus == Focus::Worktree && app.worktree_pane == WorktreePane::Bucket;
    let files_focused = app.focus == Focus::Worktree && app.worktree_pane != WorktreePane::Bucket;
    draw_bucket_rail(frame, panes[0], bucket_focused, app);
    divider(frame, panes[1], bucket_focused, &app.theme);

    let positions = app.section_positions();
    let (scroll, hits) = file_pane(
        frame,
        panes[2],
        "files",
        files_focused,
        &positions,
        app.section_scroll,
        app,
    );
    app.section_scroll = scroll;
    app.hit_lists.push(hits);

    divider(
        frame,
        panes[3],
        files_focused && app.diff.is_some(),
        &app.theme,
    );
    app.hit_diff = Some(panes[4]);
    diff::draw(frame, app, panes[4]);
}

fn draw_bucket_rail(frame: &mut Frame, area: Rect, focused: bool, app: &mut App) {
    let [strip, list] = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(area);
    worktree::draw_strip(frame, strip, "buckets", focused, app);
    // Copy the styles out: the loop needs to write the click map back to `app`.
    let title = app.theme.title;
    let dim = app.theme.dim;
    let group_style = app.theme.group;
    let bar = app.theme.cursor_bar;
    let counts = app.counts;
    let cursor = app.bucket_cursor;
    app.hit_buckets.clear();
    for (index, group) in Group::ALL.iter().enumerate() {
        if index as u16 >= list.height {
            break;
        }
        let count = group.count(counts);
        let on = index == cursor;
        let line = Line::from(vec![
            Span::styled(if on { "▌" } else { " " }, bar),
            Span::styled(format!(" {} ", group.title()), if on { title } else { dim }),
            Span::styled(count.to_string(), if count > 0 { group_style } else { dim }),
            Span::styled(if count == 1 { " file" } else { " files" }, dim),
        ]);
        let cell = Rect {
            x: list.x,
            y: list.y + index as u16,
            width: list.width,
            height: 1,
        };
        frame.render_widget(Paragraph::new(line), cell);
        app.hit_buckets.push((cell, *group));
    }
}

/// A chip band above a full-width patch, with bucket labels inline.
fn draw_horizontal_band(frame: &mut Frame, body: Rect, app: &mut App) {
    let band_height = if body.width < 80 { 4 } else { 3 };
    let panes = Layout::vertical([
        Constraint::Length(band_height),
        Constraint::Length(GUTTER),
        Constraint::Min(10),
    ])
    .split(body);
    draw_band(frame, panes[0], app);
    horizontal_divider(frame, panes[1], app.focus == Focus::Worktree, &app.theme);
    app.hit_diff = Some(panes[2]);
    diff::draw(frame, app, panes[2]);
}

fn draw_band(frame: &mut Frame, area: Rect, app: &mut App) {
    let [strip, groups, chips] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
    ])
    .areas(area);
    worktree::draw_strip(frame, strip, "files", app.focus == Focus::Worktree, app);

    let current = app.group_at(app.selected);
    let title = app.theme.title;
    let dim = app.theme.dim;
    let counts = app.counts;
    let labels: Vec<Span<'static>> = Group::ALL
        .iter()
        .map(|group| {
            Span::styled(
                format!(" {} ({})  ", group.title(), group.count(counts)),
                if Some(*group) == current { title } else { dim },
            )
        })
        .collect();
    frame.render_widget(Paragraph::new(Line::from(labels)), groups);

    let positions: Vec<usize> = app
        .rows
        .iter()
        .enumerate()
        .filter(|(_, row)| matches!(row, Row::Entry { .. }))
        .map(|(position, _)| position)
        .collect();
    app.band_offset = app.band_offset.min(positions.len().saturating_sub(1));

    let selected = app.theme.selected;
    let path_style = app.theme.path;
    let separator = app.theme.dim;
    // A narrow terminal gives the band two chip rows; fill them left to right,
    // top to bottom, before giving up on the rest of the list.
    let rows = chips.height.max(1) as usize;
    let mut row_spans: Vec<Vec<Span<'static>>> = vec![Vec::new(); rows];
    let mut hits = Vec::new();
    let mut x = chips.x;
    let mut row = 0;
    for &position in positions.iter().skip(app.band_offset) {
        let index = match &app.rows[position] {
            Row::Entry { index, .. } => *index,
            _ => continue,
        };
        let entry = &app.snapshot.entries[index];
        let on = position == app.selected;
        let chip = Span::styled(
            format!("{} {} ", entry.indicator(), entry.path),
            if on { selected } else { path_style },
        );
        let width = chip.content.chars().count() as u16 + 2;
        if x.saturating_add(width) > chips.x + chips.width {
            row += 1;
            x = chips.x;
            if row >= rows {
                break;
            }
        }
        hits.push(HitArea {
            area: Rect {
                x,
                y: chips.y + row as u16,
                width,
                height: 1,
            },
            rows: vec![(0, position)],
        });
        row_spans[row].push(chip);
        row_spans[row].push(Span::styled("│ ", separator));
        x = x.saturating_add(width + 2);
    }
    for (line, spans) in row_spans.into_iter().enumerate() {
        let area = Rect {
            y: chips.y + line as u16,
            height: 1,
            ..chips
        };
        frame.render_widget(Paragraph::new(Line::from(spans)), area);
    }
    app.hit_lists.extend(hits);
}

/// Two permanent lists — unstaged above, staged below — sharing one cursor.
fn draw_stacked(frame: &mut Frame, body: Rect, app: &mut App) {
    let width = sidebar_width(body.width, app.diff.is_some());
    let panes = Layout::horizontal([
        Constraint::Length(width),
        Constraint::Length(GUTTER),
        Constraint::Min(10),
    ])
    .split(body);

    draw_stacked_lists(frame, panes[0], app);
    let list_owns_keys = app.focus == Focus::Worktree && app.diff.is_some();
    divider(frame, panes[1], list_owns_keys, &app.theme);
    app.hit_diff = Some(panes[2]);
    diff::draw(frame, app, panes[2]);
}

fn draw_stacked_lists(frame: &mut Frame, area: Rect, app: &mut App) {
    let rows = Layout::vertical([
        Constraint::Ratio(3, 5),
        Constraint::Length(GUTTER),
        Constraint::Ratio(2, 5),
    ])
    .split(area);
    let staged_focused =
        app.focus == Focus::Worktree && app.group_at(app.selected) == Some(Group::Staged);
    let changes = app.other_positions();
    let staged = app.stacked_positions(Group::Staged);

    let (scroll, hits) = file_pane(
        frame,
        rows[0],
        "changes",
        !staged_focused,
        &changes,
        app.stacked_changes_scroll,
        app,
    );
    app.stacked_changes_scroll = scroll;
    app.hit_lists.push(hits);
    horizontal_divider(frame, rows[1], staged_focused, &app.theme);

    let [list, compose] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(rows[2]);
    let (scroll, hits) = file_pane(
        frame,
        list,
        "staged",
        staged_focused,
        &staged,
        app.stacked_staged_scroll,
        app,
    );
    app.stacked_staged_scroll = scroll;
    app.hit_lists.push(hits);
    // Composing stays the existing `c` overlay; this line just says where it is.
    let hint = Line::from(Span::styled("  c commit   a amend", app.theme.dim));
    frame.render_widget(Paragraph::new(hint), compose);
}

/// The zoomed list when no patch is open: the active file pane fills the body.
fn draw_zoomed_list(frame: &mut Frame, body: Rect, app: &mut App) {
    match app.structure {
        WorktreeStructure::Classic => worktree::draw(frame, body, app),
        WorktreeStructure::SectionRail => {
            if app.worktree_pane == WorktreePane::Bucket {
                draw_bucket_rail(frame, body, true, app);
            } else {
                let positions = app.section_positions();
                let (_, hits) = file_pane(
                    frame,
                    body,
                    "files",
                    true,
                    &positions,
                    app.section_scroll,
                    app,
                );
                app.hit_lists.push(hits);
            }
        }
        WorktreeStructure::HorizontalBand => draw_band(frame, body, app),
        WorktreeStructure::StackedWorkbench => {
            let staged = app.group_at(app.selected) == Some(Group::Staged);
            let (title, positions, scroll) = if staged {
                (
                    "staged",
                    app.stacked_positions(Group::Staged),
                    app.stacked_staged_scroll,
                )
            } else {
                ("changes", app.other_positions(), app.stacked_changes_scroll)
            };
            let (_, hits) = file_pane(frame, body, title, true, &positions, scroll, app);
            app.hit_lists.push(hits);
        }
    }
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    app.screen_height = area.height as usize;

    // Settings are the one screen that must not hide what it changes: it is a
    // bar along the bottom, so the list and the patch stay visible and update
    // while a value is being cycled.
    let settings_bar = match &app.overlay {
        Some(Overlay::Settings { selected }) => Some(*selected),
        _ => None,
    };

    // Overlays own the whole screen: a modal that shares space with the list it
    // is about to change invites mis-readings.
    match &app.overlay {
        Some(Overlay::Composer(composer)) => {
            // A refusal ("a commit needs a subject") must be visible without
            // closing the composer and losing what was typed, so the notice
            // takes the last line instead of the composer's footer.
            let (composer_area, notice_area) = match &app.notice {
                Some(_) if area.height > 4 => (
                    Rect {
                        height: area.height - 1,
                        ..area
                    },
                    Some(Rect {
                        y: area.y + area.height - 1,
                        height: 1,
                        ..area
                    }),
                ),
                _ => (area, None),
            };
            commit::draw(frame, composer, &app.theme, composer_area, app.jobs.busy());
            if let (Some(notice), Some(notice_area)) = (&app.notice, notice_area) {
                frame.render_widget(
                    Paragraph::new(Line::from(Span::styled(notice.clone(), app.theme.modified))),
                    notice_area,
                );
            }
            return;
        }
        Some(Overlay::Jobs) => {
            draw_jobs(frame, app, area);
            return;
        }
        Some(Overlay::Hidden { selected }) => {
            draw_hidden(frame, app, area, *selected);
            return;
        }
        Some(Overlay::Blame { offset }) => {
            draw_blame(frame, app, area, *offset);
            return;
        }
        Some(Overlay::Help { offset }) => {
            help::draw(frame, app, area, *offset);
            return;
        }
        Some(Overlay::Prompt(_)) => {
            draw_prompt(frame, app, area);
            return;
        }
        Some(Overlay::Reset(_)) => {
            draw_reset(frame, app, area);
            return;
        }
        Some(Overlay::Scope(_)) => {
            draw_scope(frame, app, area);
            return;
        }
        Some(Overlay::Confirm(_)) | Some(Overlay::Settings { .. }) | None => {}
    }

    app.hit_lists.clear();
    app.hit_buckets.clear();
    app.hit_diff = None;
    let gap = match app.config.frame_style {
        FrameStyle::Tight => 0,
        FrameStyle::Hairline => 1,
        FrameStyle::Spaced | FrameStyle::Heavy => 2,
    };
    let chunks = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(gap),
        Constraint::Min(1),
        Constraint::Length(gap),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(area);

    frame.render_widget(Paragraph::new(header_lines(app)), chunks[0]);
    section_rule(frame, chunks[1], app.config.frame_style, &app.theme);

    let body = chunks[2];
    match app.place {
        Place::Changes if app.zoomed && app.diff.is_some() => {
            // Zoomed: the patch takes the whole body and the list folds away.
            // Only `z` does this — the layout never moves on its own.
            app.hit_diff = Some(body);
            diff::draw(frame, app, body);
        }
        Place::Changes if app.zoomed => draw_zoomed_list(frame, body, app),
        Place::Changes => draw_changes(frame, body, app),
        Place::History => history::draw(frame, app, body),
        Place::Branches => branches::draw(frame, app, body),
        Place::Stash => stash::draw(frame, app, body),
        Place::Merge => match &app.resolver {
            Some(resolver) => merge::draw(frame, resolver, &app.theme, body),
            None => {
                // No conflicts to resolve is a normal, good state — say so
                // instead of showing an empty three-column shell.
                let hint = Paragraph::new(Line::from(Span::styled(
                    "  no conflicted files — nothing to resolve",
                    app.theme.dim,
                )));
                frame.render_widget(hint, body);
            }
        },
    }

    section_rule(frame, chunks[3], app.config.frame_style, &app.theme);
    frame.render_widget(Paragraph::new(chrome_line(app)), chunks[4]);
    frame.render_widget(Paragraph::new(footer_line(app)), chunks[5]);

    if let Some(selected) = settings_bar {
        settings::draw(frame, app, &app.theme, area, selected);
    }
}

fn draw_prompt(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    let Some(Overlay::Prompt(prompt)) = &app.overlay else {
        return;
    };
    let lines = vec![
        Line::from(Span::styled(
            format!(" {}", prompt.title),
            theme.group.add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(format!("  {}", prompt.hint), theme.dim)),
        Line::from(""),
        Line::from(vec![
            Span::styled(" > ", theme.branch),
            Span::styled(prompt.value.clone(), Style::default()),
            Span::styled("_", theme.dim),
        ]),
        Line::from(""),
        Line::from(Span::styled(" enter apply  esc cancel", theme.dim)),
    ];
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_reset(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    let Some(Overlay::Reset(menu)) = &app.overlay else {
        return;
    };
    let lines = vec![
        Line::from(Span::styled(
            format!(" reset to {}", crate::history::short(&menu.oid)),
            theme.group.add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            " how much of the current state should survive?",
            theme.dim,
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(" s  soft   ", theme.added),
            Span::styled("move HEAD, keep index and worktree", theme.dim),
        ]),
        Line::from(vec![
            Span::styled(" m  mixed  ", theme.modified),
            Span::styled("move HEAD and unstage, keep the worktree", theme.dim),
        ]),
        Line::from(vec![
            Span::styled(" h  hard   ", theme.deleted),
            Span::styled("move HEAD and discard worktree changes", theme.dim),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            " esc cancel  ·  each choice asks once more before it runs",
            theme.dim,
        )),
    ];
    frame.render_widget(Paragraph::new(lines), area);
}

/// The write log, newest last: the same order a terminal history reads.
fn draw_scope(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    let Some(Overlay::Scope(menu)) = &app.overlay else {
        return;
    };
    let mark = |scope, label: &str| -> Line<'static> {
        let selected = scope == menu.scope;
        let mut spans = vec![Span::styled(
            format!(" {}  {label:<10}", if selected { "●" } else { " " }),
            if selected { theme.selected } else { theme.dim },
        )];
        spans.push(Span::styled(
            match scope {
                crate::git::stash::Scope::Staged => "  only what is staged",
                crate::git::stash::Scope::Tracked => "  tracked changes, staged or not",
                crate::git::stash::Scope::Untracked => "  also untracked files",
            },
            theme.dim,
        ));
        Line::from(spans)
    };
    let lines = vec![
        Line::from(Span::styled(
            " stash",
            theme.group.add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            " what should the stash take with it?",
            theme.dim,
        )),
        Line::from(""),
        mark(crate::git::stash::Scope::Staged, "s staged"),
        mark(crate::git::stash::Scope::Tracked, "t tracked"),
        mark(crate::git::stash::Scope::Untracked, "u untracked too"),
        Line::from(""),
        Line::from(Span::styled(
            " s/t/u choose  ·  enter stashes  ·  esc cancel",
            theme.dim,
        )),
    ];
    frame.render_widget(Paragraph::new(lines), area);
}

/// `git blame`, one row per file line: who wrote it, and when.
fn draw_blame(frame: &mut Frame, app: &App, area: Rect, offset: usize) {
    let theme = &app.theme;
    let mut lines = vec![Line::from(vec![
        Span::styled(" blame ", theme.title),
        Span::styled(app.blame_path.clone(), Style::default()),
        Span::styled("  ·  j/k scroll · esc closes", theme.dim),
    ])];
    let body = area.height.saturating_sub(1) as usize;
    let entries = app.blame.as_deref().unwrap_or(&[]);
    let offset = offset.min(entries.len().saturating_sub(body));
    for entry in entries.iter().skip(offset).take(body) {
        let width = area.width as usize;
        // The commit column is fixed so the code starts where the eye expects
        // it; whatever does not fit is cut, because the line below it is the
        // one that matters.
        let stamp = format!(
            "{:>5} {:.7} {:<16.16} ",
            entry.line, entry.oid, entry.author
        );
        let room = width.saturating_sub(stamp.len() + 1);
        let text: String = entry.text.chars().take(room).collect();
        lines.push(Line::from(vec![
            Span::styled(stamp, theme.dim),
            Span::styled(text, Style::default()),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

/// The files git has been told to ignore, and the key that brings one back.
fn draw_hidden(frame: &mut Frame, app: &App, area: Rect, selected: usize) {
    let theme = &app.theme;
    let mut lines = vec![
        Line::from(Span::styled(
            "Hidden from status — space shows again  esc closes",
            theme.dim,
        )),
        Line::from(""),
    ];
    let Some(list) = &app.hidden else {
        lines.push(Line::from(Span::styled("  Nothing is hidden.", theme.dim)));
        frame.render_widget(Paragraph::new(lines), area);
        return;
    };
    if list.entries.is_empty() {
        lines.push(Line::from(Span::styled("  Nothing is hidden.", theme.dim)));
    }
    for (index, entry) in list.entries.iter().enumerate() {
        let cursor = if index == selected.min(list.entries.len() - 1) {
            "▌"
        } else {
            " "
        };
        let (flag, style) = if entry.skip {
            ("S", theme.renamed)
        } else {
            ("h", theme.modified)
        };
        lines.push(Line::from(vec![
            Span::styled(format!("{cursor}{flag} "), style),
            Span::styled(entry.path.clone(), Style::default()),
            Span::styled(
                if entry.skip {
                    "  skip-worktree"
                } else {
                    "  assume-unchanged"
                },
                theme.dim,
            ),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_jobs(frame: &mut Frame, app: &App, area: Rect) {
    let theme = &app.theme;
    let mut lines = vec![Line::from(Span::styled(
        "Job log — esc close  ctrl-k cancel queued",
        theme.dim,
    ))];
    let log = app.jobs.log();
    if log.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "  Nothing has been written yet.",
            theme.dim,
        )));
    }
    for job in log {
        let (label, style) = match job.state {
            JobState::Queued => ("queued", theme.dim),
            JobState::Running => ("running", theme.modified),
            JobState::Done { ok: true } => ("done", theme.added),
            JobState::Done { ok: false } => ("failed", theme.deleted),
            JobState::Cancelled => ("cancelled", theme.dim),
        };
        lines.push(Line::from(vec![
            Span::styled(format!("{label:>9}  "), style),
            Span::styled(job.label.clone(), Style::default()),
            Span::styled(
                if job.detail.is_empty() {
                    String::new()
                } else {
                    format!("  {}", job.detail)
                },
                theme.dim,
            ),
        ]));
    }
    // The newest entries are the ones worth reading (the failure you pressed
    // F3 for), and there is no scrolling, so the oldest scroll off the top.
    let room = area.height.saturating_sub(1) as usize;
    let overflow = lines.len().saturating_sub(room + 1);
    let lines: Vec<Line<'static>> = lines.into_iter().skip(overflow).collect();
    frame.render_widget(Paragraph::new(lines), area);
}

fn header_lines(app: &App) -> Vec<Line<'static>> {
    let theme = &app.theme;

    let mut first = vec![
        Span::styled(
            app.repo_name.clone(),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::styled("  ", theme.dim),
    ];

    let head = match &app.snapshot.head {
        Head::Branch(name) => name.clone(),
        Head::Unborn(name) => format!("{name} (no commits)"),
        Head::Detached(_) => app.snapshot.head.to_string(),
    };
    first.push(Span::styled(head, theme.branch));

    if let Some(upstream) = &app.snapshot.upstream {
        first.push(Span::styled(format!("  {upstream}"), theme.dim));
        if app.snapshot.ahead > 0 {
            first.push(Span::styled(
                format!("  up {}", app.snapshot.ahead),
                theme.ahead,
            ));
        }
        if app.snapshot.behind > 0 {
            first.push(Span::styled(
                format!("  down {}", app.snapshot.behind),
                theme.behind,
            ));
        }
    }

    if let Some(running) = app.jobs.running() {
        first.push(Span::styled(format!("  … {running}"), theme.modified));
    }

    if let Some(operation) = app.operation {
        first.push(Span::raw("  "));
        first.push(Span::styled(
            format!(" {} ", operation.label()),
            Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD),
        ));
    }

    vec![Line::from(first), Line::from(second_header(app))]
}

fn second_header(app: &App) -> Vec<Span<'static>> {
    let theme = &app.theme;
    let mut spans = Vec::new();

    if app.place == Place::Branches {
        let branches = &app.branches;
        spans.push(Span::styled(
            format!(
                "{} local  {} remote  {} tag",
                branches.refs.branches.len(),
                branches.refs.remotes.len(),
                branches.refs.tags.len()
            ),
            theme.dim,
        ));
        if let Some(sync) = &app.sync {
            spans.push(Span::styled(
                format!("  ⟳ {}", sync.label()),
                theme.modified.add_modifier(Modifier::BOLD),
            ));
        }
        return spans;
    }

    if app.place == Place::Stash {
        spans.push(Span::styled(
            format!(
                "{} stash{}",
                app.stash.len(),
                if app.stash.len() == 1 { "" } else { "es" }
            ),
            theme.dim,
        ));
        return spans;
    }

    if app.place == Place::Merge {
        let (count, unresolved) = match &app.resolver {
            Some(resolver) => (resolver.conflicts(), resolver.unresolved()),
            None => (0, 0),
        };
        spans.push(Span::styled(
            format!("{count} conflict{}", if count == 1 { "" } else { "s" }),
            theme.dim,
        ));
        if unresolved > 0 {
            spans.push(Span::styled(
                format!("  {unresolved} unresolved"),
                theme.conflict.add_modifier(Modifier::BOLD),
            ));
        } else if count > 0 {
            spans.push(Span::styled("  all resolved", theme.added));
        }
        if let Some(operation) = app.operation {
            spans.push(Span::styled(
                format!("  {}", operation.label().to_lowercase()),
                theme.conflict,
            ));
        }
        return spans;
    }

    if app.place == Place::History {
        spans.push(Span::styled(
            format!(
                "{} commit{}",
                app.history.commits.len(),
                if app.history.commits.len() == 1 {
                    ""
                } else {
                    "s"
                }
            ),
            theme.dim,
        ));
        if app.history.filtered() {
            spans.push(Span::styled("  filtered", theme.modified));
        }
        return spans;
    }

    let counts: Counts = app.counts;
    let cells = [
        (counts.staged, "staged", theme.added),
        (counts.changes, "changes", theme.modified),
        (counts.conflicts, "conflicts", theme.conflict),
        (counts.untracked, "untracked", theme.untracked),
    ];

    for (index, (count, label, style)) in cells.into_iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled("  ", theme.dim));
        }
        spans.push(Span::styled(
            format!("{count} {label}"),
            if count == 0 { theme.dim } else { style },
        ));
    }

    if app.filtering_list() {
        let hits = app
            .rows
            .iter()
            .filter(|row| matches!(row, crate::app::Row::Entry { .. }))
            .count();
        spans.push(Span::styled(
            format!("  /{}  {hits}/{}", app.filter, app.snapshot.entries.len()),
            theme.modified,
        ));
    }

    if !app.marked.is_empty() {
        spans.push(Span::styled(
            format!("  {} marked", app.marked.len()),
            theme.selected,
        ));
    }

    if app.layout == SidebarLayout::Tree {
        spans.push(Span::styled("  tree", theme.dim));
    }

    spans
}

fn place_count(app: &App, place: Place) -> usize {
    match place {
        Place::Changes => app.snapshot.entries.len(),
        Place::History => app.history.commits.len(),
        Place::Branches => app.branches.refs.branches.len(),
        Place::Stash => app.stash.len(),
        Place::Merge => app.counts.conflicts,
    }
}

fn chrome_line(app: &App) -> Line<'static> {
    let theme = &app.theme;
    let places = [
        (
            Place::Changes,
            "1",
            "changes",
            place_count(app, Place::Changes),
        ),
        (
            Place::History,
            "2",
            "history",
            place_count(app, Place::History),
        ),
        (
            Place::Branches,
            "3",
            "branches",
            place_count(app, Place::Branches),
        ),
        (Place::Stash, "4", "stash", place_count(app, Place::Stash)),
        (Place::Merge, "5", "merge", place_count(app, Place::Merge)),
    ];

    match app.config.chrome {
        Chrome::Ledger => {
            let mut spans = vec![
                Span::styled(app.repo_name.clone(), theme.branch),
                Span::styled(" │ ", theme.dim),
            ];
            for (index, (place, key, label, count)) in places.iter().enumerate() {
                if index > 0 {
                    spans.push(Span::styled("  ", theme.dim));
                }
                let active = app.place == *place;
                spans.push(Span::styled(
                    format!("{key} {label}"),
                    if active { theme.selected } else { theme.dim },
                ));
                spans.push(Span::styled(
                    format!("({count})"),
                    if active { theme.branch } else { theme.dim },
                ));
            }
            Line::from(spans)
        }
        Chrome::Breadcrumb => {
            let head = match &app.snapshot.head {
                Head::Branch(name) => name.clone(),
                Head::Unborn(name) => format!("{name} (no commits)"),
                Head::Detached(_) => app.snapshot.head.to_string(),
            };
            let mut spans = vec![
                Span::styled(app.repo_name.clone(), theme.path),
                Span::styled(" / ", theme.dim),
                Span::styled(head, theme.branch),
                Span::styled(" / ", theme.dim),
                Span::styled(app.place.title(), theme.selected),
                Span::styled("    ", theme.dim),
            ];
            for (index, (place, key, label, count)) in places.iter().enumerate() {
                if index > 0 {
                    spans.push(Span::styled("  ", theme.dim));
                }
                let active = app.place == *place;
                let style = if active {
                    theme.selected.add_modifier(Modifier::UNDERLINED)
                } else {
                    theme.dim
                };
                spans.push(Span::styled(format!("{key} {label} {count}"), style));
            }
            Line::from(spans)
        }
        Chrome::SignalDeck => {
            let mut spans = Vec::new();
            for (index, (place, key, label, count)) in places.iter().enumerate() {
                if index > 0 {
                    spans.push(Span::styled(" ", theme.dim));
                }
                let active = app.place == *place;
                spans.push(Span::styled(
                    format!("[{key} {label} {count}]"),
                    if active { theme.selected } else { theme.dim },
                ));
            }
            Line::from(spans)
        }
    }
}

fn footer_line(app: &App) -> Line<'static> {
    let theme = &app.theme;

    // A confirmation is a prompt, not a notice: it must never be overwritten by
    // the message describing the job that is about to run.
    if let Some(Some(prompt)) = app.overlay.as_ref().map(|overlay| match overlay {
        Overlay::Confirm(confirm) => Some(match confirm {
            Confirm::YesNo { hint, .. } => hint.clone(),
            Confirm::Typed {
                pending,
                expected,
                typed,
            } => format!(
                "{} · type {expected} then enter · typed: {typed}",
                pending.describe()
            ),
        }),
        _ => None,
    }) {
        // A notice raised while the prompt is up explains a rejected attempt
        // ("that is not the name"), so it rides along rather than being hidden.
        let text = match &app.notice {
            Some(notice) => format!("{prompt}  ·  {notice}"),
            None => prompt,
        };
        return Line::from(Span::styled(
            text,
            Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD),
        ));
    }

    // The filter box is live: what is typed is what the list is narrowed to.
    if app.filtering {
        return Line::from(Span::styled(
            format!(
                "/{}_   enter keep   esc clear   (words must all match)",
                app.filter
            ),
            Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD),
        ));
    }

    if let Some(notice) = &app.notice {
        return Line::from(Span::styled(notice.clone(), theme.modified));
    }

    if app.place == Place::History {
        let in_inspector = app.focus == Focus::Inspector;
        let keys = if in_inspector {
            "tab list  z zoom  q close  j/k file  w vs worktree  | layout  / find"
        } else if app.history.inspector.is_some() {
            "esc back  tab inspector  enter inspect  a author  / message  p path  y sha"
        } else {
            "esc back  enter inspect  a author  / message  p path  b/t branch/tag  c pick  v revert  x reset"
        };
        let label = app
            .history
            .selected_commit()
            .map(|commit| format!("{} {}", commit.short(), commit.subject))
            .unwrap_or_else(|| "no commit selected".to_owned());
        return Line::from(vec![
            Span::styled(label, theme.path),
            Span::styled(format!("   {keys}"), theme.dim),
        ]);
    }

    if app.place == Place::Branches {
        let keys = match app.branches.section {
            crate::branches::Section::Local => {
                "enter checkout  n new  R rename  d delete  u upstream  m merge  b rebase  f fetch  p push  l pull"
            }
            crate::branches::Section::Remotes => {
                "f fetch  n add  R rename  U url  d remove  enter new branch from it  p push"
            }
            crate::branches::Section::Tags => "n new tag  d delete  p push tag",
        };
        let label = app
            .branches
            .selected_name()
            .map(str::to_owned)
            .unwrap_or_else(|| "nothing selected".to_owned());
        return Line::from(vec![
            Span::styled(label, theme.path),
            Span::styled(format!("   {keys}"), theme.dim),
        ]);
    }

    if app.place == Place::Merge {
        let label = app
            .resolver
            .as_ref()
            .map(|resolver| resolver.title().trim().to_owned())
            .unwrap_or_else(|| "no conflicts".to_owned());
        return Line::from(vec![
            Span::styled(label, theme.path),
            Span::styled(
                "   o ours  t theirs  b both  x neither  r base  u undo  s save  m save+stage  c continue  a abort",
                theme.dim,
            ),
        ]);
    }

    if app.place == Place::Stash {
        let keys = if app.stash.peek.is_some() {
            "esc list  j/k file  | layout  q quit"
        } else {
            "esc back  enter peek  s stash  a apply  p pop  d drop  r refresh"
        };
        let label = app
            .stash
            .selected_reference()
            .map(str::to_owned)
            .unwrap_or_else(|| "the stash is empty".to_owned());
        return Line::from(vec![
            Span::styled(label, theme.path),
            Span::styled(format!("   {keys}"), theme.dim),
        ]);
    }

    // A repository in the middle of a merge or a failed cherry-pick has one
    // question above all others: how do I get out. The header already names the
    // operation; the footer says what to do about it.
    if let Some(operation) = app.operation
        && app.focus == Focus::Worktree
    {
        return Line::from(vec![
            Span::styled(operation.label().to_lowercase(), theme.conflict),
            Span::styled(
                "  ·  resolve, stage the files, then commit; c commits  ·  r refresh",
                theme.dim,
            ),
        ]);
    }

    let keys = match app.focus {
        Focus::Diff => {
            "q quit  tab list  z zoom  esc back  space stage hunk  v lines  n/p hunk  | layout  / find"
        }
        Focus::Worktree if app.rows.is_empty() => "q quit  r refresh  c commit (nothing staged)",
        Focus::Worktree => {
            "q quit  space stage  tab diff  z zoom  m mark  x discard  c commit  a amend  / filter  f1 help"
        }
        Focus::Inspector => "tab list  z zoom  q close  j/k file  w vs worktree  | layout  / find",
    };

    if app.focus == Focus::Diff {
        let path = app
            .diff
            .as_ref()
            .map(|diff| diff.path.clone())
            .unwrap_or_default();
        return Line::from(vec![
            Span::styled(path, theme.path),
            Span::styled(format!("   {keys}"), theme.dim),
        ]);
    }

    if app.rows.is_empty() {
        // The body already says the tree is clean; the footer is only the hint.
        return Line::from(Span::styled(keys, theme.dim));
    }

    let path = app
        .selected_entry()
        .map(|entry| entry.path.clone())
        .unwrap_or_default();

    Line::from(vec![
        Span::styled(path, theme.path),
        Span::styled(format!("   {keys}"), theme.dim),
    ])
}
