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

use clap::ValueEnum;
use ratatui::style::{Color, Modifier, Style};
use serde::{Deserialize, Serialize};

use crate::cli::ColorMode;
use crate::syntax::Rgb;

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

/// The two colour schemes. VS Code's Dark+ is the default because the diff
/// tints were sampled from it; `Light` is for a light terminal, where the dark
/// washes would be unreadable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Palette {
    #[default]
    Dark,
    Light,
}

impl Palette {
    pub fn name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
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
    /// Diff-row tints, modeled on the VS Code diff editor: a dark wash over the
    /// whole row, a stronger wash on the words that changed, and a solid strip
    /// in the gutter for every changed line.
    pub add_bg: Style,
    pub del_bg: Style,
    pub add_word: Style,
    pub del_word: Style,
    pub bar_add: Style,
    pub bar_del: Style,
    pub gutter: Style,
    /// The line the cursor sits on: a bar in the margin, bright numbers, and a
    /// faint wash on rows that carry no diff tint of their own.
    pub cursor_bar: Style,
    pub cursor: Style,
    /// The gutter of the cursor line, filled: on a red or green row the only
    /// thing that still reads at a glance is a solid block, so the numbers get
    /// the accent as a background instead of just a brighter foreground.
    pub cursor_gutter: Style,
    pub cursor_row: Style,
    /// The title strip of the pane that owns the keys: the same accent the
    /// cursor bar uses, so "where am I" has one colour everywhere.
    pub title: Style,
    /// An opaque panel background, so a popup hides what is behind it instead
    /// of letting the list below show through the gaps.
    pub panel: Style,
}

impl Theme {
    /// Map a syntax colour onto what this terminal can actually show.
    ///
    /// Syntect always reports 24-bit colours; a `Mono` terminal must get none
    /// (so the line keeps its diff colour), and indexed terminals get the
    /// nearest cell they have rather than an escape sequence they would ignore.
    pub fn syntax(&self, rgb: Rgb) -> Option<Color> {
        match self.depth {
            ColorDepth::Mono => None,
            ColorDepth::TrueColor => Some(Color::Rgb(rgb.r, rgb.g, rgb.b)),
            ColorDepth::Ansi256 => Some(Color::Indexed(
                16 + 36 * cube(rgb.r) + 6 * cube(rgb.g) + cube(rgb.b),
            )),
            ColorDepth::Ansi16 => Some(nearest_ansi16(rgb)),
        }
    }

    pub fn new(depth: ColorDepth) -> Self {
        Self::with_palette(depth, Palette::Dark)
    }

    /// The same theme in either scheme. `Light` is the dark one re-pointed at
    /// the VS Code Light+ hues and light diff washes, so every style keeps its
    /// meaning and only the colours move.
    pub fn with_palette(depth: ColorDepth, palette: Palette) -> Self {
        let mut theme = Self::build(depth);
        if palette == Palette::Light {
            theme.lighten();
        }
        theme
    }

