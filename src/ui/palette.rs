//! The command palette: type a name, run the action its key would have run.
//!
//! Commands are stored as key tokens rather than callbacks so the palette
//! cannot drift from the key map — the same handler that draws the underline
//! in `?` is the one that ends up running. A command may prefix itself with a
//! place digit when its key only exists in one place.

use ratatui::layout::Rect;
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::{
    Frame,
    text::{Line, Span},
};

use crate::app::App;

pub struct Command {
    /// What the command is called in the palette.
    pub label: &'static str,
    /// The key that would have been pressed, shown on the right.
    pub shown: &'static str,
    /// Tokens handed to `key_from_token`, in order.
    pub keys: &'static [&'static str],
}

/// Flat, ordered by what a person looks for first. Kept short on purpose: a
/// palette that lists every key is just the help overlay with extra steps.
pub const COMMANDS: &[Command] = &[
    Command {
        label: "go to changes",
        shown: "1",
        keys: &["1"],
    },
    Command {
        label: "go to history",
        shown: "2",
        keys: &["2"],
    },
    Command {
        label: "go to branches, remotes and tags",
        shown: "3",
        keys: &["3"],
    },
    Command {
        label: "go to stash",
        shown: "4",
        keys: &["4"],
    },
    Command {
        label: "go to merge",
        shown: "5",
        keys: &["5"],
    },
    Command {
        label: "go to graph",
        shown: "6",
        keys: &["6"],
    },
    Command {
        label: "switch repository",
        shown: "ctrl+o",
        keys: &["ctrl-o"],
    },
    Command {
        label: "commit",
        shown: "c",
        keys: &["1", "c"],
    },
    Command {
        label: "refresh",
        shown: "r",
        keys: &["r"],
    },
    Command {
        label: "filter files by path",
        shown: "/",
        keys: &["1", "/"],
    },
    Command {
        label: "filter history by selected commit author",
        shown: "A",
        keys: &["2", "shift-a"],
    },
    Command {
        label: "fetch",
        shown: "3 f",
        keys: &["3", "f"],
    },
    Command {
        label: "push",
        shown: "3 p",
        keys: &["3", "p"],
    },
    Command {
        label: "undo last discard",
        shown: "u",
        keys: &["1", "u"],
    },
    Command {
        label: "undo last commit",
        shown: "ctrl-z",
        keys: &["ctrl-z"],
    },
    Command {
        label: "redo last undo",
        shown: "ctrl-y",
        keys: &["1", "ctrl-y"],
    },
    Command {
        label: "history of selected file",
        shown: "L",
        keys: &["1", "shift-l"],
    },
    Command {
        label: "copy selected stash patch",
        shown: "4 P",
        keys: &["4", "shift-p"],
    },
    Command {
        label: "compare selected ref with HEAD",
        shown: "3 C",
        keys: &["3", "shift-c"],
    },
    Command {
        label: "stash with message",
        shown: "4 m",
        keys: &["4", "m"],
    },
    Command {
        label: "new branch from stash",
        shown: "4 b",
        keys: &["4", "b"],
    },
    Command {
        label: "blame file",
        shown: "B",
        keys: &["1", "shift-b"],
    },
    Command {
        label: "ignore path",
        shown: "i",
        keys: &["1", "i"],
    },
    Command {
        label: "hide file from status",
        shown: "H",
        keys: &["1", "shift-h"],
    },
    Command {
        label: "zoom pane",
        shown: "z",
        keys: &["z"],
    },
    Command {
        label: "job log",
        shown: "F3",
        keys: &["f3"],
    },
    Command {
        label: "settings",
        shown: "F1",
        keys: &["f1"],
    },
    Command {
        label: "key reference",
        shown: "?",
        keys: &["?"],
    },
];

/// Case-insensitive substring, then subsequence: `gch` finds `go to changes`
/// the way a fuzzy finder does, while a plain word still matches directly.
pub fn matches(query: &str, command: &Command) -> bool {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    let haystack = format!("{} {}", command.label, command.shown).to_lowercase();
    if haystack.contains(&needle) {
        return true;
    }
    let mut chars = haystack.chars();
    needle
        .chars()
        .all(|wanted| chars.any(|have| have == wanted))
}

pub fn draw(frame: &mut Frame, app: &mut App, query: &str, selected: usize, area: Rect) {
    let theme = app.theme;
    let width = area.width.saturating_sub(6).min(68);
    let height = area.height.saturating_sub(6).min(18);
    let panel = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, panel);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.dim)
        .style(theme.panel)
        .title(Span::styled(" command  ·  esc closes ", theme.path));
    let inner = block.inner(panel);
    frame.render_widget(block, panel);
    app.mouse_hits.push((
        Rect { height: 1, ..panel },
        crate::app::MouseAction::CloseOverlay,
    ));

    let found: Vec<&Command> = COMMANDS
        .iter()
        .filter(|command| matches(query, command))
        .collect();
    let shown = inner.height.saturating_sub(2) as usize;
    let start = selected.saturating_sub(shown.saturating_sub(1));
    let mut lines = Vec::with_capacity(shown + 1);
    lines.push(Line::from(vec![
        Span::styled("> ", theme.selected),
        Span::styled(query.to_owned(), theme.title),
        Span::styled("_", theme.dim),
    ]));
    for (offset, command) in found.iter().skip(start).take(shown).enumerate() {
        let index = start + offset;
        let style = if index == selected {
            theme.selected
        } else {
            theme.dim
        };
        let label = format!("  {:<44}", truncate(command.label, 42));
        lines.push(Line::from(vec![
            Span::styled(label, style),
            Span::styled(command.shown.to_owned(), theme.path),
        ]));
        app.mouse_hits.push((
            Rect {
                x: inner.x,
                y: inner.y + 1 + offset as u16,
                width: inner.width,
                height: 1,
            },
            crate::app::MouseAction::OverlayRow(index),
        ));
    }
    let list_area = Rect {
        height: inner.height.saturating_sub(1),
        ..inner
    };
    frame.render_widget(Paragraph::new(lines).style(theme.panel), list_area);

    let footer = format!(
        "  ↑↓ select  ·  enter run  ·  {}/{}",
        found.len().min(selected + 1),
        found.len()
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(footer, theme.dim))).style(theme.panel),
        Rect {
            x: inner.x,
            y: inner.y + inner.height.saturating_sub(1),
            width: inner.width,
            height: 1,
        },
    );
}

fn truncate(text: &str, limit: usize) -> &str {
    match text.char_indices().nth(limit) {
        Some((at, _)) => &text[..at],
        None => text,
    }
}

/// Count the commands a query leaves, so the app can clamp the cursor.
pub fn count(query: &str) -> usize {
    COMMANDS
        .iter()
        .filter(|command| matches(query, command))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subsequence_finds_a_command() {
        assert!(matches("gch", &COMMANDS[0]));
        let commit = COMMANDS
            .iter()
            .find(|command| command.label == "commit")
            .expect("commit command");
        assert!(matches("COMMIT", commit));
        let graph = COMMANDS
            .iter()
            .find(|command| command.label == "go to graph")
            .expect("graph place command");
        assert_eq!(graph.keys, &["6"]);
    }

    #[test]
    fn a_typo_matches_nothing() {
        assert_eq!(count("zzzqqq"), 0);
    }
}
