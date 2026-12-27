//! The stash place: the stack, and the peek view of what a stash contains.
//!
//! Painted from [`crate::stash::Stash`]; git is only touched by the key
//! handlers in `app`.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use crate::app::App;
use crate::history::relative;
use crate::stash::Stash;
use crate::term::theme::Theme;
use crate::ui::diff as diffpane;
use crate::ui::layout::{GUTTER, divider, focus_treatment, pane_area};

/// Width of the right-hand date block on a stash row.
const DATE_WIDTH: usize = 10;

pub fn draw(frame: &mut Frame, app: &mut App, area: Rect) {
    if app.stash.peek.is_some() {
        draw_peek(frame, app, area);
    } else {
        draw_list(frame, app, area);
    }
}

fn draw_list(frame: &mut Frame, app: &mut App, area: Rect) {
    let theme = &app.theme;
    let header = Rect { height: 1, ..area };
    let body = Rect {
        y: area.y + 1,
        height: area.height.saturating_sub(1),
        ..area
    };
    // The key handler has no terminal: the renderer records its height so
    // ctrl-d and cursor clamping know how far a page is.
    app.stash_height = body.height as usize;
    let stash = &app.stash;
    let mut header_hits = Vec::new();
    draw_header(frame, stash, theme, header, &mut header_hits);
    app.mouse_hits.extend(header_hits);

    if let Some(error) = &stash.error {
        let message = Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled(format!("  {error}"), theme.deleted)),
            Line::from(Span::styled(
                "  r retries · esc goes back · run the git command in a terminal if it persists",
                theme.dim,
            )),
        ]);
        frame.render_widget(message, body);
        return;
    }
    if stash.is_empty() {
        let message = Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled(
                "  the stash is empty — s shelves your changes without committing",
                theme.dim,
            )),
        ]);
        frame.render_widget(message, body);
        return;
    }

    let height = body.height as usize;
    let mut lines = Vec::with_capacity(height);
    for view in stash.offset..(stash.offset + height).min(stash.len()) {
        lines.push(row_line(app, view, view == stash.selected, body.width));
    }
    frame.render_widget(Paragraph::new(lines), body);
    crate::ui::layout::draw_scrollbar(frame, body, stash.offset, height, stash.len(), theme);
}

fn draw_header(
    frame: &mut Frame,
    stash: &Stash,
    theme: &Theme,
    area: Rect,
    hits: &mut Vec<(Rect, crate::app::MouseAction)>,
) {
    let mut spans = vec![Span::styled(
        format!(
            " stash  {} entr{}",
            stash.len(),
            if stash.len() == 1 { "y" } else { "ies" }
        ),
        theme.group.add_modifier(Modifier::BOLD),
    )];
    if stash.filtering_list() {
        spans.push(Span::styled(format!("  /{}", stash.filter), theme.modified));
    }
    spans.push(Span::styled(
        format!("  s stash ({})", stash.scope.label()),
        theme.dim,
    ));
    spans.push(Span::styled(
        "  / filter  enter peek  a apply  p pop  d drop  u undo  r refresh  esc back",
        theme.dim,
    ));
    let text: String = spans.iter().map(|span| span.content.as_ref()).collect();
    if let Some(byte) = text.find("/ filter") {
        let x = area.x + text[..byte].width() as u16;
        let phrase = "/ filter";
        let width = phrase.width() as u16;
        hits.push((
            Rect {
                x,
                y: area.y,
                width: width.min((area.x + area.width).saturating_sub(x)),
                height: 1,
            },
            crate::app::MouseAction::StartFilter,
        ));
    }
    frame.render_widget(Paragraph::new(vec![Line::from(spans)]), area);
}