    fn lighten(&mut self) {
        let light = |tr: Color, ansi256: Color, ansi16: Color| match self.depth {
            ColorDepth::Mono => Color::Reset,
            ColorDepth::Ansi16 => ansi16,
            ColorDepth::Ansi256 => ansi256,
            ColorDepth::TrueColor => tr,
        };
        self.added = Style::default().fg(light(
            Color::Rgb(0x1a, 0x7f, 0x37),
            Color::Indexed(28),
            Color::Green,
        ));
        self.modified = Style::default().fg(light(
            Color::Rgb(0x9a, 0x67, 0x00),
            Color::Indexed(94),
            Color::Yellow,
        ));
        self.deleted = Style::default().fg(light(
            Color::Rgb(0xcf, 0x22, 0x2e),
            Color::Indexed(160),
            Color::Red,
        ));
        self.renamed = Style::default().fg(light(
            Color::Rgb(0x05, 0x50, 0xae),
            Color::Indexed(25),
            Color::Blue,
        ));
        self.untracked = Style::default().fg(light(
            Color::Rgb(0x57, 0x60, 0x6a),
            Color::Indexed(242),
            Color::DarkGray,
        ));
        self.conflict = Style::default().fg(light(
            Color::Rgb(0x82, 0x50, 0xdf),
            Color::Indexed(98),
            Color::Magenta,
        ));
        self.branch = Style::default()
            .fg(light(
                Color::Rgb(0x05, 0x50, 0xae),
                Color::Indexed(25),
                Color::Cyan,
            ))
            .add_modifier(Modifier::BOLD);
        self.ahead = self.added;
        self.behind = self.deleted;
        self.bar_add = self.added;
        self.bar_del = self.deleted;
        if self.depth != ColorDepth::Mono {
            self.dim = Style::default().fg(light(
                Color::Rgb(0x6e, 0x77, 0x81),
                Color::Indexed(245),
                Color::DarkGray,
            ));
        }
        self.selected = match self.depth {
            ColorDepth::Mono => Style::default().add_modifier(Modifier::REVERSED),
            ColorDepth::Ansi16 => Style::default()
                .bg(Color::Gray)
                .add_modifier(Modifier::BOLD),
            ColorDepth::Ansi256 => Style::default()
                .bg(Color::Indexed(195))
                .add_modifier(Modifier::BOLD),
            ColorDepth::TrueColor => Style::default()
                .bg(Color::Rgb(0xdd, 0xf4, 0xff))
                .add_modifier(Modifier::BOLD),
        };
        let tint = |tr: Color, ansi256: Color| match self.depth {
            ColorDepth::Mono | ColorDepth::Ansi16 => Style::default(),
            ColorDepth::Ansi256 => Style::default().bg(ansi256),
            ColorDepth::TrueColor => Style::default().bg(tr),
        };
        let emphasis = |tr: Color, ansi256: Color| match self.depth {
            ColorDepth::Mono | ColorDepth::Ansi16 => Style::default()
                .add_modifier(Modifier::UNDERLINED)
                .add_modifier(Modifier::BOLD),
            ColorDepth::Ansi256 => Style::default().bg(ansi256),
            ColorDepth::TrueColor => Style::default().bg(tr),
        };
        self.add_bg = tint(Color::Rgb(0xda, 0xfb, 0xe1), Color::Indexed(194));
        self.del_bg = tint(Color::Rgb(0xff, 0xeb, 0xe9), Color::Indexed(224));
        self.add_word = emphasis(Color::Rgb(0xac, 0xee, 0xbb), Color::Indexed(157));
        self.del_word = emphasis(Color::Rgb(0xff, 0xce, 0xcb), Color::Indexed(210));
        self.gutter = Style::default().fg(light(
            Color::Rgb(0x6e, 0x77, 0x81),
            Color::Indexed(245),
            Color::Gray,
        ));
        self.cursor_bar = Style::default()
            .fg(light(
                Color::Rgb(0x09, 0x69, 0xda),
                Color::Indexed(33),
                Color::Blue,
            ))
            .add_modifier(Modifier::BOLD);
        self.title = self.cursor_bar;
        self.cursor = Style::default()
            .fg(light(
                Color::Rgb(0x1f, 0x23, 0x28),
                Color::Indexed(234),
                Color::Black,
            ))
            .add_modifier(Modifier::BOLD);
        self.cursor_gutter = match self.depth {
            ColorDepth::TrueColor => Style::default()
                .fg(Color::Rgb(0xff, 0xff, 0xff))
                .bg(Color::Rgb(0x09, 0x69, 0xda))
                .add_modifier(Modifier::BOLD),
            ColorDepth::Ansi256 => Style::default()
                .fg(Color::Indexed(255))
                .bg(Color::Indexed(33))
                .add_modifier(Modifier::BOLD),
            ColorDepth::Ansi16 | ColorDepth::Mono => {
                Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
            }
        };
        self.panel = match self.depth {
            ColorDepth::Mono => Style::default(),
            ColorDepth::Ansi16 => Style::default().bg(Color::White),
            ColorDepth::Ansi256 => Style::default().bg(Color::Indexed(254)),
            ColorDepth::TrueColor => Style::default().bg(Color::Rgb(0xf6, 0xf8, 0xfa)),
        };
        self.cursor_row = match self.depth {
            ColorDepth::TrueColor => Style::default().bg(Color::Rgb(0xf0, 0xf3, 0xf6)),
            ColorDepth::Ansi256 => Style::default().bg(Color::Indexed(253)),
            ColorDepth::Ansi16 | ColorDepth::Mono => Style::default(),
        };
    }

