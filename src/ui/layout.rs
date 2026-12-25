//! Screen frame: title bar, activity bar, the workspace and a status bar.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, Confirm, Focus, Group, Overlay, Place, Row};
use crate::cli::FocusStyle;
use crate::git::jobs::JobState;
use crate::git::status::Head;
use crate::term::theme::Theme;
use crate::ui::{
    branches, commit, diff, graph, help, history, jump, merge, palette, repos, settings, stash,
    worktree,
};

/// The sidebar is sized for real paths (`src/parse/normalize.rs` fits) without
/// eating the diff pane on a narrow terminal. VS Code's SCM panel does not
/// shrink when the editor opens, so neither does this one.
pub(crate) fn default_sidebar_width(width: u16, diff_open: bool) -> u16 {
    if diff_open && width >= 84 {
        return (width * 26 / 100).clamp(24, 34);
    }
    if width >= 84 {
        (width * 33 / 100).clamp(30, 40)
    } else if width >= 56 {
        30
    } else {
        (width / 2).clamp(16, 30).min(width.saturating_sub(10))
    }
}

pub(crate) fn sidebar_width(width: u16, diff_open: bool, configured: Option<u16>) -> u16 {
    match configured {
        Some(value) => value.clamp(16, width.saturating_sub(24).max(16)),
        None => default_sidebar_width(width, diff_open),
    }
}

/// Three cells between panes: air, a rule, air. The rule stays heavy while the
/// pane on its left owns the keys, so focus is still visible at a glance.
pub(crate) const GUTTER: u16 = 3;

/// One cell of the patch seam: a sign from the focused patch, or a pointer at
/// its cursor row that leans toward the pane holding the keys.
fn seam_cell(app: &App, offset: usize, owns_keys: bool) -> Line<'static> {
    let theme = &app.theme;
    let Some(diff) = app.active_diff() else {
        return Line::from(Span::styled("│", theme.dim));
    };
    if offset == diff.row.saturating_sub(diff.offset) {
        let pointer = if owns_keys { "▐" } else { "├" };
        return Line::from(Span::styled(pointer, theme.selected));
    }
    let kind = diff
        .model
        .rows
        .get(diff.offset + offset)
        .and_then(|row| match row {
            crate::diff::view::Row::Line { left, right } => {
                right.as_ref().or(left.as_ref()).map(|side| side.kind)
            }
            crate::diff::view::Row::Note(_) => None,
        });
    match kind {
        Some(crate::diff::unified::LineKind::Add) => Line::from(Span::styled("+", theme.added)),
        Some(crate::diff::unified::LineKind::Del) => Line::from(Span::styled("-", theme.deleted)),
        _ => Line::from(Span::styled("·", theme.dim)),
    }
}

/// A vertical divider centred in its gutter, carrying the focused patch.
pub(crate) fn divider(frame: &mut Frame, area: Rect, owns_keys: bool, app: &App) {
    if area.width == 0 {
        return;
    }
    let line = Rect {
        x: area.x + area.width / 2,
        width: 1,
        ..area
    };
    let cells: Vec<Line<'static>> = (0..line.height)
        .map(|offset| seam_cell(app, offset as usize, owns_keys))
        .collect();
    frame.render_widget(Paragraph::new(cells), line);
}

/// The merge place has no patch focus to report, so its columns keep a quiet
/// rule instead of sampling a patch that does not exist.
pub(crate) fn plain_divider(frame: &mut Frame, area: Rect, theme: &Theme) {
    if area.width == 0 {
        return;
    }
    let line = Rect {
        x: area.x + area.width / 2,
        width: 1,
        ..area
    };
    let cells: Vec<Line<'static>> = (0..line.height)
        .map(|_| Line::from(Span::styled("│", theme.dim)))
        .collect();
    frame.render_widget(Paragraph::new(cells), line);
}

/// The content rect inside a pane. `Border` owns one cell on every side, so
/// the content must be drawn here and the frame around the original rect.
pub(crate) fn pane_area(area: Rect, style: FocusStyle) -> Rect {
    if style == FocusStyle::Border {
        Rect {
            x: area.x + 1,
            y: area.y + 1,
            width: area.width.saturating_sub(2),
            height: area.height.saturating_sub(2),
        }
    } else {
        area
    }
}

/// Mark the whole pane that owns the keys. The style comes from F1 settings;
/// `Dim` is applied to the idle pane, the other two to the active one.
pub(crate) fn focus_treatment(
    frame: &mut Frame,
    area: Rect,
    focused: bool,
    style: FocusStyle,
    theme: &Theme,
) {
    match (style, focused) {
        (FocusStyle::Border, true) => {
            frame.render_widget(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(theme.branch),
                area,
            );
        }
        (FocusStyle::Dim, false) => {
            let buffer = frame.buffer_mut();
            for y in area.y..area.y + area.height {
                for x in area.x..area.x + area.width {
                    if let Some(cell) = buffer.cell_mut((x, y)) {
                        let dimmed = cell.style().add_modifier(Modifier::DIM);
                        cell.set_style(dimmed);
                    }
                }
            }
        }
        (FocusStyle::Wash, true) => {
            let wash = theme.focus_wash;
            let buffer = frame.buffer_mut();
            for y in area.y..area.y + area.height {
                for x in area.x..area.x + area.width {
                    if let Some(cell) = buffer.cell_mut((x, y)) {
                        cell.set_style(cell.style().patch(wash));
                    }
                }
            }
        }
        _ => {}
    }
}

/// The VS Code SCM layout: place tabs in the header (drawn by `draw`),
/// then the SOURCE CONTROL sidebar — head, branch row, commit box, sections —
/// beside the editor. Panels separate by tone step, not by a drawn rule.
/// Record this frame's clickable glyphs in the classic sidebar: the `+`/`−`
/// at each section head's right edge, and the selected row's `+`/`×`. The
/// rows themselves already recorded their own hit map in `worktree::draw`;
/// this only adds the narrower targets on top of it.
fn record_action_hits(app: &mut App, list: Rect) {
    let Some(hit) = app.hit_lists.last().cloned() else {
        return;
    };
    if hit.area != list {
        return;
    }
    for (dy, row_index) in &hit.rows {
        let y = hit.area.y + dy;
        match &app.rows[*row_index] {
            Row::Header { group, .. } if matches!(group, Group::Staged | Group::Changes) => {
                let width = crate::ui::worktree::SECTION_ACTION_WIDTH.min(hit.area.width);
                let x = hit.area.x + hit.area.width.saturating_sub(width);
                app.hit_section_actions.push((
                    Rect {
                        x,
                        y,
                        width,
                        height: 1,
                    },
                    *group,
                ));
            }
            Row::Entry { .. } if *row_index == app.selected => {
                let w = hit.area.width;
                let icon_width = crate::ui::worktree::ROW_ACTION_WIDTH;
                let stage_x = hit
                    .area
                    .x
                    .saturating_add(w.saturating_sub(crate::ui::worktree::ROW_STAGE_FROM_RIGHT));
                let discard_x = hit
                    .area
                    .x
                    .saturating_add(w.saturating_sub(crate::ui::worktree::ROW_DISCARD_FROM_RIGHT));
                app.hit_row_stage = Some(Rect {
                    x: stage_x,
                    y,
                    width: icon_width.min(w),
                    height: 1,
                });
                app.hit_row_discard = Some(Rect {
                    x: discard_x,
                    y,
                    width: icon_width.min(w),
                    height: 1,
                });
            }
            _ => {}
        }
    }
}

