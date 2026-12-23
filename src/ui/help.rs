//! The key reference: what the keys do *here*, not a manual of every key there is.
//!
//! A TUI that hides its keys behind a man page is a TUI whose keys nobody
//! finds. This screen is built from the four tables below plus the current
//! place, so the list a user reads is the list that actually applies where they
//! pressed `?` — and it is scrollable, because a 40-row terminal cannot hold
//! every layer at once.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, Place};
use crate::term::theme::Theme;

/// One row of the reference.
pub struct Binding {
    pub key: &'static str,
    pub what: &'static str,
}

const fn row(key: &'static str, what: &'static str) -> Binding {
    Binding { key, what }
}

const GLOBAL: &[Binding] = &[
    row(
        "1 – 6",
        "changes · history · branches · stash · merge · graph",
    ),
    row("?, F2", "this help"),
    row(":", "command palette (type a name, Enter to run)"),
    row("Ctrl+P", "fuzzy jump: files · commits · refs · commands"),
    row("Ctrl+O", "switch between recently opened repositories"),
    row("{ / }", "sidebar narrower / wider (saved)"),
    row("F1", "settings (saved as you change them)"),
    row("F3", "job log"),
    row("q", "quit (waits for a running write)"),
    row("Ctrl+C", "quit now"),
    row("Esc", "back one level"),
    row(
        "mouse",
        "wheel scrolls · click picks · click again/double opens · overlays work too",
    ),
];

const CHANGES: &[Binding] = &[
    row("j / k", "move (arrows too)"),
    row("gg / ge", "first / last  (G works too)"),
    row("z", "zoom this pane; z again to go back"),
    row("Ctrl+F/B", "a page down / up"),
    row("PgDn/PgUp", "10 rows down / up"),
    row("Ctrl+j/k", "next / previous section"),
    row("]s / [s", "the same, helix style"),
    row("Tab", "keys to the patch"),
    row("/", "filter the list by path  (every word must match)"),
    row("Esc", "clear the filter"),
    row("Space", "stage or unstage"),
    row("S / X", "stage / discard the whole section"),
    row("x", "discard"),
    row("u", "undo the last discard"),
    row("y", "copy the path"),
    row("R / D", "rename / delete the file"),
    row("i", "add the path to .gitignore"),
    row(
        "H / W",
        "hide from status (assume-unchanged / skip-worktree)",
    ),
    row("F4", "the files hidden from status"),
    row("m", "mark  (Shift+J/K extends)"),
    row("Enter", "open the diff, or the resolver on a conflict"),
    row("e", "open the file in $EDITOR"),
    row("B", "blame the file"),
    row("c / a", "commit / amend"),
    row("Ctrl+Z", "undo the last commit"),
    row("Ctrl+K", "cancel queued writes"),
    row("r", "refresh"),
];

const DIFF: &[Binding] = &[
    row("j / k", "scroll (Ctrl+D/U half page)"),
    row("gg / ge", "start / end  (G works too)"),
    row("Ctrl+F/B", "a page down / up"),
    row("Shift+J/K", "half a page down / up"),
    row("Ctrl+j/k", "next / previous change block"),
    row("]h / [h", "the same, helix style"),
    row("Tab", "keys back to the list"),
    row("z", "zoom the patch; z again to go back"),
    row("n / p", "next / previous change block"),
    row("|", "split ⇄ inline"),
    row("f", "fold / unfold unchanged context"),
    row("W / T", "ignore whitespace · wrap long lines"),
    row("> / <", "scroll sideways  (l / → / + / − too)"),
    row("H / L", "half a screen sideways"),
    row("0", "back to the first column"),
    row("/", "search  (enter finds, esc closes)"),
    row("e", "open in $EDITOR at this line"),
    row("Space", "stage or unstage the block"),
    row("v", "select lines (Space stages, d discards)"),
    row("r", "reload the patch"),
    row("Esc", "back to the list"),
];

const HISTORY: &[Binding] = &[
    row("j / k", "move (pages load as you scroll)"),
    row("Shift+J/K", "half a page down / up  (Ctrl+D/U too)"),
    row("Ctrl+F/B", "a page down / up"),
    row("Enter", "commit inspector"),
    row("/ a p", "filter by message · author · path"),
    row("s", "search code: what the commit added or removed"),
    row("Esc", "clear filters, then leave"),
    row("b / t", "branch / tag at this commit"),
    row("z", "zoom the inspector; z again to go back"),
    row("c / v", "cherry-pick / revert"),
    row("x", "reset (soft · mixed · hard)"),
    row("o", "check out this commit (detached)"),
    row("y", "copy the sha"),
    row("w", "the commit applied to the worktree"),
];

const GRAPH: &[Binding] = &[
    row("j / k", "move the graph (pages load as you scroll)"),
    row("Shift+J/K", "half a page down / up  (Ctrl+D/U too)"),
    row("Ctrl+F/B", "a page down / up"),
    row("Enter", "open files and patch for this commit"),
    row("/ a p s", "filter by message · author · path · code"),
    row("Esc", "clear filters, then leave"),
    row("b / t", "branch / tag at this commit"),
    row("y", "copy the sha"),
];