    fn build(depth: ColorDepth) -> Self {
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

        // Row tints only exist where the terminal can mix a background without
        // drowning the text. A 16-colour palette has no dark green or dark red
        // background, so those depths keep the `+`/`-` signs and the coloured
        // gutter strip and mark changed words with underline instead of a wash.
        let tint = |tr: Color, ansi256: Color, fallback: Style| match depth {
            ColorDepth::Mono | ColorDepth::Ansi16 => fallback,
            ColorDepth::Ansi256 => Style::default().bg(ansi256),
            ColorDepth::TrueColor => Style::default().bg(tr),
        };
        let emphasis = |tr: Color, ansi256: Color| match depth {
            ColorDepth::Mono | ColorDepth::Ansi16 => Style::default()
                .add_modifier(Modifier::UNDERLINED)
                .add_modifier(Modifier::BOLD),
            ColorDepth::Ansi256 => Style::default().bg(ansi256),
            ColorDepth::TrueColor => Style::default().bg(tr),
        };

        // In `Mono` every semantic colour collapses to Reset, so states must
        // stay distinguishable by text alone; keep styles distinct anyway for
        // the `DIM`/`BOLD` carriers.
        let plain = Style::default();
        let bold = Style::default().add_modifier(Modifier::BOLD);

        // A 16-colour terminal has no near-black to blend with, and `Mono` has
        // no background at all: there the popup is opaque by being cleared.
        fn panel(depth: ColorDepth) -> Style {
            match depth {
                ColorDepth::Mono => Style::default(),
                ColorDepth::Ansi16 => Style::default().bg(Color::Black),
                ColorDepth::Ansi256 => Style::default().bg(Color::Indexed(236)),
                ColorDepth::TrueColor => Style::default().bg(Color::Rgb(0x25, 0x25, 0x26)),
            }
        }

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
            // The four VS Code blends, sampled from the reference screenshot
            // and equal to `inserted/removedLineBackground` (#9BB95533 /
            // #FF000033) and `inserted/removedTextBackground` (#9BB9554D /
            // #FF00004D) composited over the editor background #1E1E1E.
            add_bg: tint(
                Color::Rgb(0x37, 0x3d, 0x29),
                Color::Indexed(22),
                Style::default(),
            ),
            del_bg: tint(
                Color::Rgb(0x4b, 0x18, 0x18),
                Color::Indexed(52),
                Style::default(),
            ),
            add_word: emphasis(Color::Rgb(0x55, 0x62, 0x36), Color::Indexed(28)),
            del_word: emphasis(Color::Rgb(0x81, 0x11, 0x11), Color::Indexed(88)),
            bar_add: Style::default().fg(added),
            bar_del: Style::default().fg(deleted),
            panel: panel(depth),
            gutter: Style::default().fg(pick(
                Color::Rgb(0x8b, 0x93, 0x9e),
                Color::Indexed(246),
                Color::Gray,
            )),
            // The accent bar is the one thing that must survive every wash, so
            // it gets the editor's blue rather than another shade of red.
            cursor_bar: Style::default()
                .fg(pick(
                    Color::Rgb(0x37, 0x94, 0xff),
                    Color::Indexed(75),
                    Color::Gray,
                ))
                .add_modifier(Modifier::BOLD),
            cursor: Style::default()
                .fg(pick(
                    Color::Rgb(0xf0, 0xf0, 0xf0),
                    Color::Indexed(255),
                    Color::White,
                ))
                .add_modifier(Modifier::BOLD),
            title: Style::default()
                .fg(pick(
                    Color::Rgb(0x37, 0x94, 0xff),
                    Color::Indexed(75),
                    Color::Gray,
                ))
                .add_modifier(Modifier::BOLD),
            cursor_gutter: match depth {
                ColorDepth::TrueColor => Style::default()
                    .fg(Color::Rgb(0x10, 0x14, 0x18))
                    .bg(Color::Rgb(0x37, 0x94, 0xff))
                    .add_modifier(Modifier::BOLD),
                ColorDepth::Ansi256 => Style::default()
                    .fg(Color::Indexed(232))
                    .bg(Color::Indexed(75))
                    .add_modifier(Modifier::BOLD),
                // Two colours are not enough for a filled chip that stays
                // readable, so the sixteen-colour and mono terminals invert the
                // cell instead.
                ColorDepth::Ansi16 | ColorDepth::Mono => {
                    Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
                }
            },
            cursor_row: match depth {
                ColorDepth::TrueColor => Style::default().bg(Color::Rgb(0x2a, 0x2d, 0x2e)),
                ColorDepth::Ansi256 => Style::default().bg(Color::Indexed(237)),
                ColorDepth::Ansi16 | ColorDepth::Mono => Style::default(),
            },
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

/// The 6×6×6 colour cube of the 256-colour palette.
fn cube(value: u8) -> u8 {
    match value {
        0..=47 => 0,
        48..=114 => 1,
        _ => (value - 35) / 40,
    }
}

/// xterm's 16 base colours, so a 16-colour terminal still gets readable
/// syntax colours instead of a stray truecolor sequence.
fn nearest_ansi16(rgb: Rgb) -> Color {
    const PALETTE: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (128, 0, 0),
        (0, 128, 0),
        (128, 128, 0),
        (0, 0, 128),
        (128, 0, 128),
        (0, 128, 128),
        (192, 192, 192),
        (128, 128, 128),
        (255, 0, 0),
        (0, 255, 0),
        (255, 255, 0),
        (0, 0, 255),
        (255, 0, 255),
        (0, 255, 255),
        (255, 255, 255),
    ];
    let mut best = 0;
    let mut best_distance = u32::MAX;
    for (index, (r, g, b)) in PALETTE.iter().enumerate() {
        let distance = (i32::from(rgb.r) - i32::from(*r)).pow(2)
            + (i32::from(rgb.g) - i32::from(*g)).pow(2)
            + (i32::from(rgb.b) - i32::from(*b)).pow(2);
        if (distance as u32) < best_distance {
            best_distance = distance as u32;
            best = index;
        }
    }
    Color::Indexed(best as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntax_colours_follow_the_terminal_depth() {
        let rgb = Rgb {
            r: 0x73,
            g: 0xc9,
            b: 0x91,
        };
        assert!(Theme::new(ColorDepth::Mono).syntax(rgb).is_none());
        assert_eq!(
            Theme::new(ColorDepth::TrueColor).syntax(rgb),
            Some(Color::Rgb(0x73, 0xc9, 0x91))
        );
        assert!(matches!(
            Theme::new(ColorDepth::Ansi256).syntax(rgb),
            Some(Color::Indexed(index)) if index >= 16
        ));
        if let Some(Color::Indexed(index)) = Theme::new(ColorDepth::Ansi16).syntax(rgb) {
            assert!(index < 16);
        } else {
            panic!("a 16-colour terminal should get one of the 16");
        }
    }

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