/// The classic SCM layout: the Source Control sidebar (head, branch, commit
/// box, sections, hints) on the left, the tabbed diff editor on the right.
fn draw_classic(frame: &mut Frame, body: Rect, app: &mut App) {
    let width = sidebar_width(body.width, app.diff.is_some(), app.config.sidebar_width);
    let panes = Layout::horizontal([Constraint::Length(width), Constraint::Min(10)]).split(body);
    let (sidebar, editor) = (panes[0], panes[1]);

    frame.buffer_mut().set_style(sidebar, app.theme.sidebar_bg);

    // Border focus style insets both panes, so its frame never eats the
    // sidebar head or the editor tab on the perimeter row.
    let style = app.config.focus;
    let tree_area = pane_area(sidebar, style);
    let patch_area = pane_area(editor, style);

    let composer_open = matches!(app.overlay, Some(Overlay::Composer(_)));
    let msg_h: u16 = if composer_open || tree_area.height >= 16 {
        3
    } else {
        1
    };
    let head_h = 1 + 1 + msg_h + 1;
    let [head, list, hints] = Layout::vertical([
        Constraint::Length(head_h),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(tree_area);
    draw_sidebar_head(frame, head, app);
    worktree::draw(frame, list, app);
    draw_sidebar_hints(frame, hints, app);
    record_action_hits(app, list);

    app.hit_diff = Some(patch_area);
    diff::draw(frame, app, patch_area);
    let theme = app.theme;
    focus_treatment(frame, sidebar, app.focus == Focus::Worktree, style, &theme);
    focus_treatment(frame, editor, app.focus != Focus::Worktree, style, &theme);
}

/// The zoomed list when no patch is open: the active file pane fills the body.
fn draw_zoomed_list(frame: &mut Frame, body: Rect, app: &mut App) {
    worktree::draw(frame, body, app);
}

/// The title bar now carries the place menu as tabs: the five glyphs that
/// used to live on the activity bar, with the dirty badge on Source Control
/// and the settings gear at the far right. Repository, branch, command box,
/// upstream state and the watcher share the same row.
fn head_label(app: &App) -> String {
    match &app.snapshot.head {
        Head::Branch(name) => name.clone(),
        Head::Unborn(name) => format!("{name} (no commits)"),
        Head::Detached(oid) => format!("detached {}", crate::history::short(oid)),
    }
}

fn place_counts(app: &App) -> [usize; 6] {
    [
        app.counts.staged + app.counts.changes + app.counts.conflicts + app.counts.untracked,
        app.history.commits.len(),
        app.branches.refs.branches.len()
            + app.branches.refs.remotes.len()
            + app.branches.refs.tags.len(),
        app.stash.entries.len(),
        app.counts.conflicts,
        app.history.commits.len(),
    ]
}

fn draw_title_bar(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme;
    if area.height == 0 || area.width == 0 {
        return;
    }
    frame.buffer_mut().set_style(area, theme.sidebar_bg);
    let head = head_label(app);
    let left: Vec<Span<'static>> = vec![
        Span::styled(" ", theme.dim.patch(theme.sidebar_bg)),
        Span::styled(
            app.repo_name.clone(),
            theme
                .path
                .add_modifier(Modifier::BOLD)
                .patch(theme.sidebar_bg),
        ),
        Span::styled(" — ", theme.dim.patch(theme.sidebar_bg)),
        Span::styled(head.clone(), theme.branch.patch(theme.sidebar_bg)),
    ];

    let mut right: Vec<Span<'static>> = Vec::new();
    if let Some(upstream) = &app.snapshot.upstream {
        right.push(Span::styled(
            format!("{upstream}  "),
            theme.dim.patch(theme.sidebar_bg),
        ));
    }
    if app.snapshot.ahead > 0 {
        right.push(Span::styled(
            format!("↑{}  ", app.snapshot.ahead),
            theme.ahead.patch(theme.sidebar_bg),
        ));
    }
    if app.snapshot.behind > 0 {
        right.push(Span::styled(
            format!("↓{}  ", app.snapshot.behind),
            theme.behind.patch(theme.sidebar_bg),
        ));
    }
    if let Some(operation) = app.operation {
        right.push(Span::styled(
            format!(" {} ", operation.label()),
            theme.path.add_modifier(Modifier::BOLD).patch(theme.chip_bg),
        ));
        right.push(Span::styled("  ", theme.dim.patch(theme.sidebar_bg)));
    }
    if let Some(running) = app.jobs.running() {
        right.push(Span::styled(
            format!("… {running}  "),
            theme.modified.patch(theme.sidebar_bg),
        ));
    }
    let queued = app
        .jobs
        .log()
        .iter()
        .filter(|job| job.state == JobState::Queued)
        .count();
    if queued > 0 {
        right.push(Span::styled(
            format!("{queued} queued  "),
            theme.dim.patch(theme.sidebar_bg),
        ));
    }
    right.push(Span::styled("● ", theme.added.patch(theme.sidebar_bg)));
    right.push(Span::styled("watched ", theme.dim.patch(theme.sidebar_bg)));

    let text_w =
        |spans: &[Span<'_>]| -> u16 { spans.iter().map(|span| span.content.width() as u16).sum() };
    let left_w = text_w(&left);
    let right_w = text_w(&right);
    let center_label = format!("{head} — {} ", app.repo_name);
    let center_w = 3 + center_label.width() as u16;
    let room = area.width.saturating_sub(left_w + right_w);

    let mut spans = left;
    if room >= center_w + 2 {
        let pad = (room - center_w) / 2;
        let tail = room - center_w - pad;
        let box_x = area.x + left_w + pad;
        spans.push(Span::styled(" ".repeat(pad as usize), theme.sidebar_bg));
        spans.push(Span::styled(" ⌕ ", theme.dim.patch(theme.input_bg)));
        spans.push(Span::styled(center_label, theme.path.patch(theme.input_bg)));
        app.hit_command = Some(Rect {
            x: box_x,
            y: area.y,
            width: center_w.min((area.x + area.width).saturating_sub(box_x)),
            height: 1,
        });
        if tail > 0 {
            spans.push(Span::styled(" ".repeat(tail as usize), theme.sidebar_bg));
        }
    } else if room > 0 {
        spans.push(Span::styled(" ".repeat(room as usize), theme.sidebar_bg));
    }
    spans.extend(right);
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// The strip directly under the main header: the five place tabs that used to
/// form the left activity bar, as readable words with the dirty badge on
/// changes and the settings gear at the far right. The active tab takes the
/// raised tone and an accent marker, like a selected tab.
fn draw_place_tabs(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme;
    if area.height == 0 || area.width == 0 {
        return;
    }
    frame.buffer_mut().set_style(area, theme.sidebar_bg);
    let counts = place_counts(app);
    let places: [(Place, &str); 6] = [
        (Place::Changes, "changes"),
        (Place::History, "history"),
        (Place::Branches, "branches"),
        (Place::Stash, "stash"),
        (Place::Merge, "merge"),
        (Place::Graph, "graph"),
    ];
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut x = area.x;
    for (index, (place, label)) in places.into_iter().enumerate() {
        let active = app.place == place;
        let badge = if index == 0 && counts[0] > 0 {
            if counts[0] > 999 {
                "999".to_owned()
            } else {
                counts[0].to_string()
            }
        } else {
            String::new()
        };
        let badge_gap = if badge.is_empty() {
            0
        } else {
            1 + badge.width() as u16
        };
        let width = 2 + label.width() as u16 + badge_gap;
        if x < area.x + area.width {
            app.hit_places.push((
                Rect {
                    x,
                    y: area.y,
                    width: width.min(area.x + area.width - x),
                    height: 1,
                },
                place,
            ));
        }
        x += width;
        let bg = if active {
            theme.chip_bg
        } else {
            theme.sidebar_bg
        };
        spans.push(Span::styled(" ", bg));
        spans.push(Span::styled(
            label,
            if active {
                theme.path.add_modifier(Modifier::BOLD)
            } else {
                theme.dim
            }
            .patch(bg),
        ));
        if !badge.is_empty() {
            spans.push(Span::styled(" ", bg));
        }
        for ch in badge.chars() {
            spans.push(Span::styled(ch.to_string(), theme.badge_bg));
        }
        spans.push(Span::styled(" ", bg));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);

    let settings_active = matches!(app.overlay, Some(Overlay::Settings { .. }));
    let gear_style = if settings_active {
        theme.title
    } else {
        theme.dim
    }
    .patch(theme.sidebar_bg);
    let gear_x = area.x + area.width.saturating_sub(1);
    if let Some(cell) = frame.buffer_mut().cell_mut((gear_x, area.y)) {
        cell.set_symbol("\u{2699}");
        cell.set_style(gear_style);
    }
    app.hit_settings = Some(Rect {
        x: area.x + area.width.saturating_sub(2),
        y: area.y,
        width: 2.min(area.width),
        height: 1,
    });
}

/// A highlighted rule along the bottom of the header bar; the active place
/// tab's segment is drawn heavier in the accent colour.
fn draw_header_rule(frame: &mut Frame, area: Rect, app: &App) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let theme = &app.theme;
    let active = app
        .hit_places
        .iter()
        .find(|(_, place)| *place == app.place)
        .map(|(rect, _)| *rect);
    let start = area.x;
    let end = area.x.saturating_add(area.width);
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut x = start;
    while x < end {
        let is_active = active.is_some_and(|rect| x >= rect.x && x < rect.x + rect.width);
        let symbol = if is_active { "━" } else { "─" };
        let style = if is_active { theme.title } else { theme.dim };
        spans.push(Span::styled(symbol, style));
        x += 1;
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// One quiet strip at the bottom of the sidebar, the terminal spelling of the
/// key hints the VS Code study puts under its file list.
fn draw_sidebar_hints(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme;
    if area.height == 0 || area.width == 0 {
        return;
    }
    frame.buffer_mut().set_style(area, theme.sidebar_bg);
    let composer = match &app.overlay {
        Some(Overlay::Composer(composer)) => Some(composer.signoff),
        _ => None,
    };
    let text = match composer {
        Some(signoff) => format!(
            " esc cancel  signoff: {}",
            if signoff { "on" } else { "off" }
        ),
        None => " j/k move  space stage  c commit".to_owned(),
    };
    let clipped: String = text.chars().take(area.width as usize).collect();
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(clipped, theme.faint))),
        area,
    );
    if composer.is_some() {
        for (phrase, action) in [
            ("esc cancel", crate::app::MouseAction::ComposerCancel),
            ("signoff:", crate::app::MouseAction::ComposerSignoff),
        ] {
            if let Some(offset) = text.find(phrase) {
                let x = area.x.saturating_add(offset as u16);
                if x < area.x + area.width {
                    let width = (phrase.len() as u16) + if phrase == "signoff:" { 3 } else { 0 };
                    app.mouse_hits.push((
                        Rect {
                            x,
                            y: area.y,
                            width: width.min(area.x + area.width - x),
                            height: 1,
                        },
                        action,
                    ));
                }
            }
        }
    }
}

/// The SOURCE CONTROL head: title with its refresh glyph, the branch with
/// ahead/behind, then the docked commit box and its blue button. The commit
/// box is the composer, docked: keys still go to the same overlay handler,
/// only the rendering moved from a fullscreen modal into the sidebar.
fn draw_sidebar_head(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = &app.theme;
    if area.height == 0 || area.width == 0 {
        return;
    }
    let composer = match &app.overlay {
        Some(Overlay::Composer(composer)) => Some(composer),
        _ => None,
    };
    let msg_h: u16 = if composer.is_some() || area.height >= 6 {
        3
    } else {
        1
    };
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(msg_h),
        Constraint::Length(1),
    ])
    .areas(area);
    let [title, branch, msg, button] = rows;

    // Title row, with the refresh glyph at the right edge (clickable).
    if title.height > 0 {
        frame.buffer_mut().set_style(title, theme.sidebar_bg);
        let mut spans = vec![
            Span::styled(" ", theme.dim),
            Span::styled("SOURCE CONTROL", theme.path.add_modifier(Modifier::BOLD)),
        ];
        if composer.is_some_and(|composer| composer.amend) {
            spans.push(Span::styled(
                "  AMEND",
                theme.modified.add_modifier(Modifier::BOLD),
            ));
        }
        if !app.marked.is_empty() {
            spans.push(Span::styled(
                format!(" · {} marked", app.marked.len()),
                theme.dim,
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
        if let Some(running) = app.jobs.running() {
            spans.push(Span::styled(format!("  … {running}"), theme.modified));
        }
        let glyph_w = 2u16;
        let room = (title.width as usize).saturating_sub(glyph_w as usize);
        let used: usize = spans.iter().map(|span| span.content.width()).sum();
        if room > used {
            spans.push(Span::raw(" ".repeat(room - used)));
        }
        spans.push(Span::styled("⟳", theme.dim));
        spans.push(Span::raw(" "));
        frame.render_widget(Paragraph::new(Line::from(spans)), title);
        app.hit_refresh = Some(Rect {
            x: title.x + title.width.saturating_sub(glyph_w),
            width: glyph_w,
            ..title
        });
    }

    // Branch row: the glyph, the name, upstream + ahead/behind at the right.
    if branch.height > 0 {
        frame.buffer_mut().set_style(branch, theme.sidebar_bg);
        let head = match &app.snapshot.head {
            Head::Branch(name) => name.clone(),
            Head::Unborn(name) => format!("{name} (no commits)"),
            Head::Detached(oid) => format!("detached {}", crate::history::short(oid)),
        };
        let spans = vec![
            Span::styled(" ", theme.dim),
            Span::styled("⎇ ", theme.branch),
            Span::styled(head, theme.branch),
        ];
        let mut right: Vec<Span<'static>> = Vec::new();
        if app.snapshot.ahead > 0 {
            right.push(Span::styled(
                format!("↑{} ", app.snapshot.ahead),
                theme.ahead,
            ));
        }
        if app.snapshot.behind > 0 {
            right.push(Span::styled(
                format!("↓{} ", app.snapshot.behind),
                theme.behind,
            ));
        }
        emit_row(frame, branch, spans, right);
    }

    // Message box: placeholder when closed, the docked composer when open.
    if msg.height > 0 {
        frame.buffer_mut().set_style(msg, theme.input_bg);
        match composer {
            Some(composer) => {
                let subject_caret = composer.field == crate::ui::commit::Field::Subject;
                let width = msg.width as usize;
                // The line that owns the keys gets the focus wash across the
                // whole row; the idle line keeps the quiet input surface.
                let focus_line = |mut spans: Vec<Span<'static>>, active: bool| -> Line<'static> {
                    let base = if active {
                        theme.selected
                    } else {
                        theme.input_bg
                    };
                    if active {
                        for span in &mut spans {
                            if let Some(bg) = theme.selected.bg {
                                span.style = span.style.bg(bg);
                            }
                            span.style = span.style.add_modifier(theme.selected.add_modifier);
                        }
                    }
                    let used: usize = spans.iter().map(|span| span.content.width()).sum();
                    if used < width {
                        spans.push(Span::styled(" ".repeat(width - used), base));
                    }
                    Line::from(spans)
                };
                let mut lines: Vec<Line<'static>> = Vec::new();
                let caret_style = if subject_caret {
                    theme.title.patch(theme.input_bg)
                } else {
                    theme.dim.patch(theme.input_bg)
                };
                let count = composer.subject.chars().count();
                let counter = format!("{count}/72");
                let counter_style = if count > 72 {
                    theme.deleted.patch(theme.input_bg)
                } else {
                    theme.faint.patch(theme.input_bg)
                };
                let hint = "ctrl+enter/f5";
                let prefix = if subject_caret { "› " } else { "  " };
                let placeholder = composer.subject.is_empty();
                let subject = if placeholder {
                    "Message"
                } else {
                    composer.subject.as_str()
                };
                let show_hint =
                    2 + subject.width() + 1 + counter.width() + 1 + hint.width() <= width;
                let right_width =
                    counter.width() + 1 + if show_hint { hint.width() + 1 } else { 0 };
                let limit = width.saturating_sub(2 + right_width + 1);
                let shown = clip_text(subject, limit);
                let subject_style = if placeholder {
                    if subject_caret {
                        theme.path.patch(theme.input_bg)
                    } else {
                        theme.faint.patch(theme.input_bg)
                    }
                } else {
                    theme.path.patch(theme.input_bg)
                };
                let mut first = vec![
                    Span::styled(prefix, caret_style),
                    Span::styled(shown, subject_style),
                ];
                // The submit hint rides on the subject line, right-aligned, the
                // way the closed box shows it; the char counter always stays so
                // an over-long subject is visible before committing.
                let used: usize = first.iter().map(|span| span.content.width()).sum();
                let room = width.saturating_sub(used + right_width);
                if room > 0 {
                    first.push(Span::styled(
                        " ".repeat(room),
                        theme.faint.patch(theme.input_bg),
                    ));
                }
                first.push(Span::styled(counter, counter_style));
                if show_hint {
                    first.push(Span::styled(
                        format!(" {hint}"),
                        theme.faint.patch(theme.input_bg),
                    ));
                }
                first.push(Span::styled(" ", theme.faint.patch(theme.input_bg)));
                lines.push(focus_line(first, subject_caret));
                let body_lines: Vec<&str> = composer.body.lines().collect();
                let shown = body_lines.iter().take(2).cloned().collect::<Vec<_>>();
                for (index, text) in shown.iter().enumerate() {
                    let caret = !subject_caret && index == 0;
                    let caret_style = if caret {
                        theme.title.patch(theme.input_bg)
                    } else {
                        theme.dim.patch(theme.input_bg)
                    };
                    lines.push(focus_line(
                        vec![
                            Span::styled(if caret { "› " } else { "  " }, caret_style),
                            Span::styled((*text).to_owned(), theme.path.patch(theme.input_bg)),
                        ],
                        caret,
                    ));
                }
                if !subject_caret && body_lines.is_empty() && lines.len() < msg.height as usize {
                    lines.push(focus_line(
                        vec![Span::styled("› ", theme.title.patch(theme.input_bg))],
                        true,
                    ));
                }
                if composer.signoff {
                    lines.push(Line::from(Span::styled(
                        "  signoff on",
                        theme.faint.patch(theme.input_bg),
                    )));
                }
                frame.render_widget(Paragraph::new(lines), msg);
                app.mouse_hits.push((
                    Rect { height: 1, ..msg },
                    crate::app::MouseAction::ComposerField(crate::ui::commit::Field::Subject),
                ));
                if msg.height > 1 {
                    app.mouse_hits.push((
                        Rect {
                            y: msg.y + 1,
                            height: msg.height - 1,
                            ..msg
                        },
                        crate::app::MouseAction::ComposerField(crate::ui::commit::Field::Body),
                    ));
                }
            }
            None => {
                emit_row(
                    frame,
                    Rect { height: 1, ..msg },
                    vec![
                        Span::styled(" ", theme.dim.patch(theme.input_bg)),
                        Span::styled("Message", theme.faint.patch(theme.input_bg)),
                    ],
                    vec![Span::styled(
                        "ctrl+enter/f5 ",
                        theme.faint.patch(theme.input_bg),
                    )],
                );
                app.mouse_hits.push((
                    Rect { height: 1, ..msg },
                    crate::app::MouseAction::ComposerSubmit,
                ));
            }
        }
    }

    // The blue button. Always drawn, the way VS Code's is; it submits while
    // the composer is open (ctrl+enter is the key spelling of the click).
    if button.height > 0 {
        frame.buffer_mut().set_style(button, theme.button_bg);
        let label = match composer {
            Some(composer) if composer.amend => "✓ Amend",
            _ => "✓ Commit",
        };
        let summary = staged_summary(app);
        let composing = composer.is_some();
        let mut spans = vec![Span::styled(format!(" {label}"), theme.button_bg)];
        let used = spans[0].content.width();
        let reserve = if composing { 0 } else { 2 };
        let room = (button.width as usize).saturating_sub(used + reserve);
        if !summary.is_empty() && summary.width() + 2 <= room {
            let pad = room - summary.width() - 1;
            spans.push(Span::styled(" ".repeat(pad), theme.button_bg));
            spans.push(Span::styled(
                format!("{summary} "),
                theme.button_bg.add_modifier(Modifier::BOLD),
            ));
        } else {
            spans.push(Span::styled(" ".repeat(room), theme.button_bg));
        }
        if !composing {
            spans.push(Span::styled("│⌄", theme.button_bg));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), button);
        if composing {
            app.hit_commit_menu = None;
            app.mouse_hits
                .push((button, crate::app::MouseAction::CommitButton));
        } else {
            let menu_width = 4.min(button.width);
            let menu_area = Rect {
                x: button.x + button.width.saturating_sub(4),
                y: button.y,
                width: menu_width,
                height: 1,
            };
            app.hit_commit_menu = Some(menu_area);
            if !matches!(app.overlay, Some(Overlay::CommitMenu { .. })) {
                let main_width = button.width.saturating_sub(menu_width);
                if main_width > 0 {
                    app.mouse_hits.push((
                        Rect {
                            width: main_width,
                            ..button
                        },
                        crate::app::MouseAction::CommitButton,
                    ));
                }
                app.mouse_hits
                    .push((menu_area, crate::app::MouseAction::CommitMenu));
            }
        }
    }
}

/// `3 files +42 -17` for the Commit button: what is actually in the index,
/// not what happens to be selected in the list.
fn staged_summary(app: &App) -> String {
    let files = app.counts.staged;
    if files == 0 {
        return String::new();
    }
    let mut summary = format!("{files} file{}", if files == 1 { "" } else { "s" });
    if let Some(stat) = app.group_stat(Group::Staged) {
        if stat.binary {
            summary.push_str(" bin");
        } else {
            if stat.added > 0 {
                summary.push_str(&format!(" +{}", stat.added));
            }
            if stat.removed > 0 {
                summary.push_str(&format!(" -{}", stat.removed));
            }
        }
    }
    summary
}

/// Cut `text` to `width` columns, ending in an ellipsis when something was
/// dropped. Zero width yields nothing.
fn clip_text(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = ch.width().unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        used += w;
        out.push(ch);
    }
    if used < width {
        out.push('…');
    }
    out
}