const INSPECTOR: &[Binding] = &[
    row("j / k", "line in the patch"),
    row("Tab", "changed files (j/k picks there)"),
    row("n / p", "next / previous change block"),
    row("Shift+J/K", "half a page down / up"),
    row("PgDn/PgUp", "a page down / up"),
    row("Ctrl+F/B", "a page down / up"),
    row("w", "commit patch ⇄ commit vs worktree"),
    row("| / /", "layout · search inside the patch"),
    row("f", "fold / unfold unchanged context"),
    row(
        "> / <  H / L  0",
        "scroll sideways · half a screen · back to column 0",
    ),
    row("z", "zoom the patch; z again to go back"),
    row("Esc", "back to the list"),
];

const BRANCHES: &[Binding] = &[
    row("/", "filter the list by name"),
    row("Shift+J/K", "half a page down / up"),
    row("Ctrl+F/B", "a page down / up"),
    row("Tab", "local → remotes → tags"),
    row("Enter", "check out"),
    row("n", "new branch / remote / tag"),
    row("R", "rename branch · rename remote (per section)"),
    row("d", "delete (typed) · remote: remove it"),
    row("u", "undo the last delete"),
    row("U", "upstream · remote url (per section)"),
    row("m / b", "merge / rebase into the current branch"),
    row("f / p / l", "fetch · push · pull"),
    row("P", "force-push (--force-with-lease)"),
];

const STASH: &[Binding] = &[
    row("/", "filter the list by message"),
    row("Shift+J/K", "half a page down / up"),
    row("Ctrl+F/B", "a page down / up"),
    row("Enter", "peek: files, then the patch"),
    row("z", "zoom the patch; z again to go back"),
    row("s", "stash (choose a scope)"),
    row("a / p", "apply / pop"),
    row("d", "drop (typed)"),
    row("u", "undo the last drop"),
    row("> / <", "scroll the patch sideways in the peek"),
    row("f / T", "fold context · wrap long lines"),
];

const MERGE: &[Binding] = &[
    row("j / k", "conflict block (gg / ge / G ends)"),
    row("o / t", "take ours / theirs"),
    row("b / x", "take both / neither"),
    row("r / u", "take base / undo the choice"),
    row("s / m", "save · save and stage"),
    row("e", "edit the file in $EDITOR (fine merges)"),
    row("n", "next conflicted file"),
    row("c / a", "continue / abort the operation"),
];

/// The sections to show, in the order a reader needs them: the place they are
/// in first, then whatever layer sits on top of it, then the global keys.
fn sections(app: &App) -> Vec<(&'static str, &'static [Binding])> {
    let mut out: Vec<(&'static str, &'static [Binding])> = Vec::new();
    match app.place {
        Place::Changes => {
            if app.place == Place::Changes && app.focus == crate::app::Focus::Diff {
                out.push(("diff pane", DIFF));
            } else {
                out.push(("changes", CHANGES));
            }
        }
        Place::History => {
            if app.history.inspector.is_some() {
                out.push(("commit inspector", INSPECTOR));
            }
            out.push(("history", HISTORY));
        }
        Place::Graph => {
            if app.history.inspector.is_some() {
                out.push(("commit inspector", INSPECTOR));
            }
            out.push(("graph", GRAPH));
        }
        Place::Branches => out.push(("branches, remotes, tags", BRANCHES)),
        Place::Stash => out.push(("stash", STASH)),
        Place::Merge => out.push(("conflict resolver", MERGE)),
    }
    out.push(("everywhere", GLOBAL));
    out
}

fn fuzzy(query: &str, haystack: &str) -> bool {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    let haystack = haystack.to_lowercase();
    if haystack.contains(&needle) {
        return true;
    }
    let mut chars = haystack.chars();
    needle.chars().all(|want| chars.any(|have| have == want))
}

/// Sections surviving the help search, in display order.
fn filtered_sections(app: &App) -> Vec<(&'static str, Vec<&'static Binding>)> {
    let query = app.help_query.trim();
    sections(app)
        .into_iter()
        .filter_map(|(title, bindings)| {
            if query.is_empty() || fuzzy(query, title) {
                return Some((title, bindings.iter().collect()));
            }
            let matched: Vec<&Binding> = bindings
                .iter()
                .filter(|binding| fuzzy(query, &format!("{} {}", binding.key, binding.what)))
                .collect();
            (!matched.is_empty()).then_some((title, matched))
        })
        .collect()
}