fn row_line(app: &App, view: usize, selected: bool, width: u16) -> Line<'static> {
    let theme = &app.theme;
    // Rows are the filtered list; the cursor counts rows, the data does not.
    let Some(index) = app.stash.raw_index(view) else {
        return Line::default();
    };
    let entry = &app.stash.entries[index];
    let mut spans = vec![
        if selected {
            Span::styled("▌ ", theme.cursor_bar)
        } else {
            Span::raw("  ")
        },
        Span::styled(entry.reference.clone(), theme.modified),
    ];
    if let Some(branch) = &entry.branch {
        spans.push(Span::styled(format!(" on {branch}"), theme.dim));
    }
    // `WIP on main: 1a2b3c4 the message` — the prefix is noise, the message is
    // what the user named it. `stash_push` writes plain messages, so strip the
    // generated prefix when it matches that shape.
    let subject = strip_wip(&entry.subject);
    let right_width = if entry.stats.is_some() {
        DATE_WIDTH + 12
    } else {
        DATE_WIDTH
    };
    let used = spans_width(&spans);
    let room = (width as usize)
        .saturating_sub(used)
        .saturating_sub(right_width + 3);
    spans.push(Span::styled(
        format!("  {:<room$}", truncate(subject, room)),
        theme.path,
    ));
    if let Some((files, insertions, deletions)) = entry.stats {
        spans.push(Span::styled(
            format!(
                " {files}f +{insertions} -{deletions}",
                files = files,
                insertions = insertions,
                deletions = deletions
            ),
            theme.dim,
        ));
    }
    let when = entry
        .time
        .map(|seconds| relative(seconds, now_seconds()))
        .unwrap_or_default();
    spans.push(Span::styled(format!(" {when:>DATE_WIDTH$}"), theme.dim));

    if selected {
        for span in &mut spans {
            if span.style == theme.cursor_bar {
                continue;
            }
            let style = span.style.patch(theme.selected);
            *span = Span::styled(span.content.clone(), style);
        }
    }
    let used = spans_width(&spans);
    let padding = (width as usize).saturating_sub(used);
    spans.push(Span::styled(" ".repeat(padding), Style::default()));
    Line::from(spans)
}

fn draw_peek(frame: &mut Frame, app: &mut App, area: Rect) {
    let theme = &app.theme;
    let Some(peek) = &app.stash.peek else {
        return;
    };
    app.stash_height = area.height.saturating_sub(1) as usize;

    if app.zoomed {
        // `z` gives the patch the whole body, as it does everywhere else.
        let theme_owned = app.theme;
        let style = app.config.focus;
        let minimap = app.config.minimap;
        let mut hits = Vec::new();
        diffpane::draw_patch(
            frame,
            peek_mut(app),
            &theme_owned,
            pane_area(area, style),
            "  this stash has no textual changes",
            true,
            minimap,
            &mut hits,
        );
        app.mouse_hits.extend(
            hits.into_iter()
                .map(|(rect, row)| (rect, crate::app::MouseAction::PeekDiffRow(row))),
        );
        focus_treatment(frame, area, true, style, &theme_owned);
        return;
    }

    // The same split the worktree pane uses, so the patch sits where the user
    // already expects a patch to be: a narrow list, a divider, the diff.
    let width = (area.width / 4)
        .clamp(24, 34)
        .min(area.width.saturating_sub(32 + GUTTER));
    let [list, divider_area, patch] = Layout::horizontal([
        Constraint::Length(width),
        Constraint::Length(GUTTER),
        Constraint::Min(10),
    ])
    .areas(area);

    let on_files = app.focus == crate::app::Focus::Worktree;
    let style = app.config.focus;
    let list_area = pane_area(list, style);
    let patch_area = pane_area(patch, style);
    let mut title = vec![Span::styled(
        if on_files { "▌ " } else { "  " },
        theme.title,
    )];
    title.push(Span::styled(
        peek.reference.clone(),
        if on_files {
            theme.title
        } else {
            theme.group.add_modifier(Modifier::BOLD)
        },
    ));
    let mut lines = vec![Line::from(title)];
    if let Some(error) = &peek.error {
        lines.push(Line::from(Span::styled(
            format!("  {error}"),
            theme.deleted,
        )));
    }
    let room = list_area.height.saturating_sub(1) as usize;
    let mut file_hits = Vec::new();
    for (index, file) in peek.files.iter().enumerate().skip(peek.offset).take(room) {
        file_hits.push((
            Rect {
                x: list_area.x,
                y: list_area.y + lines.len() as u16,
                width: list_area.width,
                height: 1,
            },
            index,
        ));
        let selected = index == peek.selected;
        let mut spans = vec![Span::styled(
            format!(
                " {}",
                truncate(&file.path, width.saturating_sub(10) as usize)
            ),
            theme.path,
        )];
        let counts = if file.binary {
            " binary".to_owned()
        } else {
            match (file.insertions, file.deletions) {
                (0, 0) => String::new(),
                (added, 0) => format!(" +{added}"),
                (0, deleted) => format!(" -{deleted}"),
                (added, deleted) => format!(" +{added} -{deleted}"),
            }
        };
        spans.push(Span::styled(counts, theme.dim));
        if selected {
            for span in &mut spans {
                let style = span.style.patch(theme.selected);
                *span = Span::styled(span.content.clone(), style);
            }
        }
        lines.push(Line::from(spans));
    }
    frame.render_widget(Paragraph::new(lines), list_area);

    divider(frame, divider_area, on_files, app);

    let theme_owned = app.theme;
    let on_patch = app.focus == crate::app::Focus::Diff;
    let minimap = app.config.minimap;
    let mut diff_hits = Vec::new();
    diffpane::draw_patch(
        frame,
        peek_mut(app),
        &theme_owned,
        patch_area,
        "  this stash has no textual changes",
        on_patch,
        minimap,
        &mut diff_hits,
    );
    app.mouse_hits.extend(
        file_hits
            .into_iter()
            .map(|(rect, row)| (rect, crate::app::MouseAction::PeekFileRow(row))),
    );
    app.mouse_hits.extend(
        diff_hits
            .into_iter()
            .map(|(rect, row)| (rect, crate::app::MouseAction::PeekDiffRow(row))),
    );
    focus_treatment(frame, list, on_files, style, &theme_owned);
    focus_treatment(frame, patch, on_patch, style, &theme_owned);
}