/// One line: leading spans, padding, then the right-aligned spans.
fn emit_row(frame: &mut Frame, area: Rect, left: Vec<Span<'static>>, right: Vec<Span<'static>>) {
    if area.height == 0 {
        return;
    }
    let used: usize = left.iter().map(|span| span.content.width()).sum();
    let right_w: usize = right.iter().map(|span| span.content.width()).sum();
    let room = (area.width as usize).saturating_sub(used + right_w);
    let mut spans = left;
    if room > 0 {
        spans.push(Span::raw(" ".repeat(room)));
    }
    spans.extend(right);
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// The Commit split-button's dropdown, anchored under the button in the
/// sidebar. Drawn after the frame (like the settings bar) so it floats over
/// the list's top rows; item rects land in `hit_commit_items`.
fn draw_commit_menu(frame: &mut Frame, app: &mut App, area: Rect, selected: usize) {
    let theme = &app.theme;
    let sidebar_x = app
        .hit_lists
        .first()
        .map(|hit| hit.area.x)
        .unwrap_or(area.x);
    let anchor_y = app
        .hit_commit_menu
        .map(|rect| rect.y + 1)
        .unwrap_or(area.y + 5);
    let width = 26u16.min(area.width.saturating_sub(sidebar_x - area.x));
    let height = (App::COMMIT_MENU_ITEMS.len() as u16 + 2)
        .min(area.height.saturating_sub(anchor_y - area.y));
    if width < 8 || height < 3 {
        return;
    }
    let box_area = Rect {
        x: sidebar_x,
        y: anchor_y,
        width,
        height,
    };
    frame.buffer_mut().set_style(box_area, theme.panel);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.dim);
    let inner = block.inner(box_area);
    frame.render_widget(block, box_area);
    app.hit_commit_items.clear();
    let mut lines: Vec<Line<'static>> = Vec::new();
    for (index, label) in App::COMMIT_MENU_ITEMS.iter().enumerate() {
        let row_y = inner.y + index as u16;
        if row_y >= inner.y + inner.height {
            break;
        }
        app.hit_commit_items.push((
            Rect {
                y: row_y,
                height: 1,
                ..inner
            },
            index,
        ));
        let style = if index == selected {
            theme.path.add_modifier(Modifier::BOLD).patch(theme.chip_bg)
        } else {
            theme.dim.patch(theme.panel)
        };
        let mut spans = vec![Span::styled(format!(" {label}"), style)];
        if index == selected {
            let used = spans[0].content.width();
            let room = (inner.width as usize).saturating_sub(used);
            if room > 0 {
                spans.push(Span::styled(" ".repeat(room), style));
            }
        }
        lines.push(Line::from(spans));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    app.restyle_diffs();
    app.mouse_hits.clear();
    let area = frame.area();
    app.screen_height = area.height as usize;
    app.screen_width = area.width as usize;

    // Settings are the one screen that must not hide what it changes: it is a
    // bar along the bottom, so the list and the patch stay visible and update
    // while a value is being cycled.
    let settings_bar = match &app.overlay {
        Some(Overlay::Settings { selected }) => Some(*selected),
        _ => None,
    };

    // Overlays own the whole screen: a modal that shares space with the list it
    // is about to change invites mis-readings. The one exception is the
    // composer in the classic Changes layout, which is docked in the sidebar
    // like VS Code's message box instead of taking the screen.
    let docked_composer =
        matches!(app.overlay, Some(Overlay::Composer(_))) && app.place == Place::Changes;
    match &app.overlay {
        Some(Overlay::Composer(composer)) if !docked_composer => {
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
            commit::draw(
                frame,
                composer,
                &app.theme,
                composer_area,
                app.jobs.busy(),
                &staged_summary(app),
            );
            let inner = Rect {
                x: composer_area.x + 1,
                y: composer_area.y + 1,
                width: composer_area.width.saturating_sub(2),
                height: composer_area.height.saturating_sub(2),
            };
            if inner.width > 0 && inner.height > 0 {
                app.mouse_hits.push((
                    Rect { height: 1, ..inner },
                    crate::app::MouseAction::ComposerField(crate::ui::commit::Field::Subject),
                ));
                let footer_y = inner.y + inner.height.saturating_sub(1);
                let body_top = inner.y.saturating_add(2);
                let body_height = footer_y.saturating_sub(body_top);
                if body_height > 0 {
                    app.mouse_hits.push((
                        Rect {
                            y: body_top,
                            height: body_height,
                            ..inner
                        },
                        crate::app::MouseAction::ComposerField(crate::ui::commit::Field::Body),
                    ));
                }
                let hints = "ctrl+enter commit  f5 works too  esc cancel  ctrl+s signoff";
                let signoff = if composer.signoff { "on" } else { "off" };
                let amend = if composer.amend { "yes" } else { "no" };
                let signoff_text = format!("signoff: {signoff}");
                let amend_text = format!("amend: {amend}");
                let base_x = inner.x + 1;
                let signoff_x = base_x;
                let hints_x = base_x + signoff_text.len() as u16 + 2 + amend_text.len() as u16 + 2;
                let hit = |x: u16, offset: usize, len: usize| Rect {
                    x: x.saturating_add(offset as u16),
                    y: footer_y,
                    width: len as u16,
                    height: 1,
                };
                app.mouse_hits.push((
                    hit(signoff_x, 0, signoff_text.len()),
                    crate::app::MouseAction::ComposerSignoff,
                ));
                if let Some(offset) = hints.find("ctrl+enter commit") {
                    app.mouse_hits.push((
                        hit(hints_x, offset, "ctrl+enter commit".len()),
                        crate::app::MouseAction::ComposerSubmit,
                    ));
                }
                if let Some(offset) = hints.find("f5 works too") {
                    app.mouse_hits.push((
                        hit(hints_x, offset, "f5 works too".len()),
                        crate::app::MouseAction::ComposerSubmit,
                    ));
                }
                if let Some(offset) = hints.find("esc cancel") {
                    app.mouse_hits.push((
                        hit(hints_x, offset, "esc cancel".len()),
                        crate::app::MouseAction::ComposerCancel,
                    ));
                }
                if let Some(offset) = hints.find("ctrl+s signoff") {
                    app.mouse_hits.push((
                        hit(hints_x, offset, "ctrl+s signoff".len()),
                        crate::app::MouseAction::ComposerSignoff,
                    ));
                }
            }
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
        Some(Overlay::Palette { query, selected }) => {
            let query = query.clone();
            let selected = *selected;
            palette::draw(frame, app, &query, selected, area);
            return;
        }
        Some(Overlay::Jump { query, selected }) => {
            let query = query.clone();
            let selected = *selected;
            jump::draw(frame, app, &query, selected, area);
            return;
        }
        Some(Overlay::Repos { selected }) => {
            repos::draw(frame, app, *selected, area);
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
        Some(Overlay::Composer(_))
        | Some(Overlay::CommitMenu { .. })
        | Some(Overlay::Confirm(_))
        | Some(Overlay::Settings { .. })
        | None => {}
    }

    app.hit_lists.clear();
    app.hit_tabs.clear();
    app.hit_tab_close.clear();
    app.hit_section_actions.clear();
    app.hit_row_stage = None;
    app.hit_row_discard = None;
    app.hit_copy.clear();
    app.hit_commit_menu = None;
    app.hit_diff = None;
    app.hit_places.clear();
    app.hit_rows.clear();
    app.hit_refresh = None;
    app.hit_settings = None;
    app.hit_command = None;

    // Five rows of chrome: the main header, the place-tab strip, its bottom
    // border rule, the working body, and the status bar.
    let chunks = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .split(area);
    draw_title_bar(frame, chunks[0], app);
    draw_place_tabs(frame, chunks[1], app);
    draw_header_rule(frame, chunks[2], app);

    let body = chunks[3];
    let work = body;
    match app.place {
        Place::Changes if app.zoomed && app.diff.is_some() => {
            // Zoomed: the patch takes the whole workspace and the list folds
            // away. Only `z` does this — the layout never moves on its own.
            app.hit_diff = Some(work);
            diff::draw(frame, app, work);
        }
        Place::Changes if app.zoomed => draw_zoomed_list(frame, work, app),
        Place::Changes => draw_classic(frame, work, app),
        Place::History => {
            history::draw(frame, app, work);
            // The file column replaces the commit list in an open inspector, so
            // only the plain list gets click-to-select rows.
            if app.history.inspector.is_none() {
                let area = Rect {
                    y: work.y + 1,
                    height: work.height.saturating_sub(1),
                    ..work
                };
                push_row_hits(
                    app,
                    area,
                    Place::History,
                    app.history.offset,
                    app.history.commits.len(),
                );
            }
        }
        Place::Graph => {
            graph::draw(frame, app, work);
            if app.history.inspector.is_none() {
                let area = graph::list_area(app, work);
                let mut y = 0usize;
                let budget = area.height as usize;
                for index in app.history.offset..app.history.commits.len() {
                    let connector = app
                        .history
                        .graph
                        .rows
                        .get(index)
                        .is_some_and(|row| !row.connectors.is_empty());
                    let height = if connector { 2 } else { 1 };
                    if y + height > budget {
                        break;
                    }
                    for sub in 0..height {
                        app.hit_rows.push((
                            Rect {
                                y: area.y + (y + sub) as u16,
                                height: 1,
                                ..area
                            },
                            Place::Graph,
                            index,
                        ));
                    }
                    y += height;
                }
            }
        }
        Place::Branches => {
            branches::draw(frame, app, work);
            let area = Rect {
                y: work.y + 1,
                height: work.height.saturating_sub(1),
                ..work
            };
            push_row_hits(
                app,
                area,
                Place::Branches,
                app.branches.offset,
                app.branches.len(),
            );
        }
        Place::Stash => {
            stash::draw(frame, app, work);
            if app.stash.peek.is_none() {
                let area = Rect {
                    y: work.y + 1,
                    height: work.height.saturating_sub(1),
                    ..work
                };
                push_row_hits(app, area, Place::Stash, app.stash.offset, app.stash.len());
            }
        }
        Place::Merge => match &app.resolver {
            Some(resolver) => merge::draw(frame, resolver, &app.theme, work, &mut app.mouse_hits),
            None => {
                // No conflicts to resolve is a normal, good state — say so
                // instead of showing an empty three-column shell.
                let hint = Paragraph::new(Line::from(Span::styled(
                    "  no conflicted files — nothing to resolve",
                    app.theme.dim,
                )));
                frame.render_widget(hint, work);
            }
        },
    }

    draw_welcome(frame, app, work);
    draw_tour(frame, app, work);
    draw_footer(frame, app, chunks[4]);

    let commit_menu = match &app.overlay {
        Some(Overlay::CommitMenu { selected }) => Some(*selected),
        _ => None,
    };
    if let Some(selected) = commit_menu {
        draw_commit_menu(frame, app, area, selected);
    }

    if let Some(selected) = settings_bar {
        app.mouse_hits.clear();
        settings::draw(frame, app, area, selected);
    }
}

/// Record one clickable row per line the list actually drew. Clicks use the
/// same row indices as the key handler, so selecting and clicking agree.
fn push_row_hits(app: &mut App, area: Rect, place: Place, offset: usize, count: usize) {
    for line in 0..area.height {
        let row = offset + line as usize;
        if row < count {
            app.hit_rows.push((
                Rect {
                    y: area.y + line,
                    height: 1,
                    ..area
                },
                place,
                row,
            ));
        }
    }
}

fn draw_prompt(frame: &mut Frame, app: &mut App, area: Rect) {
    let theme = app.theme;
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
    app.mouse_hits.push((
        Rect { height: 1, ..area },
        crate::app::MouseAction::CloseOverlay,
    ));
    let submit_width = 14u16.min(area.width);
    app.mouse_hits.push((
        Rect {
            x: area.x,
            y: area.y + 5,
            width: submit_width,
            height: 1,
        },
        crate::app::MouseAction::ConfirmYes,
    ));
    if area.width > submit_width {
        app.mouse_hits.push((
            Rect {
                x: area.x + submit_width,
                y: area.y + 5,
                width: area.width - submit_width,
                height: 1,
            },
            crate::app::MouseAction::ConfirmNo,
        ));
    }
}

fn draw_reset(frame: &mut Frame, app: &mut App, area: Rect) {
    let theme = app.theme;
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
    for (index, y) in [3u16, 4, 5].into_iter().enumerate() {
        app.mouse_hits.push((
            Rect {
                x: area.x,
                y: area.y + y,
                width: area.width,
                height: 1,
            },
            crate::app::MouseAction::OverlayActivate(index),
        ));
    }
    app.mouse_hits.push((
        Rect {
            x: area.x,
            y: area.y + 7,
            width: area.width,
            height: 1,
        },
        crate::app::MouseAction::CloseOverlay,
    ));
}

/// The stash scope menu: staged only, tracked changes, or include untracked.
fn draw_scope(frame: &mut Frame, app: &mut App, area: Rect) {
    let theme = app.theme;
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
    for (index, y) in [3u16, 4, 5].into_iter().enumerate() {
        app.mouse_hits.push((
            Rect {
                x: area.x,
                y: area.y + y,
                width: area.width,
                height: 1,
            },
            crate::app::MouseAction::OverlayRow(index),
        ));
    }
    app.mouse_hits.push((
        Rect {
            x: area.x,
            y: area.y + 7,
            width: area.width,
            height: 1,
        },
        crate::app::MouseAction::CloseOverlay,
    ));
}

/// `git blame`, one row per file line: who wrote it, and when.
fn draw_blame(frame: &mut Frame, app: &mut App, area: Rect, offset: usize) {
    let theme = app.theme;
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
        let stamp_width = stamp.width();
        let room = width.saturating_sub(stamp_width + 1);
        let mut text = String::new();
        let mut used = 0usize;
        for ch in entry.text.chars() {
            let w = ch.width().unwrap_or(0);
            if used + w > room {
                break;
            }
            used += w;
            text.push(ch);
        }
        lines.push(Line::from(vec![
            Span::styled(stamp, theme.dim),
            Span::styled(text, Style::default()),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), area);
    app.mouse_hits.push((
        Rect { height: 1, ..area },
        crate::app::MouseAction::CloseOverlay,
    ));
}

/// The files git has been told to ignore, and the key that brings one back.
fn draw_hidden(frame: &mut Frame, app: &mut App, area: Rect, selected: usize) {
    let theme = app.theme;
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
        app.mouse_hits.push((
            Rect { height: 1, ..area },
            crate::app::MouseAction::CloseOverlay,
        ));
        return;
    };
    if list.entries.is_empty() {
        lines.push(Line::from(Span::styled("  Nothing is hidden.", theme.dim)));
    }
    let body = area.height.saturating_sub(2) as usize;
    let total = list.entries.len();
    let selected = selected.min(total.saturating_sub(1));
    let start = if body == 0 {
        0
    } else {
        selected.saturating_sub(body.saturating_sub(1))
    };
    for (index, entry) in list.entries.iter().enumerate().skip(start).take(body) {
        let cursor = if index == selected { "▌" } else { " " };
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
    app.mouse_hits.push((
        Rect { height: 1, ..area },
        crate::app::MouseAction::CloseOverlay,
    ));
    for visible in 0..body.min(total.saturating_sub(start)) {
        app.mouse_hits.push((
            Rect {
                x: area.x,
                y: area.y + 2 + visible as u16,
                width: area.width,
                height: 1,
            },
            crate::app::MouseAction::OverlayRow(start + visible),
        ));
    }
}

fn draw_jobs(frame: &mut Frame, app: &mut App, area: Rect) {
    let theme = app.theme;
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
    app.mouse_hits.push((
        Rect { height: 1, ..area },
        crate::app::MouseAction::CloseOverlay,
    ));
}

/// The bottom status bar, plus explicit mouse buttons while a confirmation is
/// up so yes/no (or enter/cancel for typed confirms) can be clicked.
fn draw_footer(frame: &mut Frame, app: &mut App, area: Rect) {
    frame.buffer_mut().set_style(area, app.theme.chip_bg);
    if let Some(Overlay::Confirm(confirm)) = &app.overlay {
        // Confirmation is modal: only its buttons are mouse targets while it is
        // up, so a stray click on the list behind cannot run a second action.
        app.mouse_hits.clear();
        let narrow = area.width < 16;
        let (prompt, yes, no) = match confirm {
            Confirm::YesNo { hint, .. } => (
                hint.clone(),
                if narrow { " y " } else { " y yes " },
                if narrow { " n " } else { " n no " },
            ),
            Confirm::Typed {
                pending,
                expected,
                typed,
            } => (
                format!(
                    "{} · type {expected} then enter · typed: {typed}",
                    pending.describe()
                ),
                if narrow { " ok " } else { " enter " },
                if narrow { " x " } else { " cancel " },
            ),
        };
        let prompt = match &app.notice {
            Some(notice) => format!("{prompt}  ·  {notice}"),
            None => prompt,
        };
        let buttons_width = (yes.len() + no.len() + 1) as u16;
        let prompt_width = area.width.saturating_sub(buttons_width + 1);
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                prompt,
                Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD),
            ))),
            Rect {
                width: prompt_width,
                ..area
            },
        );
        let yes_x = area.x + prompt_width + 1;
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                yes,
                app.theme.selected.add_modifier(Modifier::BOLD),
            ))),
            Rect {
                x: yes_x,
                width: yes.len() as u16,
                height: 1,
                ..area
            },
        );
        app.mouse_hits.push((
            Rect {
                x: yes_x,
                y: area.y,
                width: yes.len() as u16,
                height: 1,
            },
            crate::app::MouseAction::ConfirmYes,
        ));
        let no_x = yes_x + yes.len() as u16;
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                no,
                app.theme.dim.patch(app.theme.chip_bg),
            ))),
            Rect {
                x: no_x,
                width: no.len() as u16,
                height: 1,
                ..area
            },
        );
        app.mouse_hits.push((
            Rect {
                x: no_x,
                y: area.y,
                width: no.len() as u16,
                height: 1,
            },
            crate::app::MouseAction::ConfirmNo,
        ));
        return;
    }
    let line = fit_footer_line(footer_line(app), area.width);
    let plain: String = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    frame.render_widget(Paragraph::new(line), area);
    if app.overlay.is_none() {
        register_footer_hits(app, area, &plain);
    }
}