/// Build the lines once, so scrolling and drawing agree on what a row is.
fn lines(app: &App, theme: &Theme) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();
    let sections = filtered_sections(app);
    if sections.is_empty() {
        out.push(Line::from(Span::styled(
            format!("  no keys match /{}", app.help_query.trim()),
            theme.dim,
        )));
        return out;
    }
    for (index, (title, bindings)) in sections.into_iter().enumerate() {
        if index > 0 {
            out.push(Line::default());
        }
        out.push(Line::from(Span::styled(
            title.to_uppercase(),
            theme.group.add_modifier(Modifier::BOLD),
        )));
        for binding in bindings {
            out.push(Line::from(vec![
                Span::styled(
                    format!("  {:<10}", binding.key),
                    Style::default().fg(theme.branch.fg.unwrap_or_default()),
                ),
                Span::styled(binding.what, Style::default()),
            ]));
        }
    }
    out
}

/// Plain-text copy of the key reference (the filtered slice if a search is
/// active), for `y` in the help overlay.
pub fn plain_text(app: &App) -> String {
    let mut out = String::new();
    let sections = filtered_sections(app);
    for (index, (title, bindings)) in sections.into_iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&title.to_uppercase());
        out.push('\n');
        for binding in bindings {
            out.push_str(&format!("  {:<10} {}\n", binding.key, binding.what));
        }
    }
    out.trim_end().to_owned()
}

pub fn draw(frame: &mut Frame, app: &mut App, area: Rect, offset: usize) {
    let theme = app.theme;
    // A margin keeps the list from touching the window edge, where terminals
    // that draw a border of their own would eat the first column.
    let box_area = box_area(area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.dim)
        .title(Span::styled(" keys  ·  esc closes ", theme.path));
    let inner = block.inner(box_area);
    frame.render_widget(block, box_area);
    app.mouse_hits.push((
        Rect {
            height: 1,
            ..box_area
        },
        crate::app::MouseAction::CloseOverlay,
    ));

    let body = lines(app, &theme);
    let total = body.len();
    let rows = visible_rows(area.height);
    let max_offset = total.saturating_sub(rows);
    let offset = offset.min(max_offset);
    let chunk: Vec<Line> = body.into_iter().skip(offset).take(rows).collect();
    // One column of air inside the border, so the first glyph of a key is not
    // glued to the frame.
    let body_area = Rect {
        x: inner.x + 1,
        width: inner.width.saturating_sub(2),
        height: inner.height.saturating_sub(1),
        ..inner
    };
    frame.render_widget(Paragraph::new(chunk), body_area);

    // Say which slice is on screen: a silently clipped key list reads as a
    // complete one, and the reader never learns there is more.
    let scroll = if app.help_searching {
        format!("  /{}_   enter keep  ·  esc clear", app.help_query)
    } else if !app.help_query.is_empty() {
        format!(
            "  /{}  ·  {}/{}  ·  y copy  ·  esc clears  ·  ? closes",
            app.help_query.trim(),
            offset + 1,
            total
        )
    } else if max_offset == 0 {
        "  / search  ·  y copy  ·  ? or esc closes".to_owned()
    } else {
        format!(
            "  j/k scroll  ·  {}/{}  ·  / search  ·  y copy  ·  ? or esc closes",
            offset + 1,
            total
        )
    };
    let footer_area = Rect {
        x: inner.x + 1,
        y: inner.y + inner.height.saturating_sub(1),
        width: inner.width.saturating_sub(2),
        height: 1,
    };
    if let Some(byte) = scroll.find("/ search") {
        let x = footer_area.x + scroll[..byte].width() as u16;
        let width = "/ search".width() as u16;
        app.mouse_hits.push((
            Rect {
                x,
                y: footer_area.y,
                width: width.min((footer_area.x + footer_area.width).saturating_sub(x)),
                height: 1,
            },
            crate::app::MouseAction::StartOverlaySearch,
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(scroll, theme.dim))),
        footer_area,
    );
}

/// The centred panel: wide enough for `key` plus a sentence, small enough to
/// leave the place underneath visible at the edges.
pub fn box_area(area: Rect) -> Rect {
    let width = area.width.saturating_sub(8).min(76);
    let height = area.height.saturating_sub(2);
    Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    }
}

fn visible_rows(screen: u16) -> usize {
    let inner = box_area(Rect {
        height: screen,
        ..Rect::default()
    })
    .height
    .saturating_sub(2);
    // The last inner row is the scroll hint, so the key list gets one fewer.
    inner.saturating_sub(1) as usize
}

/// How many rows the reference needs, without building a themed copy of it.
pub fn body_height(app: &App) -> usize {
    let sections = filtered_sections(app);
    if sections.is_empty() {
        return 1;
    }
    let rows: usize = sections
        .iter()
        .map(|(_, bindings)| bindings.len() + 1)
        .sum();
    // One blank line between sections, one fewer than there are sections.
    rows + sections.len().saturating_sub(1)
}

/// Clamp a scroll offset to what is actually scrollable, so `G` at the bottom
/// of a short list is a no-op instead of a blank panel.
pub fn max_offset(app: &App, screen: u16) -> usize {
    body_height(app).saturating_sub(visible_rows(screen))
}