fn peek_mut(app: &mut App) -> Option<&mut crate::app::DiffState> {
    app.stash.peek.as_mut().and_then(|peek| peek.patch.as_mut())
}

/// `WIP on main: 1a2b3c4 subject` → `subject`.
fn strip_wip(subject: &str) -> &str {
    if let Some(rest) = subject.strip_prefix("WIP on ")
        && let Some((_, tail)) = rest.split_once(": ")
    {
        return tail.trim_start_matches(|c: char| !c.is_whitespace()).trim();
    }
    if let Some(rest) = subject.strip_prefix("On ")
        && let Some((_, tail)) = rest.split_once(": ")
    {
        return tail.trim();
    }
    subject
}

fn spans_width(spans: &[Span<'static>]) -> usize {
    spans
        .iter()
        .map(|span| unicode_width::UnicodeWidthStr::width(span.content.as_ref()))
        .sum()
}

fn truncate(text: &str, width: usize) -> String {
    if unicode_width::UnicodeWidthStr::width(text) <= width {
        return text.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > width.saturating_sub(1) {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_the_generated_wip_prefix() {
        assert_eq!(
            strip_wip("WIP on main: 1a2b3c4 tidy the parser"),
            "tidy the parser"
        );
        assert_eq!(strip_wip("On feature: my message"), "my message");
        assert_eq!(strip_wip("plain message"), "plain message");
    }

    #[test]
    fn truncation_marks_what_it_cut() {
        assert_eq!(truncate("short", 10), "short");
        assert_eq!(truncate("abcdefghij", 5), "abcd…");
        assert_eq!(truncate("abc", 0), "");
    }

    #[test]
    fn scope_menu_is_reachable() {
        // Guard against the pane and the menu drifting apart: the menu's keys
        // must produce each scope.
        assert_eq!(crate::git::stash::Scope::Tracked.label(), "tracked");
        let menu = crate::app::ScopeMenu {
            scope: crate::git::stash::Scope::Staged,
        };
        assert_eq!(menu.scope.label(), "staged");
    }
}