fn fit_footer_line(line: Line<'static>, width: u16) -> Line<'static> {
    let used: usize = line.spans.iter().map(|span| span.content.width()).sum();
    if used <= width as usize || width == 0 {
        return line;
    }
    let budget = width.saturating_sub(1) as usize;
    let ellipsis_style = line.spans.last().map(|s| s.style).unwrap_or_default();
    let mut spans = Vec::new();
    let mut left = budget;
    for span in line.spans {
        if left == 0 {
            break;
        }
        let w = span.content.width();
        if w <= left {
            spans.push(span);
            left -= w;
        } else {
            let mut clipped = String::new();
            for ch in span.content.chars() {
                let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
                if cw > left {
                    break;
                }
                clipped.push(ch);
                left -= cw;
            }
            spans.push(Span::styled(clipped, span.style));
            break;
        }
    }
    spans.push(Span::styled("…", ellipsis_style));
    Line::from(spans)
}

fn draw_tour(frame: &mut Frame, app: &App, area: Rect) {
    let Some(step) = app.tour else {
        return;
    };
    if area.width < 24 || area.height < 6 {
        return;
    }
    let theme = app.theme;
    let steps = [
        (
            "Changes — the working tree",
            "j/k move · Space stages or unstages · x discards · c commits",
        ),
        (
            "Diff — review a change",
            "Enter opens the diff · n/p jumps blocks · W ignores whitespace · | splits",
        ),
        (
            "History and graph — look back",
            "2 history · 6 graph · Enter inspects a commit · y copies the sha",
        ),
        (
            "Help and commands",
            "? or F2 lists keys · : opens the command palette · F1 settings",
        ),
    ];
    let (title, body) = steps[step.min(steps.len() - 1)];
    let w = area.width.saturating_sub(4).min(66);
    let h = 7u16.min(area.height.saturating_sub(2));
    let box_area = Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    };
    frame.render_widget(Clear, box_area);
    let lines = vec![
        Line::from(Span::styled(title, theme.path.add_modifier(Modifier::BOLD))),
        Line::from(""),
        Line::from(body),
        Line::from(""),
        Line::from(Span::styled(
            format!(
                "{}/{} · n/Enter next · p back · Esc skips",
                step + 1,
                steps.len()
            ),
            theme.dim,
        )),
    ];
    let para = Paragraph::new(lines)
        .block(
            Block::new()
                .borders(Borders::ALL)
                .border_style(theme.cursor_bar)
                .title(" guided tour "),
        )
        .style(theme.panel);
    frame.render_widget(para, box_area);
}

