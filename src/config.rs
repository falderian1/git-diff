//! Settings that survive a restart.
//!
//! Every setting lives on one screen (` , `), because a
//! terminal app that needs a config file edited by hand to change a colour is a
//! bad terminal app. The file is:
//!
//! 1. `--config PATH`, when given;
//! 2. `$GIT_DIFF_CONFIG`, when set (handy for throwaway profiles);
//! 3. `$XDG_CONFIG_HOME/git-diff/config.toml`;
//! 4. `~/.config/git-diff/config.toml`.
//!
//! A missing file is not an error — that is what a fresh install looks like.
//! A *broken* file is not fatal either: it becomes a warning in the footer plus
//! the defaults, because refusing to start over a typo would be worse than
//! ignoring the typo. Flags win over the file, so a one-off `--color always`
//! never rewrites what you chose.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::cli::{Cli, ColorMode, FocusStyle};
use crate::diff::view::Layout as DiffLayout;
use crate::term::theme::{ThemeFamily, ThemeMode};

/// How the Graph place draws branch connectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum GraphStyle {
    #[default]
    Compact,
    Diagonal,
}

impl GraphStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Diagonal => "diagonal",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Compact => Self::Diagonal,
            Self::Diagonal => Self::Compact,
        }
    }
}

/// Old `palette` values accepted from pre-theme config files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LegacyPalette {
    Dark,
    Light,
    Terminal,
}

/// The whole settings surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Diff pane: side by side, like the editor, or inline.
    pub diff_layout: DiffLayout,
    /// Auto (honour `NO_COLOR`), always, or never.
    pub color: ColorMode,
    /// Colour theme family: vscode, kanagawa, kaolin, gruvbox, everforest,
    /// flexoki or terminal (follows the terminal's own ANSI palette).
    pub theme: ThemeFamily,
    /// Dark or light variant of the chosen theme.
    pub mode: ThemeMode,
    /// Old single-value `palette = "dark|light|terminal"` setting, migrated on
    /// load and never written back.
    #[serde(rename = "palette", default, skip_serializing)]
    pub legacy_palette: Option<LegacyPalette>,
    /// Syntax colouring; needs a build with the `syntax` feature.
    pub syntax: bool,
    /// Refresh by itself when the worktree changes.
    pub watch: bool,
    /// How the pane holding the keys is marked.
    pub focus: FocusStyle,
    /// Draw the overview minimap strip on the right edge of the diff.
    pub minimap: bool,
    /// Colorblind-safe diff rendering (symbols/underlines, no colour washes).
    pub colorblind: bool,
    /// Explicit sidebar width in columns; `None` uses the responsive default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidebar_width: Option<u16>,
    /// Emphasise the changed words inside a changed line.
    pub word_emphasis: bool,
    /// Unchanged lines kept around a change when context folding is on; 0 = off.
    pub fold_context: usize,
    /// Show inline blame annotations in the diff pane.
    pub inline_blame: bool,
    /// Graph connector style.
    pub graph_style: GraphStyle,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            diff_layout: DiffLayout::Split,
            color: ColorMode::Auto,
            theme: ThemeFamily::Terminal,
            mode: ThemeMode::Auto,
            legacy_palette: None,
            syntax: true,
            watch: true,
            focus: FocusStyle::Dim,
            minimap: false,
            colorblind: false,
            sidebar_width: None,
            word_emphasis: true,
            fold_context: 3,
            inline_blame: false,
            graph_style: GraphStyle::Compact,
        }
    }
}

impl Config {
    /// Overlay the command line: what the user typed beats what the file says.
    pub fn merge(mut self, cli: &Cli) -> Self {
        if let Some(color) = cli.color {
            self.color = color;
        }
        if cli.no_syntax {
            self.syntax = false;
        }
        self
    }

    /// Translate the pre-family `palette = "..."` field into the new
    /// `theme` + `mode` pair so existing config files keep their look.
    pub fn migrate(&mut self) {
        if let Some(palette) = self.legacy_palette.take() {
            match palette {
                LegacyPalette::Light => {
                    self.theme = ThemeFamily::Vscode;
                    self.mode = ThemeMode::Light;
                }
                LegacyPalette::Terminal => self.theme = ThemeFamily::Terminal,
                LegacyPalette::Dark => {
                    self.theme = ThemeFamily::Gruvbox;
                    self.mode = ThemeMode::Dark;
                }
            }
        }
    }
}

