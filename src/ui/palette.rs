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
    Command {
        label: "stage or unstage selected file",
        shown: "Space",
        keys: &["1", "space"],
    },
    Command {
        label: "stage the whole section",
        shown: "S",
        keys: &["1", "shift-s"],
    },
    Command {
        label: "discard the whole section",
        shown: "X",
        keys: &["1", "shift-x"],
    },
    Command {
        label: "amend the last commit",
        shown: "a",
        keys: &["1", "a"],
    },
    Command {
        label: "show files hidden from status",
        shown: "F4",
        keys: &["f4"],
    },
    Command {
        label: "blame the selected file",
        shown: "B",
        keys: &["1", "b"],
    },
    Command {
        label: "hide file from status",
        shown: "H",
        keys: &["1", "shift-h"],
    },
    Command {
        label: "history: branch at this commit",
        shown: "b",
        keys: &["2", "b"],
    },
    Command {
        label: "history: tag at this commit",
        shown: "t",
        keys: &["2", "t"],
    },
    Command {
        label: "history: cherry-pick this commit",
        shown: "c",
        keys: &["2", "c"],
    },
    Command {
        label: "history: revert this commit",
        shown: "v",
        keys: &["2", "v"],
    },
    Command {
        label: "history: reset to this commit",
        shown: "x",
        keys: &["2", "x"],
    },
    Command {
        label: "history: check out this commit",
        shown: "o",
        keys: &["2", "o"],
    },
    Command {
        label: "history: copy the commit id",
        shown: "y",
        keys: &["2", "y"],
    },
    Command {
        label: "history: filter by message",
        shown: "/",
        keys: &["2", "slash"],
    },
    Command {
        label: "history: filter by author",
        shown: "a",
        keys: &["2", "a"],
    },
    Command {
        label: "history: filter by path",
        shown: "p",
        keys: &["2", "p"],
    },
    Command {
        label: "branches: check out the selected ref",
        shown: "Enter",
        keys: &["3", "enter"],
    },
    Command {
        label: "branches: create a new ref",
        shown: "n",
        keys: &["3", "n"],
    },
    Command {
        label: "branches: merge into current branch",
        shown: "m",
        keys: &["3", "m"],
    },
    Command {
        label: "branches: rebase into current branch",
        shown: "b",
        keys: &["3", "b"],
    },
    Command {
        label: "branches: fetch",
        shown: "f",
        keys: &["3", "f"],
    },
    Command {
        label: "branches: pull",
        shown: "l",
        keys: &["3", "l"],
    },
    Command {
        label: "branches: push",
        shown: "p",
        keys: &["3", "p"],
    },
    Command {
        label: "stash: stash changes",
        shown: "s",
        keys: &["4", "s"],
    },
    Command {
        label: "stash: apply selected stash",
        shown: "a",
        keys: &["4", "a"],
    },
    Command {
        label: "stash: pop selected stash",
        shown: "p",
        keys: &["4", "p"],
    },
    Command {
        label: "stash: drop selected stash",
        shown: "d",
        keys: &["4", "d"],
    },
    Command {
        label: "merge: continue the operation",
        shown: "c",
        keys: &["5", "c"],
    },
    Command {
        label: "merge: abort the operation",
        shown: "a",
        keys: &["5", "a"],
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

    #[test]
    fn every_command_replays_known_keys() {
        for command in COMMANDS {
            for token in command.keys {
                assert!(
                    crate::term::input::key_from_token(token).is_some(),
                    "{}: {token} is not a key token",
                    command.label
                );
            }
        }
        assert!(COMMANDS.len() >= 45);
    }
}