fn draw_welcome(frame: &mut Frame, app: &App, area: Rect) {
    if !app.welcome || area.width < 20 || area.height < 6 {
        return;
    }
    let theme = app.theme;
    let w = area.width.saturating_sub(4).min(58);
    let h = area.height.saturating_sub(2).min(11);
    let box_area = Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    };
    frame.render_widget(Clear, box_area);
    let lines = vec![
        Line::from(Span::styled("Welcome to git-diff", theme.path.add_modifier(Modifier::BOLD))),
        Line::from(""),
        Line::from("  review a diff   Enter opens the selected file"),
        Line::from("  stage a change  space stages, x discards"),
        Line::from("  commit          c commits what is staged"),
        Line::from("  help            ? lists keys, F2 searches them"),
        Line::from("  command palette : runs any command"),
        Line::from(""),
        Line::from(Span::styled("Esc or Enter starts · click anywhere to dismiss", theme.dim)),
    ];
    let para = Paragraph::new(lines)
        .block(Block::new().borders(Borders::ALL).border_style(theme.cursor_bar).title(" git-diff "))
        .style(theme.panel);
    frame.render_widget(para, box_area);
}

/// Turn the visible footer key hints into click targets for the current place.
/// Only phrases that name an action get a hit rect, so clicking blank status
/// text does nothing.
fn register_footer_hits(app: &mut App, area: ratatui::layout::Rect, text: &str) {
    use crate::app::{MouseAction, PlaceAction};
    let mut pending: Vec<(Rect, MouseAction)> = Vec::new();
    let find = |phrase: &str| -> Option<(u16, u16)> {
        let byte = text.find(phrase)?;
        let x = area.x + text[..byte].width() as u16;
        let width = phrase.width() as u16;
        Some((x, width.min((area.x + area.width).saturating_sub(x))))
    };
    let add = |pending: &mut Vec<(Rect, MouseAction)>, phrase: &str, action: MouseAction| {
        if let Some((x, width)) = find(phrase)
            && width > 0
        {
            pending.push((
                Rect {
                    x,
                    y: area.y,
                    width,
                    height: 1,
                },
                action,
            ));
        }
    };
    match app.place {
        Place::Changes => match app.focus {
            Focus::Diff => {
                add(&mut pending, "space stage hunk", MouseAction::DiffStage);
                add(&mut pending, "d discard", MouseAction::DiffDiscard);
                add(&mut pending, "v lines", MouseAction::DiffToggleVisual);
                add(&mut pending, "f fold", MouseAction::DiffFold);
                add(&mut pending, "T wrap", MouseAction::DiffWrap);
                add(&mut pending, "| layout", MouseAction::DiffRelayout);
                add(&mut pending, "/ find", MouseAction::StartSearch);
                if let Some(x) = text
                    .find("n/p hunk")
                    .map(|byte| area.x + text[..byte].width() as u16)
                {
                    pending.push((
                        Rect {
                            x,
                            y: area.y,
                            width: 1.min((area.x + area.width).saturating_sub(x)),
                            height: 1,
                        },
                        MouseAction::DiffNext,
                    ));
                    let px = x.saturating_add(2);
                    pending.push((
                        Rect {
                            x: px,
                            y: area.y,
                            width: 1.min((area.x + area.width).saturating_sub(px)),
                            height: 1,
                        },
                        MouseAction::DiffPrevious,
                    ));
                }
            }
            Focus::Worktree => {
                add(&mut pending, "/ filter", MouseAction::StartFilter);
            }
            Focus::Inspector => {}
        },
        Place::History | Place::Graph => {
            add(
                &mut pending,
                "enter inspect",
                MouseAction::PlaceAction(PlaceAction::HistoryInspect),
            );
            add(
                &mut pending,
                "a author",
                MouseAction::PlaceAction(PlaceAction::HistoryAuthor),
            );
            add(
                &mut pending,
                "/ message",
                MouseAction::PlaceAction(PlaceAction::HistoryMessage),
            );
            add(
                &mut pending,
                "p path",
                MouseAction::PlaceAction(PlaceAction::HistoryPath),
            );
            add(
                &mut pending,
                "c pick",
                MouseAction::PlaceAction(PlaceAction::HistoryCherryPick),
            );
            add(
                &mut pending,
                "v revert",
                MouseAction::PlaceAction(PlaceAction::HistoryRevert),
            );
            add(
                &mut pending,
                "x reset",
                MouseAction::PlaceAction(PlaceAction::HistoryReset),
            );
            add(
                &mut pending,
                "y sha",
                MouseAction::PlaceAction(PlaceAction::HistoryCopySha),
            );
            if let Some(byte) = text.find("b/t branch/tag") {
                let base = area.x + text[..byte].width() as u16;
                for (offset, action) in [
                    (0u16, PlaceAction::HistoryBranch),
                    (2u16, PlaceAction::HistoryTag),
                ] {
                    let x = base.saturating_add(offset);
                    pending.push((
                        Rect {
                            x,
                            y: area.y,
                            width: 1.min((area.x + area.width).saturating_sub(x)),
                            height: 1,
                        },
                        MouseAction::PlaceAction(action),
                    ));
                }
            }
            add(&mut pending, "| layout", MouseAction::DiffRelayout);
            add(&mut pending, "/ find", MouseAction::StartSearch);
        }
        Place::Branches => {
            for (phrase, action) in [
                ("enter checkout", PlaceAction::BranchCheckout),
                ("enter new branch from it", PlaceAction::BranchCheckout),
                ("enter explains", PlaceAction::BranchCheckout),
                ("n new", PlaceAction::BranchNew),
                ("n add", PlaceAction::BranchNew),
                ("R rename", PlaceAction::BranchRename),
                ("d delete", PlaceAction::BranchDelete),
                ("d remove", PlaceAction::BranchDelete),
                ("u undo", PlaceAction::BranchUndo),
                ("U upstream", PlaceAction::BranchUpstream),
                ("U url", PlaceAction::BranchRemoteUrl),
                ("p push", PlaceAction::BranchPush),
                ("f fetch", PlaceAction::BranchFetch),
                ("l pull", PlaceAction::BranchPull),
                ("P prune", PlaceAction::BranchPrune),
            ] {
                add(&mut pending, phrase, MouseAction::PlaceAction(action));
            }
        }
        Place::Stash => {
            for (phrase, action) in [
                ("enter peek", PlaceAction::StashPeek),
                ("s stash", PlaceAction::StashNew),
                ("a apply", PlaceAction::StashApply),
                ("p pop", PlaceAction::StashPop),
                ("d drop", PlaceAction::StashDrop),
                ("r refresh", PlaceAction::StashRefresh),
            ] {
                add(&mut pending, phrase, MouseAction::PlaceAction(action));
            }
            add(&mut pending, "| layout", MouseAction::DiffRelayout);
            add(&mut pending, "/ find", MouseAction::StartSearch);
        }
        Place::Merge => {}
    }
    app.mouse_hits.extend(pending);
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

    if let Some(external) = &app.external_notice {
        return Line::from(Span::styled(external.clone(), theme.modified));
    }

    if matches!(app.place, Place::History | Place::Graph) {
        let in_inspector = app.focus == Focus::Inspector;
        let keys = if in_inspector {
            "tab files  z zoom  q close  j/k line  n/p hunk  f fold  w vs worktree  | layout  / find"
        } else if app.history.inspector.is_some() {
            "esc back  tab patch  j/k file  enter open  a author  / message  p path  y sha"
        } else if app.place == Place::Graph {
            "esc back  enter inspect  a author  / message  p path  b/t branch/tag  c pick  v revert"
        } else {
            "esc back  enter inspect  a author  / message  p path  b/t branch/tag  c pick  v revert  x reset"
        };
        let label = app
            .history
            .selected_commit()
            .map(|commit| format!("{} {}", commit.short(), commit.subject))
            .unwrap_or_else(|| "no commit selected".to_owned());
        return Line::from(vec![
            Span::styled(label, theme.title),
            Span::styled(format!("   {keys}"), theme.dim),
        ]);
    }

    if app.place == Place::Branches {
        let keys = match app.branches.section {
            crate::branches::Section::Local => {
                "enter checkout  n new  R rename  d delete  u undo  U upstream  p push  f fetch  l pull"
            }
            crate::branches::Section::Remotes => {
                "enter new branch from it  f fetch  P prune  n add  R rename  U url  d remove  p push"
            }
            crate::branches::Section::Tags => "enter explains  n new tag  d delete  p push tag",
        };
        let label = app
            .branches
            .selected_name()
            .map(str::to_owned)
            .unwrap_or_else(|| "nothing selected".to_owned());
        return Line::from(vec![
            Span::styled(label, theme.title),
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
            Span::styled(label, theme.title),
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
            Span::styled(label, theme.title),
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
            "q quit  tab list  z zoom  esc back  space stage hunk  d discard  v lines  n/p hunk  f fold  W ws  T wrap  | layout  / find"
        }
        Focus::Worktree if app.rows.is_empty() => "q quit  r refresh  c commit (nothing staged)",
        Focus::Worktree => {
            "q quit  space stage  tab diff  z zoom  m mark  x discard  c commit  a amend  / filter  f2 help"
        }
        Focus::Inspector => {
            "tab files  z zoom  esc close  j/k line  n/p hunk  f fold  w vs worktree  | layout  / find"
        }
    };

    if app.focus == Focus::Diff {
        let path = app
            .diff
            .as_ref()
            .map(|diff| diff.path.clone())
            .unwrap_or_default();
        return Line::from(vec![
            Span::styled(path, theme.title),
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
        Span::styled(path, theme.title),
        Span::styled(format!("   {keys}"), theme.dim),
    ])
}
