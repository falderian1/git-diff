//! Colour capability detection and the semantic palette.
//!
//! Rules follow the wider CLI ecosystem so `git-diff` behaves like the tools it
//! sits next to:
//!
//! * `NO_COLOR` set to anything non-empty wins over everything except an
//!   explicit `--color always` (https://no-color.org).
//! * `COLORTERM=truecolor|24bit` means 24-bit.
//! * `TERM` containing `256color` means 256 colours.
//! * Otherwise assume the ANSI 16 palette.
//!
//! Colours are picked by *meaning*, not by hue, and every Meaning resolves at
//! all four depths, so a 16-colour terminal still gets a legible screen.

use ratatui::style::{Color, Modifier, Style};

use crate::cli::ColorMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorDepth {
    Mono,
    Ansi16,
    Ansi256,
    TrueColor,
}

/// Detect the depth to render at, honouring `--color`.
pub fn detect(mode: ColorMode) -> ColorDepth {
    match mode {
        ColorMode::Never => ColorDepth::Mono,
        ColorMode::Always => best_available(),
        ColorMode::Auto => {
            if std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty()) {
                ColorDepth::Mono
            } else {
                best_available()
            }
        }
    }
}

fn best_available() -> ColorDepth {
    // Let-chains (Rust 1.88, edition 2024) keep this flat instead of nesting a
    // second `if` inside an `if let`.
    if let Some(colorterm) = std::env::var_os("COLORTERM")
        && let Some(colorterm) = colorterm.to_str()
    {
        let colorterm = colorterm.to_ascii_lowercase();
        if colorterm.contains("truecolor") || colorterm.contains("24bit") {
            return ColorDepth::TrueColor;
        }
    }
    if let Some(term) = std::env::var_os("TERM")
        && let Some(term) = term.to_str()
        && term.contains("256color")
    {
        return ColorDepth::Ansi256;
    }
    ColorDepth::Ansi16
}

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub depth: ColorDepth,
    pub branch: Style,
    pub ahead: Style,
    pub behind: Style,
    pub added: Style,
    pub modified: Style,
    pub deleted: Style,
    pub renamed: Style,
    pub untracked: Style,
    pub conflict: Style,
    pub dim: Style,
    pub selected: Style,
    pub group: Style,
    pub path: Style,
}

impl Theme {
    pub fn new(depth: ColorDepth) -> Self {
        let pick = |tr: Color, ansi256: Color, ansi16: Color| match depth {
            ColorDepth::Mono => Color::Reset,
            ColorDepth::Ansi16 => ansi16,
            ColorDepth::Ansi256 => ansi256,
            ColorDepth::TrueColor => tr,
        };

        // VS Code "Git Decoration" hues, softened for a dark terminal.
        let added = pick(
            Color::Rgb(0x73, 0xc9, 0x91),
            Color::Indexed(114),
            Color::Green,
        );
        let modified = pick(
            Color::Rgb(0xe2, 0xc0, 0x8d),
            Color::Indexed(180),
            Color::Yellow,
        );
        let deleted = pick(
            Color::Rgb(0xf2, 0x7d, 0x7d),
            Color::Indexed(203),
            Color::Red,
        );
        let renamed = pick(
            Color::Rgb(0x8f, 0xb8, 0xe8),
            Color::Indexed(111),
            Color::Blue,
        );
        let untracked = pick(
            Color::Rgb(0x9d, 0xa7, 0xb2),
            Color::Indexed(245),
            Color::Gray,
        );
        let conflict = pick(
            Color::Rgb(0xd7, 0x9b, 0xff),
            Color::Indexed(183),
            Color::Magenta,
        );
        let branch = pick(
            Color::Rgb(0x7f, 0xc8, 0xff),
            Color::Indexed(117),
            Color::Cyan,
        );

        let dim = if depth == ColorDepth::Mono {
            Style::default().add_modifier(Modifier::DIM)
        } else {
            Style::default().fg(pick(
                Color::Rgb(0x6b, 0x72, 0x80),
                Color::Indexed(244),
                Color::DarkGray,
            ))
        };

        let selected = if depth == ColorDepth::Mono {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default()
                .bg(pick(
                    Color::Rgb(0x2d, 0x33, 0x3f),
                    Color::Indexed(237),
                    Color::DarkGray,
                ))
                .add_modifier(Modifier::BOLD)
        };

        // In `Mono` every semantic colour collapses to Reset, so states must
        // stay distinguishable by text alone; keep styles distinct anyway for
        // the `DIM`/`BOLD` carriers.
        let plain = Style::default();
        let bold = Style::default().add_modifier(Modifier::BOLD);

        Self {
            depth,
            branch: Style::default().fg(branch).add_modifier(Modifier::BOLD),
            ahead: Style::default().fg(added),
            behind: Style::default().fg(deleted),
            added: Style::default().fg(added),
            modified: Style::default().fg(modified),
            deleted: Style::default().fg(deleted),
            renamed: Style::default().fg(renamed),
            untracked: Style::default().fg(untracked),
            conflict: Style::default().fg(conflict),
            dim,
            selected,
            group: bold,
            path: plain,
        }
    }

    /// Style for a porcelain-v2 `X`/`Y` status letter.
    pub fn for_status(&self, status: char) -> Style {
        match status {
            'A' | '?' => self.added,
            'M' | 'T' => self.modified,
            'D' => self.deleted,
            'R' | 'C' => self.renamed,
            'U' => self.conflict,
            '!' => self.dim,
            _ => self.dim,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forced_modes_are_authoritative() {
        assert_eq!(detect(ColorMode::Never), ColorDepth::Mono);
        // `Always` must ignore NO_COLOR; it may still resolve to Ansi16 on a
        // dumb TERM, which is fine — the point is that it never returns Mono.
        assert_ne!(detect(ColorMode::Always), ColorDepth::Mono);
    }

    #[test]
    fn mono_theme_has_no_colour() {
        let theme = Theme::new(ColorDepth::Mono);
        assert_eq!(theme.added, Style::default().fg(Color::Reset));
        assert_eq!(
            theme.selected,
            Style::default().add_modifier(Modifier::REVERSED)
        );
    }
}