/// One row of the settings screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    DiffLayout,
    Color,
    Theme,
    Mode,
    Syntax,
    Watch,
    Minimap,
    Colorblind,
    Focus,
    WordEmphasis,
    ContextFold,
    InlineBlame,
    GraphStyle,
}

impl Setting {
    pub const ALL: [Setting; 13] = [
        Setting::DiffLayout,
        Setting::Color,
        Setting::Theme,
        Setting::Mode,
        Setting::Syntax,
        Setting::Watch,
        Setting::Minimap,
        Setting::Colorblind,
        Setting::WordEmphasis,
        Setting::ContextFold,
        Setting::InlineBlame,
        Setting::GraphStyle,
        Setting::Focus,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Setting::DiffLayout => "diff pane",
            Setting::Color => "colour",
            Setting::Theme => "theme",
            Setting::Mode => "mode",
            Setting::Syntax => "syntax colours",
            Setting::Watch => "watch files",
            Setting::Minimap => "minimap",
            Setting::Colorblind => "colorblind",
            Setting::Focus => "active pane",
            Setting::WordEmphasis => "word emphasis",
            Setting::ContextFold => "fold context",
            Setting::InlineBlame => "inline blame",
            Setting::GraphStyle => "graph style",
        }
    }

    /// One word, for a bar that has to fit six settings on a line.
    pub fn short(self) -> &'static str {
        match self {
            Setting::DiffLayout => "diff",
            Setting::Color => "colour",
            Setting::Theme => "theme",
            Setting::Mode => "mode",
            Setting::Syntax => "syntax",
            Setting::Watch => "watch",
            Setting::Minimap => "minimap",
            Setting::Colorblind => "a11y",
            Setting::Focus => "focus",
            Setting::WordEmphasis => "words",
            Setting::ContextFold => "context",
            Setting::InlineBlame => "blame",
            Setting::GraphStyle => "graph",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Setting::DiffLayout => "side by side, or inline",
            Setting::Color => "auto follows NO_COLOR and TERM",
            Setting::Theme => "vscode, kanagawa, kaolin, gruvbox, everforest, flexoki, terminal",
            Setting::Mode => "dark, light, or auto from COLORFGBG",
            Setting::Syntax => "highlight code, lazily parsed",
            Setting::Watch => "refresh when files change",
            Setting::Minimap => "one-column change-tick ruler at the right edge",
            Setting::Colorblind => "symbols and underlines instead of colour washes",
            Setting::Focus => "border, dim, or wash on the active pane",
            Setting::WordEmphasis => "bold/underline changed words inside a line",
            Setting::ContextFold => "unchanged lines kept around a change (0 = off)",
            Setting::InlineBlame => "show the last author beside each line",
            Setting::GraphStyle => "compact rounded lanes, or diagonal connectors",
        }
    }

    pub fn value(self, config: &Config) -> &'static str {
        match self {
            Setting::DiffLayout => match config.diff_layout {
                DiffLayout::Split => "split",
                DiffLayout::Inline => "inline",
            },
            Setting::Color => match config.color {
                ColorMode::Auto => "auto",
                ColorMode::Always => "always",
                ColorMode::Never => "never",
            },
            Setting::Theme => config.theme.name(),
            Setting::Mode => config.mode.name(),
            Setting::Focus => match config.focus {
                FocusStyle::Border => "border",
                FocusStyle::Dim => "dim",
                FocusStyle::Wash => "wash",
            },
            Setting::ContextFold => match config.fold_context {
                0 => "off",
                3 => "3",
                5 => "5",
                _ => "10",
            },
            Setting::GraphStyle => config.graph_style.label(),
            Setting::Syntax
            | Setting::Watch
            | Setting::Minimap
            | Setting::Colorblind
            | Setting::WordEmphasis
            | Setting::InlineBlame => {
                let on = match self {
                    Setting::Syntax => config.syntax,
                    Setting::Watch => config.watch,
                    Setting::Minimap => config.minimap,
                    Setting::WordEmphasis => config.word_emphasis,
                    Setting::InlineBlame => config.inline_blame,
                    _ => config.colorblind,
                };
                if on { "on" } else { "off" }
            }
        }
    }

    /// Move to the next value, wrapping. `true` when anything changed.
    pub fn next(self, config: &mut Config) -> bool {
        match self {
            Setting::DiffLayout => config.diff_layout = config.diff_layout.next(),
            Setting::Color => {
                config.color = match config.color {
                    ColorMode::Auto => ColorMode::Always,
                    ColorMode::Always => ColorMode::Never,
                    ColorMode::Never => ColorMode::Auto,
                }
            }
            Setting::Theme => config.theme = config.theme.next(),
            Setting::Mode => config.mode = config.mode.next(),
            Setting::Syntax => config.syntax = !config.syntax,
            Setting::Watch => config.watch = !config.watch,
            Setting::Minimap => config.minimap = !config.minimap,
            Setting::Colorblind => config.colorblind = !config.colorblind,
            Setting::Focus => {
                config.focus = match config.focus {
                    FocusStyle::Border => FocusStyle::Dim,
                    FocusStyle::Dim => FocusStyle::Wash,
                    FocusStyle::Wash => FocusStyle::Border,
                }
            }
            Setting::WordEmphasis => config.word_emphasis = !config.word_emphasis,
            Setting::InlineBlame => config.inline_blame = !config.inline_blame,
            Setting::ContextFold => {
                config.fold_context = match config.fold_context {
                    0 => 3,
                    3 => 5,
                    5 => 10,
                    _ => 0,
                }
            }
            Setting::GraphStyle => config.graph_style = config.graph_style.next(),
        }
        true
    }

    /// Move to the previous value. Plain booleans toggle, which is to say the
    /// same thing.
    pub fn previous(self, config: &mut Config) -> bool {
        match self {
            Setting::Color | Setting::Focus | Setting::Mode => {
                // Three values: cycling backwards is two forward steps.
                self.next(config);
                self.next(config);
                true
            }
            Setting::Theme => {
                // Seven families: six forward steps is one step back.
                for _ in 0..(ThemeFamily::ALL.len() - 1) {
                    self.next(config);
                }
                true
            }
            Setting::ContextFold => {
                for _ in 0..3 {
                    self.next(config);
                }
                true
            }
            Setting::GraphStyle => {
                self.next(config);
                true
            }
            _ => self.next(config),
        }
    }
}

