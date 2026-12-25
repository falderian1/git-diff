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
use crate::syntax::{Rgb, SyntaxPalette};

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

/// A colour-theme family. Every family has a dark and a light variant, except
/// `Terminal`, which follows the terminal's own 16-colour scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum ThemeFamily {
    Vscode,
    #[serde(alias = "kanso")]
    Kanagawa,
    #[serde(alias = "kaoling")]
    Kaolin,
    #[default]
    Gruvbox,
    #[serde(alias = "everforres")]
    Everforest,
    Flexoki,
    Nord,
    Dracula,
    Catppuccin,
    Tokyonight,
    Onedark,
    Monokai,
    Solarized,
    Ayu,
    Rosepine,
    Zenburn,
    HighContrast,
    Terminal,
}

impl ThemeFamily {
    pub const ALL: [Self; 18] = [
        Self::Vscode,
        Self::Kanagawa,
        Self::Kaolin,
        Self::Gruvbox,
        Self::Everforest,
        Self::Flexoki,
        Self::Nord,
        Self::Dracula,
        Self::Catppuccin,
        Self::Tokyonight,
        Self::Onedark,
        Self::Monokai,
        Self::Solarized,
        Self::Ayu,
        Self::Rosepine,
        Self::Zenburn,
        Self::HighContrast,
        Self::Terminal,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Vscode => "vscode",
            Self::Kanagawa => "kanagawa",
            Self::Kaolin => "kaolin",
            Self::Gruvbox => "gruvbox",
            Self::Everforest => "everforest",
            Self::Flexoki => "flexoki",
            Self::Nord => "nord",
            Self::Dracula => "dracula",
            Self::Catppuccin => "catppuccin",
            Self::Tokyonight => "tokyonight",
            Self::Onedark => "onedark",
            Self::Monokai => "monokai",
            Self::Solarized => "solarized",
            Self::Ayu => "ayu",
            Self::Rosepine => "rosepine",
            Self::Zenburn => "zenburn",
            Self::HighContrast => "highcontrast",
            Self::Terminal => "terminal",
        }
    }

    pub fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|family| *family == self)
            .unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    pub fn previous(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|family| *family == self)
            .unwrap_or(0);
        Self::ALL[(index + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

/// Dark, light, or auto (follow the terminal background via `COLORFGBG`,
/// falling back to dark when the terminal does not advertise it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Dark,
    Light,
    #[default]
    Auto,
}

impl ThemeMode {
    pub const ALL: [Self; 3] = [Self::Dark, Self::Light, Self::Auto];

    pub fn name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Auto => "auto",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Auto,
            Self::Auto => Self::Dark,
        }
    }

    /// Resolve `Auto` to a concrete dark/light variant. `COLORFGBG` is the
    /// portable convention (`fg;bg`); ANSI backgrounds 0-6/8 are dark, 7 and
    /// the bright 9-15 are light. Unknown means dark, never a crash.
    pub fn resolve(self) -> Self {
        match self {
            Self::Auto => {
                let light = std::env::var("COLORFGBG")
                    .ok()
                    .and_then(|value| {
                        value
                            .rsplit(';')
                            .next()
                            .and_then(|bg| bg.trim().parse::<u8>().ok())
                    })
                    .is_some_and(|bg| bg == 7 || bg >= 9);
                if light { Self::Light } else { Self::Dark }
            }
            other => other,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub depth: ColorDepth,
    /// Accessibility mode: never rely on colour alone for diff changes.
    pub colorblind: bool,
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
    /// A step below `dim`: numbers, badges' neighbours and other text meant
    /// to be found on the second look, not the first.
    pub faint: Style,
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
    /// A quiet background for the whole active pane in the `wash` focus style.
    pub focus_wash: Style,
    /// VS Code SCM surfaces: the sidebar and the editor are different greys
    /// there, and the tone step between them is the only separator the design
    /// needs. `chip_bg` is the count chip in a section header, `input_bg` the
    /// commit message box, `button_bg` the Commit button, `badge_bg` the
    /// activity-rail dirty count.
    pub sidebar_bg: Style,
    pub editor_bg: Style,
    pub chip_bg: Style,
    pub input_bg: Style,
    pub button_bg: Style,
    pub badge_bg: Style,
    /// The nine colours syntax highlighting maps onto, derived from the same
    /// family and mode as the UI chrome.
    pub syntax_palette: SyntaxPalette,
}

#[derive(Clone, Copy)]
struct Scheme {
    added: u32,
    modified: u32,
    deleted: u32,
    renamed: u32,
    untracked: u32,
    conflict: u32,
    branch: u32,
    dim: u32,
    faint: u32,
    path: u32,
    selected: u32,
    add_bg: u32,
    del_bg: u32,
    add_word: u32,
    del_word: u32,
    gutter: u32,
    accent: u32,
    cursor: u32,
    panel: u32,
    focus_wash: u32,
    cursor_row: u32,
    sidebar: u32,
    editor: u32,
    chip: u32,
    input: u32,
    button_fg: u32,
    button_bg: u32,
    badge_fg: u32,
    badge_bg: u32,
}

impl Scheme {
    /// Roles: keyword/red, type/amber, function/green, variable/aqua,
    /// untracked/green2, number/magenta, accent, ink, muted comment.
    fn syntax_palette(&self, dark: bool) -> SyntaxPalette {
        let rgb = |hex: u32| Rgb {
            r: ((hex >> 16) & 0xff) as u8,
            g: ((hex >> 8) & 0xff) as u8,
            b: (hex & 0xff) as u8,
        };
        SyntaxPalette {
            dark,
            ansi16: false,
            colors: [
                rgb(self.deleted),
                rgb(self.modified),
                rgb(self.added),
                rgb(self.renamed),
                rgb(self.untracked),
                rgb(self.conflict),
                rgb(self.accent),
                rgb(self.path),
                rgb(self.dim),
            ],
        }
    }
}

fn blend(a: u32, b: u32, amount: u32) -> u32 {
    let channel = |shift: u32| {
        let x = ((a >> shift) & 0xff) as u32;
        let y = ((b >> shift) & 0xff) as u32;
        ((x * (100 - amount) + y * amount) / 100).min(255) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// The ten additional editor palettes. Dark schemes use the family's own
/// editor background and accents; light variants derive readable white
/// surfaces with darker ink and conventional green/red diff washes.
fn extra_scheme(family: ThemeFamily, dark: bool) -> Scheme {
    let (
        editor,
        path,
        dim,
        faint,
        accent,
        added,
        modified,
        deleted,
        renamed,
        conflict,
        branch,
        add_bg,
        del_bg,
        selected,
    ) = match family {
        ThemeFamily::Nord => (
            0x2e3440, 0xd8dee9, 0xaab2c0, 0x8892a4, 0x88c0d0, 0xa3be8c, 0xebcb8b, 0xbf616a,
            0x81a1c1, 0xb48ead, 0x88c0d0, 0x3b4a3f, 0x4a3238, 0x434c5e,
        ),
        ThemeFamily::Dracula => (
            0x282a36, 0xf8f8f2, 0xb0b4c8, 0x8f93a8, 0xbd93f9, 0x50fa7b, 0xf1fa8c, 0xff5555,
            0x8be9fd, 0xff79c6, 0x8be9fd, 0x2a4a36, 0x4a2c33, 0x44475a,
        ),
        ThemeFamily::Catppuccin => (
            0x1e1e2e, 0xcdd6f4, 0xa6adc8, 0x7f849c, 0xcba6f7, 0xa6e3a1, 0xf9e2af, 0xf38ba8,
            0x89dceb, 0xf5c2e7, 0x89dceb, 0x2b3d35, 0x4a2e3b, 0x45475a,
        ),
        ThemeFamily::Tokyonight => (
            0x1a1b26, 0xc0caf5, 0x9aa5ce, 0x737aa2, 0x7aa2f7, 0x9ece6a, 0xe0af68, 0xf7768e,
            0x7dcfff, 0xbb9af7, 0x7aa2f7, 0x23352e, 0x402738, 0x33467c,
        ),
        ThemeFamily::Onedark => (
            0x282c34, 0xabb2bf, 0x8b929e, 0x6b7280, 0x61afef, 0x98c379, 0xe5c07b, 0xe06c75,
            0x56b6c2, 0xc678dd, 0x61afef, 0x2f3f2d, 0x422d31, 0x3e4451,
        ),
        ThemeFamily::Monokai => (
            0x272822, 0xf8f8f2, 0xb3b1a8, 0x8a887f, 0xa6e22e, 0xa6e22e, 0xe6db74, 0xf92672,
            0x66d9ef, 0xae81ff, 0x66d9ef, 0x353c20, 0x472331, 0x49483e,
        ),
        ThemeFamily::Solarized => (
            0x002b36, 0x93a1a1, 0x9fb0b0, 0x7b9092, 0x268bd2, 0x859900, 0xb58900, 0xdc322f,
            0x2aa198, 0x6c71c4, 0x268bd2, 0x1b3b2f, 0x4a2323, 0x073642,
        ),
        ThemeFamily::Ayu => (
            0x0b0e14, 0xbfbdb6, 0x8a8f98, 0x5c6370, 0xffb454, 0xaad94c, 0xd4b45a, 0xf07178,
            0x73b8ff, 0xd2a6ff, 0x73b8ff, 0x25321c, 0x3a2024, 0x1b2333,
        ),
        ThemeFamily::Rosepine => (
            0x232136, 0xe0def4, 0xb0aec8, 0x908caa, 0xc4a7e7, 0x9ccfd8, 0xf6c177, 0xeb6f92,
            0x3e8fb0, 0xc4a7e7, 0x3e8fb0, 0x2a3547, 0x44283a, 0x44415a,
        ),
        ThemeFamily::Zenburn => (
            0x3f3f3f, 0xdcdccc, 0xa8a8a0, 0x82827c, 0x8cd0d3, 0x7f9f7f, 0xf0dfaf, 0xcc9393,
            0x8cd0d3, 0xdc8cc3, 0x8cd0d3, 0x3f4a3f, 0x4a3638, 0x545454,
        ),
        ThemeFamily::HighContrast => (
            0x000000, 0xffffff, 0xd8d8d8, 0xb8b8b8, 0x33ccff, 0x33ff88, 0xffd700, 0xff5555,
            0x00e5ff, 0xff66ff, 0x00e5ff, 0x00331a, 0x4a1010, 0x0055aa,
        ),
        _ => (
            0x1e1e1e, 0xd4d4d4, 0x9da5b4, 0x7b8392, 0x569cd6, 0x73c991, 0xd7ba7d, 0xf14c4c,
            0x4ec9b0, 0xc586c0, 0x569cd6, 0x213a2e, 0x3d2224, 0x264f78,
        ),
    };
    if dark {
        let mut s = VSCODE_DARK;
        s.editor = editor;
        s.panel = blend(editor, 0xffffff, 6);
        s.sidebar = blend(editor, 0x000000, 16);
        s.chip = blend(editor, 0xffffff, 12);
        s.input = s.sidebar;
        s.focus_wash = blend(editor, 0xffffff, 8);
        s.cursor_row = s.focus_wash;
        s.path = path;
        s.dim = dim;
        s.faint = faint;
        s.gutter = dim;
        s.cursor = path;
        s.accent = accent;
        s.added = added;
        s.modified = modified;
        s.deleted = deleted;
        s.renamed = renamed;
        s.untracked = added;
        s.conflict = conflict;
        s.branch = branch;
        s.add_bg = add_bg;
        s.del_bg = del_bg;
        s.add_word = blend(add_bg, added, 45);
        s.del_word = blend(del_bg, deleted, 45);
        s.selected = selected;
        s.button_bg = accent;
        s.button_fg = editor;
        s.badge_bg = deleted;
        s.badge_fg = editor;
        s
    } else {
        let mut s = VSCODE_LIGHT;
        let light_editor = blend(0xffffff, editor, 5);
        let ink = blend(path, 0x111111, 72);
        let light_dim = blend(ink, 0xffffff, 10);
        let light_faint = blend(ink, 0xffffff, 16);
        s.editor = light_editor;
        s.panel = blend(0xffffff, editor, 8);
        s.sidebar = blend(0xf4f4f4, editor, 8);
        s.chip = blend(0xe6e6e6, editor, 8);
        s.input = blend(0xf6f6f6, editor, 6);
        s.focus_wash = blend(0xeef4fb, accent, 8);
        s.cursor_row = blend(0xf5f5f5, editor, 6);
        s.path = ink;
        s.dim = light_dim;
        s.faint = light_faint;
        s.gutter = light_dim;
        s.cursor = ink;
        s.accent = blend(accent, 0x111111, 35);
        s.added = blend(added, 0x14532d, 50);
        s.modified = blend(modified, 0x7c4a03, 55);
        s.deleted = blend(deleted, 0x8b1a1a, 40);
        s.renamed = blend(renamed, 0x1e3a8a, 50);
        s.untracked = s.added;
        s.conflict = blend(conflict, 0x5b21b6, 40);
        s.branch = blend(branch, 0x1e3a8a, 50);
        s.add_bg = 0xdafbe1;
        s.del_bg = 0xffebe9;
        s.add_word = blend(s.add_bg, s.added, 35);
        s.del_word = blend(s.del_bg, s.deleted, 35);
        s.selected = blend(0xe8f2fb, accent, 18);
        s.button_bg = s.accent;
        s.button_fg = 0xffffff;
        s.badge_bg = s.deleted;
        s.badge_fg = 0xffffff;
        s
    }
}

const VSCODE_DARK: Scheme = Scheme {
    added: 0x73c991,
    modified: 0xe2c08d,
    deleted: 0xf14c4c,
    renamed: 0x4fc1ff,
    untracked: 0x73c991,
    conflict: 0xc586c0,
    branch: 0x4ec9b0,
    dim: 0x858585,
    faint: 0x6e6e6e,
    path: 0xd4d4d4,
    selected: 0x264f78,
    add_bg: 0x2b3a2f,
    del_bg: 0x3a2424,
    add_word: 0x3d6b4a,
    del_word: 0x6b2f2f,
    gutter: 0x6e7681,
    accent: 0x3794ff,
    cursor: 0xffffff,
    panel: 0x252526,
    focus_wash: 0x2a2d2e,
    cursor_row: 0x2a2d2e,
    sidebar: 0x252526,
    editor: 0x1e1e1e,
    chip: 0x333333,
    input: 0x2d2d2d,
    button_fg: 0xffffff,
    button_bg: 0x007acc,
    badge_fg: 0xffffff,
    badge_bg: 0xf14c4c,
};

const VSCODE_LIGHT: Scheme = Scheme {
    added: 0x1a7f37,
    modified: 0x9a6700,
    deleted: 0xcf222e,
    renamed: 0x0550ae,
    untracked: 0x1a7f37,
    conflict: 0x8250df,
    branch: 0x0550ae,
    dim: 0x57606a,
    faint: 0x67707a,
    path: 0x3c3836,
    selected: 0xddf4ff,
    add_bg: 0xdafbe1,
    del_bg: 0xffebe9,
    add_word: 0xaceebb,
    del_word: 0xffcecb,
    gutter: 0x57606a,
    accent: 0x0969da,
    cursor: 0x1f2328,
    panel: 0xf6f8fa,
    focus_wash: 0xe8f2f8,
    cursor_row: 0xf0f3f6,
    sidebar: 0xf3f3f3,
    editor: 0xffffff,
    chip: 0xe4e4e4,
    input: 0xffffff,
    button_fg: 0xffffff,
    button_bg: 0x0e639c,
    badge_fg: 0xffffff,
    badge_bg: 0xc72e0f,
};

const KANAGAWA_DARK: Scheme = Scheme {
    added: 0x76946a,
    modified: 0xc0a36e,
    deleted: 0xc34043,
    renamed: 0x7e9cd8,
    untracked: 0x6a9589,
    conflict: 0x957fb8,
    branch: 0x7fb4ca,
    dim: 0x727169,
    faint: 0x5e5d57,
    path: 0xdcd7ba,
    selected: 0x2d4f67,
    add_bg: 0x20342e,
    del_bg: 0x3a2528,
    add_word: 0x2d5445,
    del_word: 0x5a2f33,
    gutter: 0x54546d,
    accent: 0xffa066,
    cursor: 0xdcd7ba,
    panel: 0x22222c,
    focus_wash: 0x272736,
    cursor_row: 0x2a2a37,
    sidebar: 0x16161d,
    editor: 0x1f1f28,
    chip: 0x2a2a37,
    input: 0x252535,
    button_fg: 0x1f1f28,
    button_bg: 0x7e9cd8,
    badge_fg: 0x1f1f28,
    badge_bg: 0xc34043,
};

const KANAGAWA_LIGHT: Scheme = Scheme {
    added: 0x6f894e,
    modified: 0x77713f,
    deleted: 0xc84053,
    renamed: 0x4d699b,
    untracked: 0x597b75,
    conflict: 0xb35b79,
    branch: 0x597b75,
    dim: 0x5b5950,
    faint: 0x646259,
    path: 0x545464,
    selected: 0xc8d0d8,
    add_bg: 0xe2e8cf,
    del_bg: 0xf3dcd6,
    add_word: 0xc5d6a8,
    del_word: 0xeaa9a6,
    gutter: 0x5b5950,
    accent: 0xcc6d00,
    cursor: 0x545464,
    panel: 0xf2ecbc,
    focus_wash: 0xe8e1b4,
    cursor_row: 0xe8e1b4,
    sidebar: 0xeae4b8,
    editor: 0xf2ecbc,
    chip: 0xdcd5a5,
    input: 0xf2ecbc,
    button_fg: 0xf2ecbc,
    button_bg: 0x4d699b,
    badge_fg: 0xf2ecbc,
    badge_bg: 0xc84053,
};

const KAOLIN_DARK: Scheme = Scheme {
    added: 0x8fb573,
    modified: 0xe0b36a,
    deleted: 0xe06c75,
    renamed: 0x7fb4ca,
    untracked: 0x8fb573,
    conflict: 0xc678dd,
    branch: 0x61afef,
    dim: 0x8a8178,
    faint: 0x6b625a,
    path: 0xe8e0d5,
    selected: 0x3a454d,
    add_bg: 0x263425,
    del_bg: 0x3a2427,
    add_word: 0x3c5535,
    del_word: 0x5c2f33,
    gutter: 0x6b625a,
    accent: 0xe6a45c,
    cursor: 0xf2ece4,
    panel: 0x24211f,
    focus_wash: 0x2a2623,
    cursor_row: 0x2b2723,
    sidebar: 0x171514,
    editor: 0x1e1c1b,
    chip: 0x2e2a27,
    input: 0x262321,
    button_fg: 0x1e1c1b,
    button_bg: 0xe6a45c,
    badge_fg: 0x1e1c1b,
    badge_bg: 0xe06c75,
};

const KAOLIN_LIGHT: Scheme = Scheme {
    added: 0x4f7a3a,
    modified: 0x9a6a1a,
    deleted: 0xb83a3a,
    renamed: 0x2f6f9f,
    untracked: 0x4f7a3a,
    conflict: 0x8a4f9e,
    branch: 0x2f6f9f,
    dim: 0x62594d,
    faint: 0x6c6356,
    path: 0x3a342c,
    selected: 0xd9e4ec,
    add_bg: 0xe3efd8,
    del_bg: 0xf6dedb,
    add_word: 0xc4ddae,
    del_word: 0xebb7b1,
    gutter: 0x62594d,
    accent: 0xb36b00,
    cursor: 0x2b2620,
    panel: 0xf6efe3,
    focus_wash: 0xf0e8da,
    cursor_row: 0xf2ebde,
    sidebar: 0xf0e9dc,
    editor: 0xfaf5ec,
    chip: 0xe4d9c7,
    input: 0xfaf5ec,
    button_fg: 0xfaf5ec,
    button_bg: 0xb36b00,
    badge_fg: 0xfaf5ec,
    badge_bg: 0xb83a3a,
};

const GRUVBOX_DARK: Scheme = Scheme {
    added: 0xb8bb26,
    modified: 0xfabd2f,
    deleted: 0xfb4934,
    renamed: 0x83a598,
    untracked: 0x8ec07c,
    conflict: 0xd3869b,
    branch: 0x83a598,
    dim: 0xa89984,
    faint: 0x928374,
    path: 0xebdbb2,
    selected: 0x504945,
    add_bg: 0x32361a,
    del_bg: 0x3c1f1e,
    add_word: 0x4f5521,
    del_word: 0x5f2a24,
    gutter: 0x7c6f64,
    accent: 0xfe8019,
    cursor: 0xfbf1c7,
    panel: 0x282828,
    focus_wash: 0x32302f,
    cursor_row: 0x32302f,
    sidebar: 0x1d2021,
    editor: 0x282828,
    chip: 0x3c3836,
    input: 0x32302f,
    button_fg: 0x1d2021,
    button_bg: 0xfe8019,
    badge_fg: 0x1d2021,
    badge_bg: 0xfe8019,
};

const GRUVBOX_LIGHT: Scheme = Scheme {
    added: 0x79740e,
    modified: 0xb57614,
    deleted: 0x9d0006,
    renamed: 0x076678,
    untracked: 0x427b58,
    conflict: 0x8f3f71,
    branch: 0x427b58,
    dim: 0x5c5247,
    faint: 0x665b4f,
    path: 0x3c3836,
    selected: 0xd5c4a1,
    add_bg: 0xe9e1b5,
    del_bg: 0xf0d4c4,
    add_word: 0xcfd3a5,
    del_word: 0xdfb8aa,
    gutter: 0x5c5247,
    accent: 0xaf3a03,
    cursor: 0x3c3836,
    panel: 0xf9f5d7,
    focus_wash: 0xf2e5bc,
    cursor_row: 0xf2e5bc,
    sidebar: 0xf2e5bc,
    editor: 0xfbf1c7,
    chip: 0xebdbb2,
    input: 0xf2e5bc,
    button_fg: 0xfbf1c7,
    button_bg: 0xaf3a03,
    badge_fg: 0xfbf1c7,
    badge_bg: 0x9d0006,
};

const EVERFOREST_DARK: Scheme = Scheme {
    added: 0xa7c080,
    modified: 0xdbbc7f,
    deleted: 0xe67e80,
    renamed: 0x7fbbb3,
    untracked: 0xa7c080,
    conflict: 0xd699b6,
    branch: 0x83c092,
    dim: 0x859289,
    faint: 0x69756d,
    path: 0xd3c6aa,
    selected: 0x475258,
    add_bg: 0x2f4338,
    del_bg: 0x493335,
    add_word: 0x3f5a44,
    del_word: 0x5c3b3d,
    gutter: 0x7a8478,
    accent: 0xe69875,
    cursor: 0xf3ead7,
    panel: 0x232a2e,
    focus_wash: 0x343f44,
    cursor_row: 0x343f44,
    sidebar: 0x232a2e,
    editor: 0x2d353b,
    chip: 0x3d484d,
    input: 0x343f44,
    button_fg: 0x2d353b,
    button_bg: 0xe69875,
    badge_fg: 0x2d353b,
    badge_bg: 0xe67e80,
};

const EVERFOREST_LIGHT: Scheme = Scheme {
    added: 0x8da101,
    modified: 0xdfa000,
    deleted: 0xf85552,
    renamed: 0x3a94c5,
    untracked: 0x8da101,
    conflict: 0xdf69ba,
    branch: 0x35a77c,
    dim: 0x5c6a5e,
    faint: 0x626e62,
    path: 0x5c6a72,
    selected: 0xd9e2c4,
    add_bg: 0xe9f0cf,
    del_bg: 0xf8dedc,
    add_word: 0xd4e3b0,
    del_word: 0xf2bcb9,
    gutter: 0x5c6a5e,
    accent: 0xf57d26,
    cursor: 0x3d484d,
    panel: 0xf8f5e4,
    focus_wash: 0xf4f0d9,
    cursor_row: 0xf2eedb,
    sidebar: 0xf4f0d9,
    editor: 0xfffbef,
    chip: 0xefebd4,
    input: 0xf4f0d9,
    button_fg: 0xfffbef,
    button_bg: 0xf57d26,
    badge_fg: 0xfffbef,
    badge_bg: 0xf85552,
};

const FLEXOKI_DARK: Scheme = Scheme {
    added: 0x879a39,
    modified: 0xd0a215,
    deleted: 0xd14d41,
    renamed: 0x4385be,
    untracked: 0x879a39,
    conflict: 0x8b7ec8,
    branch: 0x3aa99f,
    dim: 0x9f9d96,
    faint: 0x7a7873,
    path: 0xcecdc3,
    selected: 0x403e3c,
    add_bg: 0x1d2a1c,
    del_bg: 0x2d1b19,
    add_word: 0x2c3f22,
    del_word: 0x482422,
    gutter: 0x6f6d66,
    accent: 0xda702c,
    cursor: 0xcecdc3,
    panel: 0x1c1b1a,
    focus_wash: 0x201f1e,
    cursor_row: 0x1c1b1a,
    sidebar: 0x1c1b1a,
    editor: 0x100f0f,
    chip: 0x282726,
    input: 0x1c1b1a,
    button_fg: 0x100f0f,
    button_bg: 0xda702c,
    badge_fg: 0x100f0f,
    badge_bg: 0xd14d41,
};

const FLEXOKI_LIGHT: Scheme = Scheme {
    added: 0x66800b,
    modified: 0xad8301,
    deleted: 0xaf3029,
    renamed: 0x205ea6,
    untracked: 0x66800b,
    conflict: 0x5e409d,
    branch: 0x24837b,
    dim: 0x5c5a54,
    faint: 0x65635d,
    path: 0x100f0f,
    selected: 0xdad8ce,
    add_bg: 0xe8f0d7,
    del_bg: 0xf6dedc,
    add_word: 0xd3e2b5,
    del_word: 0xedbcb8,
    gutter: 0x5c5a54,
    accent: 0xbc5215,
    cursor: 0x100f0f,
    panel: 0xf2f0e5,
    focus_wash: 0xf2f0e5,
    cursor_row: 0xf2f0e5,
    sidebar: 0xf2f0e5,
    editor: 0xfffcf0,
    chip: 0xe6e4d9,
    input: 0xf2f0e5,
    button_fg: 0xfffcf0,
    button_bg: 0xbc5215,
    badge_fg: 0xfffcf0,
    badge_bg: 0xaf3029,
};

impl Theme {
    /// Map a syntax colour onto what this terminal can actually show.
    ///
    /// Syntect always reports 24-bit colours; a `Mono` terminal must get none
    /// (so the line keeps its diff colour), and indexed terminals get the
    /// nearest cell they have rather than an escape sequence they would ignore.
    pub fn syntax(&self, rgb: Rgb) -> Option<Color> {
        if self.depth == ColorDepth::Mono {
            return None;
        }
        if self.syntax_palette.ansi16 {
            return Some(nearest_ansi16(rgb));
        }
        match self.depth {
            ColorDepth::Mono => None,
            ColorDepth::TrueColor => Some(Color::Rgb(rgb.r, rgb.g, rgb.b)),
            ColorDepth::Ansi256 => Some(Color::Indexed(ansi256(rgb))),
            ColorDepth::Ansi16 => Some(nearest_ansi16(rgb)),
        }
    }

    pub fn new(depth: ColorDepth) -> Self {
        Self::with_theme(depth, ThemeFamily::Gruvbox, ThemeMode::Dark)
    }

    /// The same theme in either scheme. `Light` is the dark one re-pointed at
    /// the VS Code Light+ hues and light diff washes, so every style keeps its
    /// meaning and only the colours move.
    /// Build the theme for a family and dark/light mode. `Terminal` ignores
    /// the mode and uses the terminal's own 16-colour scheme.
    pub fn with_theme(depth: ColorDepth, family: ThemeFamily, mode: ThemeMode) -> Self {
        let mut theme = Self::build(depth);
        if depth == ColorDepth::Mono {
            return theme;
        }
        let mode = mode.resolve();
        let dark = mode != ThemeMode::Light;
        match family {
            ThemeFamily::Terminal => theme.terminalize(),
            ThemeFamily::Vscode => {
                theme.apply_scheme(if dark { &VSCODE_DARK } else { &VSCODE_LIGHT }, dark)
            }
            ThemeFamily::Kanagawa => theme.apply_scheme(
                if dark {
                    &KANAGAWA_DARK
                } else {
                    &KANAGAWA_LIGHT
                },
                dark,
            ),
            ThemeFamily::Kaolin => {
                theme.apply_scheme(if dark { &KAOLIN_DARK } else { &KAOLIN_LIGHT }, dark)
            }
            ThemeFamily::Gruvbox => {
                theme.apply_scheme(if dark { &GRUVBOX_DARK } else { &GRUVBOX_LIGHT }, dark)
            }
            ThemeFamily::Everforest => theme.apply_scheme(
                if dark {
                    &EVERFOREST_DARK
                } else {
                    &EVERFOREST_LIGHT
                },
                dark,
            ),
            ThemeFamily::Flexoki => {
                theme.apply_scheme(if dark { &FLEXOKI_DARK } else { &FLEXOKI_LIGHT }, dark)
            }
            ThemeFamily::Nord
            | ThemeFamily::Dracula
            | ThemeFamily::Catppuccin
            | ThemeFamily::Tokyonight
            | ThemeFamily::Onedark
            | ThemeFamily::Monokai
            | ThemeFamily::Solarized
            | ThemeFamily::Ayu
            | ThemeFamily::Rosepine
            | ThemeFamily::Zenburn
            | ThemeFamily::HighContrast => {
                let scheme = extra_scheme(family, dark);
                theme.apply_scheme(&scheme, dark)
            }
        }
        theme
    }

    /// Re-point every style at the terminal's own 16-colour slots (SGR 30–37,
    /// 90–97 and their backgrounds) and leave the surfaces transparent, so the
    /// terminal's configured foreground, background and ANSI palette show
    /// through instead of a fixed theme.
    fn terminalize(&mut self) {
        if self.depth == ColorDepth::Mono {
            return;
        }
        // UI accents use the terminal's own ANSI slots, and syntax is mapped to
        // those same slots so it follows the terminal palette instead of using
        // a fixed Gruvbox palette.
        let fg = |color: Color| Style::default().fg(color);
        self.added = fg(Color::Green);
        self.modified = fg(Color::Yellow);
        self.deleted = fg(Color::Red);
        self.renamed = Style::default()
            .fg(Color::Blue)
            .add_modifier(Modifier::BOLD);
        self.untracked = fg(Color::Green);
        self.conflict = fg(Color::Magenta);
        self.branch = Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD);
        self.ahead = self.added;
        self.behind = self.deleted;
        self.bar_add = self.added;
        self.bar_del = self.deleted;
        // ANSI DarkGray is unreadable on many dark palettes. Dimming the
        // terminal's default foreground adapts to dark and light backgrounds.
        let dim = Style::default().add_modifier(Modifier::DIM);
        self.dim = dim;
        self.faint = dim;
        self.gutter = dim;
        self.path = Style::default();
        // One readable selection wash; foreground resets to the terminal's
        // default so every span stays legible instead of coloured-on-blue.
        self.selected = Style::default()
            .fg(Color::Reset)
            .bg(Color::DarkGray)
            .add_modifier(Modifier::BOLD);
        self.group = Style::default().add_modifier(Modifier::BOLD);
        // Keep the built-in muted diff washes/word tints: losing them made
        // added/removed rows look flat next to the rest of the diff.
        self.cursor_bar = Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD);
        self.title = self.cursor_bar;
        self.cursor = Style::default().add_modifier(Modifier::BOLD);
        self.cursor_gutter = Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD);
        self.cursor_row = Style::default();
        self.panel = Style::default();
        self.focus_wash = Style::default();
        self.sidebar_bg = Style::default();
        self.editor_bg = Style::default();
        self.chip_bg = Style::default().bg(Color::DarkGray);
        self.input_bg = Style::default();
        self.button_bg = Style::default()
            .fg(Color::Reset)
            .bg(Color::DarkGray)
            .add_modifier(Modifier::BOLD);
        self.badge_bg = Style::default()
            .fg(Color::Black)
            .bg(Color::Yellow)
            .add_modifier(Modifier::BOLD);
        self.syntax_palette = SyntaxPalette::terminal();
    }

    /// Apply one family's RGB scheme, quantising each colour to the terminal's
    /// actual depth (truecolor, 256-colour cube, ANSI-16 or mono fallback).
    fn apply_scheme(&mut self, scheme: &Scheme, dark: bool) {
        if self.depth == ColorDepth::Mono {
            return;
        }
        let depth = self.depth;
        let color = |hex: u32| scheme_color(depth, hex);
        let fg = |hex: u32| Style::default().fg(color(hex));
        let surf = |hex: u32| Style::default().bg(color(hex));
        let tint = |hex: u32| match depth {
            ColorDepth::Mono | ColorDepth::Ansi16 => Style::default(),
            _ => Style::default().bg(color(hex)),
        };
        let emphasis = |hex: u32| match depth {
            ColorDepth::Mono | ColorDepth::Ansi16 => Style::default()
                .add_modifier(Modifier::UNDERLINED)
                .add_modifier(Modifier::BOLD),
            _ => Style::default().bg(color(hex)),
        };
        self.added = fg(scheme.added);
        self.modified = fg(scheme.modified);
        self.deleted = fg(scheme.deleted);
        self.renamed = fg(scheme.renamed);
        self.untracked = fg(scheme.untracked);
        self.conflict = fg(scheme.conflict);
        self.branch = Style::default()
            .fg(color(scheme.branch))
            .add_modifier(Modifier::BOLD);
        self.ahead = self.added;
        self.behind = self.deleted;
        self.bar_add = self.added;
        self.bar_del = self.deleted;
        self.dim = fg(scheme.dim);
        self.faint = fg(scheme.faint);
        self.path = fg(scheme.path);
        self.selected = Style::default()
            .fg(color(scheme.path))
            .bg(color(scheme.selected))
            .add_modifier(Modifier::BOLD);
        self.group = Style::default().add_modifier(Modifier::BOLD);
        self.syntax_palette = scheme.syntax_palette(dark);
        self.add_bg = tint(scheme.add_bg);
        self.del_bg = tint(scheme.del_bg);
        self.add_word = emphasis(scheme.add_word);
        self.del_word = emphasis(scheme.del_word);
        self.gutter = fg(scheme.gutter);
        self.cursor = fg(scheme.cursor).add_modifier(Modifier::BOLD);
        self.cursor_bar = Style::default()
            .fg(color(scheme.accent))
            .add_modifier(Modifier::BOLD);
        self.title = self.cursor_bar;
        self.cursor_gutter = match depth {
            ColorDepth::Ansi16 | ColorDepth::Mono => {
                Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
            }
            _ => Style::default()
                .fg(color(scheme.button_fg))
                .bg(color(scheme.accent))
                .add_modifier(Modifier::BOLD),
        };
        self.cursor_row = tint(scheme.cursor_row);
        self.panel = surf(scheme.panel);
        self.focus_wash = tint(scheme.focus_wash);
        self.sidebar_bg = surf(scheme.sidebar);
        self.editor_bg = surf(scheme.editor);
        self.chip_bg = surf(scheme.chip);
        self.input_bg = surf(scheme.input);
        self.button_bg = Style::default()
            .fg(color(scheme.button_fg))
            .bg(color(scheme.button_bg))
            .add_modifier(Modifier::BOLD);
        self.badge_bg = Style::default()
            .fg(color(scheme.badge_fg))
            .bg(color(scheme.badge_bg))
            .add_modifier(Modifier::BOLD);
    }

    fn build(depth: ColorDepth) -> Self {
        let pick = |tr: Color, ansi256: Color, ansi16: Color| match depth {
            ColorDepth::Mono => Color::Reset,
            ColorDepth::Ansi16 => ansi16,
            ColorDepth::Ansi256 => ansi256,
            ColorDepth::TrueColor => tr,
        };

        // Gruvbox Dark, a terminal theme end to end: olive additions, amber
        // modifications, red deletions, aqua untracked and blue refs.
        let added = pick(
            Color::Rgb(0xb8, 0xbb, 0x26),
            Color::Indexed(142),
            Color::Green,
        );
        let modified = pick(
            Color::Rgb(0xfa, 0xbd, 0x2f),
            Color::Indexed(214),
            Color::Yellow,
        );
        let deleted = pick(
            Color::Rgb(0xfb, 0x49, 0x34),
            Color::Indexed(203),
            Color::Red,
        );
        let renamed = pick(
            Color::Rgb(0x83, 0xa5, 0x98),
            Color::Indexed(109),
            Color::Blue,
        );
        let untracked = pick(
            Color::Rgb(0x8e, 0xc0, 0x7c),
            Color::Indexed(108),
            Color::Green,
        );
        let conflict = pick(
            Color::Rgb(0xd3, 0x86, 0x9b),
            Color::Indexed(175),
            Color::Magenta,
        );
        let branch = pick(
            Color::Rgb(0x83, 0xa5, 0x98),
            Color::Indexed(109),
            Color::Cyan,
        );

        let dim = if depth == ColorDepth::Mono {
            Style::default().add_modifier(Modifier::DIM)
        } else {
            Style::default().fg(pick(
                Color::Rgb(0xa8, 0x99, 0x84),
                Color::Indexed(246),
                Color::DarkGray,
            ))
        };

        let selected = if depth == ColorDepth::Mono {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default()
                .bg(pick(
                    Color::Rgb(0x50, 0x49, 0x45),
                    Color::Indexed(239),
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
                ColorDepth::TrueColor => Style::default().bg(Color::Rgb(0x28, 0x28, 0x28)),
            }
        }

        Self {
            depth,
            colorblind: false,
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
            faint: if depth == ColorDepth::Mono {
                Style::default().add_modifier(Modifier::DIM)
            } else {
                Style::default().fg(pick(
                    Color::Rgb(0x92, 0x83, 0x74),
                    Color::Indexed(245),
                    Color::DarkGray,
                ))
            },
            selected,
            group: bold,
            path: if depth == ColorDepth::Mono {
                plain
            } else {
                Style::default().fg(pick(
                    Color::Rgb(0xeb, 0xdb, 0xb2),
                    Color::Indexed(223),
                    Color::White,
                ))
            },
            // Gruvbox Dark diff washes over the editor surface, so every row
            // still reads as a terminal cell rather than a web overlay.
            add_bg: tint(
                Color::Rgb(0x32, 0x36, 0x1a),
                Color::Indexed(22),
                Style::default(),
            ),
            del_bg: tint(
                Color::Rgb(0x3c, 0x1f, 0x1e),
                Color::Indexed(52),
                Style::default(),
            ),
            add_word: emphasis(Color::Rgb(0x4f, 0x55, 0x21), Color::Indexed(28)),
            del_word: emphasis(Color::Rgb(0x5f, 0x2a, 0x24), Color::Indexed(88)),
            bar_add: Style::default().fg(added),
            bar_del: Style::default().fg(deleted),
            panel: panel(depth),
            focus_wash: tint(
                Color::Rgb(0x32, 0x30, 0x2f),
                Color::Indexed(236),
                Style::default(),
            ),
            gutter: Style::default().fg(pick(
                Color::Rgb(0x7c, 0x6f, 0x64),
                Color::Indexed(243),
                Color::Gray,
            )),
            // Orange is the one accent: the cursor bar, the current pane and
            // the Commit button all speak with the same voice.
            cursor_bar: Style::default()
                .fg(pick(
                    Color::Rgb(0xfe, 0x80, 0x19),
                    Color::Indexed(208),
                    Color::Yellow,
                ))
                .add_modifier(Modifier::BOLD),
            cursor: Style::default()
                .fg(pick(
                    Color::Rgb(0xfb, 0xf1, 0xc7),
                    Color::Indexed(230),
                    Color::White,
                ))
                .add_modifier(Modifier::BOLD),
            title: Style::default()
                .fg(pick(
                    Color::Rgb(0xfe, 0x80, 0x19),
                    Color::Indexed(208),
                    Color::Yellow,
                ))
                .add_modifier(Modifier::BOLD),
            cursor_gutter: match depth {
                ColorDepth::TrueColor => Style::default()
                    .fg(Color::Rgb(0x1d, 0x20, 0x21))
                    .bg(Color::Rgb(0xfe, 0x80, 0x19))
                    .add_modifier(Modifier::BOLD),
                ColorDepth::Ansi256 => Style::default()
                    .fg(Color::Indexed(235))
                    .bg(Color::Indexed(208))
                    .add_modifier(Modifier::BOLD),
                // Two colours are not enough for a filled chip that stays
                // readable, so the sixteen-colour and mono terminals invert the
                // cell instead.
                ColorDepth::Ansi16 | ColorDepth::Mono => {
                    Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
                }
            },
            cursor_row: match depth {
                ColorDepth::TrueColor => Style::default().bg(Color::Rgb(0x32, 0x30, 0x2f)),
                ColorDepth::Ansi256 => Style::default().bg(Color::Indexed(236)),
                ColorDepth::Ansi16 | ColorDepth::Mono => Style::default(),
            },
            sidebar_bg: Style::default().bg(pick(
                Color::Rgb(0x1d, 0x20, 0x21),
                Color::Indexed(234),
                Color::Black,
            )),
            editor_bg: Style::default().bg(pick(
                Color::Rgb(0x28, 0x28, 0x28),
                Color::Indexed(235),
                Color::Black,
            )),
            chip_bg: Style::default().bg(pick(
                Color::Rgb(0x3c, 0x38, 0x36),
                Color::Indexed(237),
                Color::DarkGray,
            )),
            input_bg: Style::default().bg(pick(
                Color::Rgb(0x32, 0x30, 0x2f),
                Color::Indexed(236),
                Color::Black,
            )),
            button_bg: match depth {
                ColorDepth::TrueColor => Style::default()
                    .fg(Color::Rgb(0x1d, 0x20, 0x21))
                    .bg(Color::Rgb(0xfe, 0x80, 0x19))
                    .add_modifier(Modifier::BOLD),
                ColorDepth::Ansi256 => Style::default()
                    .fg(Color::Indexed(235))
                    .bg(Color::Indexed(208))
                    .add_modifier(Modifier::BOLD),
                ColorDepth::Ansi16 => Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
                ColorDepth::Mono => {
                    Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
                }
            },
            badge_bg: match depth {
                ColorDepth::TrueColor => Style::default()
                    .fg(Color::Rgb(0x1d, 0x20, 0x21))
                    .bg(Color::Rgb(0xfe, 0x80, 0x19))
                    .add_modifier(Modifier::BOLD),
                ColorDepth::Ansi256 => Style::default()
                    .fg(Color::Indexed(235))
                    .bg(Color::Indexed(208))
                    .add_modifier(Modifier::BOLD),
                ColorDepth::Ansi16 => Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
                ColorDepth::Mono => {
                    Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
                }
            },
            syntax_palette: SyntaxPalette::gruvbox(true),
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

/// Quantize an RGB colour into the full xterm 256 palette: the 6×6×6 cube
/// plus the 24-step grayscale ramp (232-255). Using the cube alone turns
/// muted dark surfaces into saturated colours such as #5f5f00.
fn ansi256(rgb: Rgb) -> u8 {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let nearest_level = |value: u8| -> usize {
        LEVELS
            .iter()
            .enumerate()
            .min_by_key(|(_, level)| (i32::from(value) - i32::from(**level)).abs())
            .map(|(index, _)| index)
            .unwrap_or(0)
    };
    let dist = |a: u8, b: u8, c: u8, p: (u8, u8, u8)| -> i32 {
        let dr = i32::from(a) - i32::from(p.0);
        let dg = i32::from(b) - i32::from(p.1);
        let db = i32::from(c) - i32::from(p.2);
        dr * dr + dg * dg + db * db
    };
    let (ri, gi, bi) = (
        nearest_level(rgb.r),
        nearest_level(rgb.g),
        nearest_level(rgb.b),
    );
    let cube_index = 16 + 36 * ri + 6 * gi + bi;
    let cube_distance = dist(rgb.r, rgb.g, rgb.b, (LEVELS[ri], LEVELS[gi], LEVELS[bi]));
    let mut best_gray = 232u8;
    let mut best_distance = i32::MAX;
    for step in 0..24u8 {
        let value = 8 + 10 * step;
        let distance = dist(rgb.r, rgb.g, rgb.b, (value, value, value));
        if distance < best_distance {
            best_distance = distance;
            best_gray = 232 + step;
        }
    }
    if best_distance < cube_distance {
        best_gray
    } else {
        cube_index as u8
    }
}

fn scheme_color(depth: ColorDepth, hex: u32) -> Color {
    let rgb = Rgb {
        r: ((hex >> 16) & 0xff) as u8,
        g: ((hex >> 8) & 0xff) as u8,
        b: (hex & 0xff) as u8,
    };
    match depth {
        ColorDepth::Mono => Color::Reset,
        ColorDepth::TrueColor => Color::Rgb(rgb.r, rgb.g, rgb.b),
        ColorDepth::Ansi256 => Color::Indexed(ansi256(rgb)),
        ColorDepth::Ansi16 => nearest_ansi16(rgb),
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
    fn every_theme_family_has_distinct_dark_and_light_variants() {
        for family in ThemeFamily::ALL {
            if family == ThemeFamily::Terminal {
                continue;
            }
            let dark = Theme::with_theme(ColorDepth::TrueColor, family, ThemeMode::Dark);
            let light = Theme::with_theme(ColorDepth::TrueColor, family, ThemeMode::Light);
            assert_ne!(
                dark.editor_bg,
                light.editor_bg,
                "{} dark/light editor surfaces must differ",
                family.name()
            );
            assert_ne!(
                dark.path,
                light.path,
                "{} path ink must differ",
                family.name()
            );
            assert_ne!(dark.editor_bg, Style::default());
            assert_eq!(dark.depth, ColorDepth::TrueColor);
        }
        // A couple of identifiable palette anchors.
        let vscode_dark =
            Theme::with_theme(ColorDepth::TrueColor, ThemeFamily::Vscode, ThemeMode::Dark);
        assert_eq!(vscode_dark.editor_bg.bg, Some(Color::Rgb(0x1e, 0x1e, 0x1e)));
        let everforest = Theme::with_theme(
            ColorDepth::TrueColor,
            ThemeFamily::Everforest,
            ThemeMode::Light,
        );
        assert_eq!(everforest.editor_bg.bg, Some(Color::Rgb(0xff, 0xfb, 0xef)));
        let flexoki =
            Theme::with_theme(ColorDepth::TrueColor, ThemeFamily::Flexoki, ThemeMode::Dark);
        assert_eq!(flexoki.editor_bg.bg, Some(Color::Rgb(0x10, 0x0f, 0x0f)));
        let gruvbox =
            Theme::with_theme(ColorDepth::TrueColor, ThemeFamily::Gruvbox, ThemeMode::Dark);
        assert_eq!(gruvbox.selected.bg, Some(Color::Rgb(0x50, 0x49, 0x45)));
        assert_eq!(gruvbox.input_bg.bg, Some(Color::Rgb(0x32, 0x30, 0x2f)));
    }

    #[test]
    fn terminal_palette_uses_ansi_slots_and_transparent_surfaces() {
        let theme = Theme::with_theme(
            ColorDepth::TrueColor,
            ThemeFamily::Terminal,
            ThemeMode::Dark,
        );
        assert_eq!(theme.added.fg, Some(Color::Green));
        assert_eq!(theme.modified.fg, Some(Color::Yellow));
        assert_eq!(theme.deleted.fg, Some(Color::Red));
        assert_eq!(theme.conflict.fg, Some(Color::Magenta));
        assert_eq!(theme.sidebar_bg, Style::default());
        assert_eq!(theme.editor_bg, Style::default());
        assert_eq!(theme.depth, ColorDepth::TrueColor);
        assert_eq!(theme.dim, Style::default().add_modifier(Modifier::DIM));
        assert_eq!(theme.selected.fg, Some(Color::Reset));
        assert_eq!(theme.selected.bg, Some(Color::DarkGray));
        // Diff washes stay available at truecolor/256 depths.
        assert!(theme.add_bg.bg.is_some());
        assert!(theme.del_bg.bg.is_some());
        assert!(theme.add_word.bg.is_some());
        assert!(theme.del_word.bg.is_some());
        // Terminal syntax follows the terminal's ANSI slots rather than fixed
        // RGB hues, so it matches the UI palette.
        let syntax = theme.syntax(Rgb {
            r: 0x73,
            g: 0xc9,
            b: 0x91,
        });
        assert!(matches!(syntax, Some(Color::Indexed(index)) if index < 16));
    }

    #[test]
    fn ansi256_uses_the_grayscale_ramp_for_muted_darks() {
        assert_eq!(
            scheme_color(ColorDepth::Ansi256, 0x28_2828),
            Color::Indexed(235)
        );
        assert_eq!(
            scheme_color(ColorDepth::Ansi256, 0x32_302f),
            Color::Indexed(236)
        );
        assert_eq!(
            scheme_color(ColorDepth::Ansi256, 0x2d_353b),
            Color::Indexed(236)
        );
        // Saturated accents still use the colour cube.
        assert_eq!(
            scheme_color(ColorDepth::Ansi256, 0xfb_4934),
            Color::Indexed(203)
        );
    }

    #[test]
    fn forced_modes_are_authoritative() {
        assert_eq!(detect(ColorMode::Never), ColorDepth::Mono);
        // `Always` must ignore NO_COLOR; it may still resolve to Ansi16 on a
        // dumb TERM, which is fine — the point is that it never returns Mono.
        assert_ne!(detect(ColorMode::Always), ColorDepth::Mono);
    }

    #[test]
    fn syntax_palette_follows_family_mode_and_selected_foreground() {
        let vscode = Theme::with_theme(ColorDepth::TrueColor, ThemeFamily::Vscode, ThemeMode::Dark);
        let flexoki =
            Theme::with_theme(ColorDepth::TrueColor, ThemeFamily::Flexoki, ThemeMode::Dark);
        let light = Theme::with_theme(ColorDepth::TrueColor, ThemeFamily::Vscode, ThemeMode::Light);
        assert_ne!(vscode.syntax_palette, flexoki.syntax_palette);
        assert!(vscode.syntax_palette.dark);
        assert!(!light.syntax_palette.dark);
        assert_ne!(vscode.syntax_palette, light.syntax_palette);
        assert_eq!(vscode.selected.fg, Some(Color::Rgb(0xd4, 0xd4, 0xd4)));
    }

    #[test]
    fn dark_faint_is_dimmer_than_dim() {
        fn luminance(style: Style) -> u32 {
            let Some(Color::Rgb(r, g, b)) = style.fg else {
                return 0;
            };
            u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114
        }
        for family in [
            ThemeFamily::Vscode,
            ThemeFamily::Kanagawa,
            ThemeFamily::Kaolin,
            ThemeFamily::Gruvbox,
            ThemeFamily::Everforest,
            ThemeFamily::Flexoki,
        ] {
            let theme = Theme::with_theme(ColorDepth::TrueColor, family, ThemeMode::Dark);
            assert!(
                luminance(theme.faint) < luminance(theme.dim),
                "{} faint should be below dim",
                family.name()
            );
        }
    }

    #[test]
    fn light_dim_text_clears_wcag_aa_on_every_palette() {
        fn channel(v: u8) -> f32 {
            let c = f32::from(v) / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        fn luminance(rgb: (u8, u8, u8)) -> f32 {
            channel(rgb.0) * 0.2126 + channel(rgb.1) * 0.7152 + channel(rgb.2) * 0.0722
        }
        fn ratio(a: (u8, u8, u8), b: (u8, u8, u8)) -> f32 {
            let (la, lb) = (luminance(a), luminance(b));
            (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
        }
        for family in ThemeFamily::ALL {
            if family == ThemeFamily::Terminal {
                continue;
            }
            let theme = Theme::with_theme(ColorDepth::TrueColor, family, ThemeMode::Light);
            let Some(Color::Rgb(br, bg, bb)) = theme.editor_bg.bg else {
                continue;
            };
            for (name, style) in [("dim", theme.dim), ("faint", theme.faint)] {
                let Some(Color::Rgb(r, g, b)) = style.fg else {
                    continue;
                };
                let got = ratio((r, g, b), (br, bg, bb));
                assert!(
                    got >= 4.5,
                    "{} light {name} contrast {got:.2} is below 4.5",
                    family.name()
                );
            }
        }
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
