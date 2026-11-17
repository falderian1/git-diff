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
    row("1 – 5", "changes · history · branches · stash · merge"),
    row("?, F2", "this help"),
    row("F1", "settings (saved as you change them)"),
    row("F3", "job log"),
    row("q", "quit (waits for a running write)"),
    row("Ctrl+C", "quit now"),
    row("Esc", "back one level"),
    row(
        "mouse",
        "wheel scrolls · click picks a row · click again opens",
    ),
];

const CHANGES: &[Binding] = &[
    row("j / k", "move (arrows too)"),
    row("gg / ge", "first / last  (G works too)"),
    row("z", "zoom this pane; z again to go back"),
    row("Ctrl+F/B", "a page down / up"),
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
    row("c / a", "commit / amend"),
    row("t", "tree or flat list"),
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
    row("> / <", "scroll sideways  (l / → too)"),
    row("H / L", "half a screen sideways"),
    row("0", "back to the first column"),
    row("/", "search  (enter finds, esc closes)"),
    row("e", "open in $EDITOR at this line"),
    row("Space", "stage or unstage the block"),
    row("v", "select lines (Space stages, d discards)"),
    row("Esc", "back to the list"),
];

const HISTORY: &[Binding] = &[
    row("j / k", "move (pages load as you scroll)"),
    row("Shift+J/K", "half a page down / up"),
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

const INSPECTOR: &[Binding] = &[
    row("j / k", "changed file"),
    row("Shift+J/K", "half a page down / up"),
    row("Ctrl+F/B", "a page down / up"),
    row("w", "commit patch ⇄ commit vs worktree"),
    row("| / /", "layout · search inside the patch"),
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
    row("R / d", "rename / delete"),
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
];

const MERGE: &[Binding] = &[
    row("j / k", "conflict block (g / G ends)"),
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
        Place::Branches => out.push(("branches, remotes, tags", BRANCHES)),
        Place::Stash => out.push(("stash", STASH)),
        Place::Merge => out.push(("conflict resolver", MERGE)),
    }
    out.push(("everywhere", GLOBAL));
    out
}

/// One sentence about the worktree structure in use, so `?` can explain the
/// extra panes without a second settings screen.
fn structure_note(app: &App) -> &'static str {
    match app.config.structure {
        crate::cli::WorktreeStructure::Classic => {
            "file layout: classic — one list beside the patch"
        }
        crate::cli::WorktreeStructure::SectionRail => {
            "file layout: rail — j/k picks a bucket; Tab cycles rail, files, patch"
        }
        crate::cli::WorktreeStructure::HorizontalBand => {
            "file layout: band — h/l scrolls the chips; j/k moves the file"
        }
        crate::cli::WorktreeStructure::StackedWorkbench => {
            "file layout: stacked — unstaged above, staged below, one cursor"
        }
    }
}

/// One sentence about the chrome in use, so `?` names the footer being drawn.
fn chrome_note(app: &App) -> &'static str {
    match app.config.chrome {
        crate::cli::Chrome::Ledger => "chrome: ledger — repo and every place in the footer",
        crate::cli::Chrome::Breadcrumb => {
            "chrome: breadcrumb — repo / branch / place, then switcher"
        }
        crate::cli::Chrome::SignalDeck => "chrome: signal deck — five pressed place keys",
    }
}

/// Build the lines once, so scrolling and drawing agree on what a row is.
fn lines(app: &App, theme: &Theme) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();
    if app.place == Place::Changes {
        out.push(Line::from(Span::styled(structure_note(app), theme.dim)));
        out.push(Line::from(Span::styled(chrome_note(app), theme.dim)));
        out.push(Line::default());
    }
    for (index, (title, bindings)) in sections(app).into_iter().enumerate() {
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

pub fn draw(frame: &mut Frame, app: &App, area: Rect, offset: usize) {
    let theme = &app.theme;
    // A margin keeps the list from touching the window edge, where terminals
    // that draw a border of their own would eat the first column.
    let box_area = box_area(area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.dim)
        .title(Span::styled(" keys  ·  esc closes ", theme.path));
    let inner = block.inner(box_area);
    frame.render_widget(block, box_area);

    let body = lines(app, theme);
    let visible = inner.height as usize;
    let max_offset = body.len().saturating_sub(visible);
    let offset = offset.min(max_offset);
    let chunk: Vec<Line> = body
        .into_iter()
        .skip(offset)
        .take(visible.saturating_sub(1))
        .collect();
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
    let scroll = if max_offset == 0 {
        "  ?  or  esc  closes".to_owned()
    } else {
        format!(
            "  j/k scroll  ·  {}/{}  ·  ? or esc closes",
            offset + 1,
            max_offset + 1
        )
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(scroll, theme.dim))),
        Rect {
            x: inner.x + 1,
            y: inner.y + inner.height.saturating_sub(1),
            width: inner.width.saturating_sub(2),
            height: 1,
        },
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

/// How many rows the reference needs, without building a themed copy of it.
pub fn body_height(app: &App) -> usize {
    let sections = sections(app);
    let rows: usize = sections
        .iter()
        .map(|(_, bindings)| bindings.len() + 1)
        .sum();
    // One blank line between sections, one fewer than there are sections. The
    // structure and chrome notes add themselves and a blank line on the changes
    // screen.
    rows + sections.len().saturating_sub(1) + if app.place == Place::Changes { 3 } else { 0 }
}

/// Clamp a scroll offset to what is actually scrollable, so `G` at the bottom
/// of a short list is a no-op instead of a blank panel.
pub fn max_offset(app: &App, screen: u16) -> usize {
    let visible = box_area(Rect {
        height: screen,
        ..Rect::default()
    })
    .height
    .saturating_sub(2)
    .saturating_sub(1) as usize;
    body_height(app).saturating_sub(visible)
}