/// Where the settings live, in the order that decides it.
pub fn path(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = explicit {
        return Some(path.to_path_buf());
    }
    if let Some(path) = std::env::var_os("GIT_DIFF_CONFIG")
        && !path.is_empty()
    {
        return Some(PathBuf::from(path));
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".config"))
        })?;
    Some(base.join("git-diff").join("config.toml"))
}

/// Read the file, or the defaults. The second value is a warning worth showing
/// the user once — never a reason to refuse to start.
pub fn load(explicit: Option<&Path>) -> (Config, Option<String>) {
    let Some(path) = path(explicit) else {
        return (Config::default(), None);
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => match toml::from_str::<Config>(&text) {
            Ok(mut config) => {
                config.migrate();
                (config, None)
            }
            Err(err) => (
                Config::default(),
                Some(format!(
                    "{} is not valid settings ({}) — using defaults",
                    path.display(),
                    first_line(&err.to_string())
                )),
            ),
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (Config::default(), None),
        Err(err) => (
            Config::default(),
            Some(format!(
                "cannot read {} ({err}) — using defaults",
                path.display()
            )),
        ),
    }
}

/// Write the file, creating the directory if this is the first save.
pub fn save(explicit: Option<&Path>, config: &Config) -> Result<PathBuf, String> {
    let Some(path) = path(explicit) else {
        return Err("no config directory (set HOME or XDG_CONFIG_HOME)".to_owned());
    };
    let text = toml::to_string_pretty(config)
        .map_err(|err| format!("cannot render settings ({})", first_line(&err.to_string())))?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {} ({err})", parent.display()))?;
    }
    // Write beside the target and rename, so a crash mid-write cannot leave a
    // half a file that the next start would refuse. The pid keeps two instances
    // from sharing one temporary name.
    let temporary = path.with_extension(format!("toml.tmp.{}", std::process::id()));
    std::fs::write(&temporary, text)
        .map_err(|err| format!("cannot write {} ({err})", temporary.display()))?;
    std::fs::rename(&temporary, &path)
        .map_err(|err| format!("cannot replace {} ({err})", path.display()))?;
    Ok(path.to_path_buf())
}

/// TOML errors are multi-line; the footer has one line.
fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("git-diff-config-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir.join("config.toml")
    }

    #[test]
    fn defaults_round_trip_through_a_file() {
        let path = temp("round-trip");
        let config = Config {
            diff_layout: DiffLayout::Inline,
            color: ColorMode::Never,
            syntax: false,
            ..Config::default()
        };
        save(Some(&path), &config).expect("save");
        let (loaded, warning) = load(Some(&path));
        assert_eq!(warning, None);
        assert_eq!(loaded, config);
    }

    #[test]
    fn a_missing_file_is_the_defaults_and_not_a_warning() {
        let path = temp("missing");
        let (config, warning) = load(Some(&path));
        assert_eq!(config, Config::default());
        assert_eq!(warning, None);
    }

    #[test]
    fn a_broken_file_warns_once_and_falls_back() {
        let path = temp("broken");
        std::fs::write(&path, "diff_layout = \"sideways\"\n").expect("write");
        let (config, warning) = load(Some(&path));
        assert_eq!(config, Config::default());
        let warning = warning.expect("a broken file should say so");
        assert!(
            warning.contains("not valid settings"),
            "unexpected warning: {warning}"
        );
        assert!(
            !warning.contains('\n'),
            "the warning must fit one footer line: {warning:?}"
        );
    }

    #[test]
    fn unknown_keys_are_ignored_so_an_old_build_can_read_a_new_file() {
        let path = temp("unknown");
        // `layout` is a removed tree/flat switch: old files carrying it must
        // still load cleanly, with the default flat behaviour.
        std::fs::write(&path, "layout = \"tree\"\nfrom_the_future = 1\n").expect("write");
        let (config, warning) = load(Some(&path));
        assert_eq!(warning, None);
        assert_eq!(config, Config::default());
    }

    #[test]
    fn cycling_reaches_every_value_and_comes_back() {
        let mut config = Config::default();
        assert_eq!(Setting::Color.value(&config), "auto");
        Setting::Color.next(&mut config);
        assert_eq!(Setting::Color.value(&config), "always");
        Setting::Color.next(&mut config);
        assert_eq!(Setting::Color.value(&config), "never");
        Setting::Color.next(&mut config);
        assert_eq!(Setting::Color.value(&config), "auto");

        Setting::DiffLayout.next(&mut config);
        assert_eq!(Setting::DiffLayout.value(&config), "inline");
        Setting::DiffLayout.previous(&mut config);
        assert_eq!(Setting::DiffLayout.value(&config), "split");

        Setting::Syntax.next(&mut config);
        assert_eq!(Setting::Syntax.value(&config), "off");
        Setting::Watch.next(&mut config);
        assert_eq!(Setting::Watch.value(&config), "off");
        assert_eq!(Setting::Colorblind.value(&config), "off");
        Setting::Colorblind.next(&mut config);
        assert_eq!(Setting::Colorblind.value(&config), "on");
        Setting::Colorblind.previous(&mut config);
        assert_eq!(Setting::Colorblind.value(&config), "off");

        assert_eq!(Setting::Theme.value(&config), "terminal");
        Setting::Theme.next(&mut config);
        assert_eq!(Setting::Theme.value(&config), "vscode");
        Setting::Theme.previous(&mut config);
        assert_eq!(Setting::Theme.value(&config), "terminal");
        Setting::Mode.next(&mut config);
        assert_eq!(Setting::Mode.value(&config), "dark");
        Setting::Mode.next(&mut config);
        assert_eq!(Setting::Mode.value(&config), "light");
        Setting::Mode.next(&mut config);
        assert_eq!(Setting::Mode.value(&config), "auto");
        Setting::Mode.previous(&mut config);
        assert_eq!(Setting::Mode.value(&config), "light");
    }

    #[test]
    fn legacy_palette_setting_migrates_to_theme_and_mode() {
        let path = temp("legacy-palette");
        std::fs::write(&path, "palette = \"light\"\n").expect("write");
        let (loaded, warning) = load(Some(&path));
        assert_eq!(warning, None);
        assert_eq!(loaded.theme, ThemeFamily::Vscode);
        assert_eq!(loaded.mode, ThemeMode::Light);
        assert_eq!(loaded.legacy_palette, None);
        // Saving writes the new keys, not the old palette field.
        save(Some(&path), &loaded).expect("save");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("theme = \"vscode\""), "{text}");
        assert!(text.contains("mode = \"light\""), "{text}");
        assert!(!text.contains("palette"), "{text}");

        std::fs::write(&path, "palette = \"terminal\"\n").expect("write");
        let (loaded, _) = load(Some(&path));
        assert_eq!(loaded.theme, ThemeFamily::Terminal);
    }

    #[test]
    fn the_environment_names_the_file_when_no_flag_does() {
        let explicit = Path::new("/tmp/explicit.toml");
        assert_eq!(path(Some(explicit)), Some(explicit.to_path_buf()));
        // Without an override the path ends in git-diff/config.toml.
        if let Some(default) = path(None) {
            assert!(
                default.ends_with("git-diff/config.toml"),
                "unexpected default path: {}",
                default.display()
            );
        }
    }
}
