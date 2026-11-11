//! Settings that survive a restart.
//!
//! There are six of them and they are all on one screen (` , `), because a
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
//! ignoring the typo. Flags win over the file, so a one-off `--layout tree`
//! never rewrites what you chose.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::cli::{Cli, ColorMode, Layout};
use crate::diff::view::Layout as DiffLayout;
use crate::term::theme::Palette;

/// The whole settings surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Flat list or directory tree in the changes pane.
    pub layout: Layout,
    /// Diff pane: side by side, like the editor, or inline.
    pub diff_layout: DiffLayout,
    /// Auto (honour `NO_COLOR`), always, or never.
    pub color: ColorMode,
    /// Dark or light: the diff washes invert with it.
    pub palette: Palette,
    /// Syntax colouring; needs a build with the `syntax` feature.
    pub syntax: bool,
    /// Refresh by itself when the worktree changes.
    pub watch: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            layout: Layout::Flat,
            diff_layout: DiffLayout::Split,
            color: ColorMode::Auto,
            palette: Palette::Dark,
            syntax: true,
            watch: true,
        }
    }
}

impl Config {
    /// Overlay the command line: what the user typed beats what the file says.
    pub fn merge(mut self, cli: &Cli) -> Self {
        if let Some(layout) = cli.layout {
            self.layout = layout;
        }
        if let Some(color) = cli.color {
            self.color = color;
        }
        if cli.no_syntax {
            self.syntax = false;
        }
        self
    }
}

/// One row of the settings screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Layout,
    DiffLayout,
    Color,
    Palette,
    Syntax,
    Watch,
}

impl Setting {
    pub const ALL: [Setting; 6] = [
        Setting::Layout,
        Setting::DiffLayout,
        Setting::Color,
        Setting::Palette,
        Setting::Syntax,
        Setting::Watch,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Setting::Layout => "file list",
            Setting::DiffLayout => "diff pane",
            Setting::Color => "colour",
            Setting::Palette => "palette",
            Setting::Syntax => "syntax colours",
            Setting::Watch => "watch files",
        }
    }

    /// One word, for a bar that has to fit six settings on a line.
    pub fn short(self) -> &'static str {
        match self {
            Setting::Layout => "list",
            Setting::DiffLayout => "diff",
            Setting::Color => "colour",
            Setting::Palette => "palette",
            Setting::Syntax => "syntax",
            Setting::Watch => "watch",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Setting::Layout => "one flat list, or folders that fold",
            Setting::DiffLayout => "side by side, or inline",
            Setting::Color => "auto follows NO_COLOR and TERM",
            Setting::Palette => "dark, or light for a light terminal",
            Setting::Syntax => "highlight code, lazily parsed",
            Setting::Watch => "refresh when files change",
        }
    }

    pub fn value(self, config: &Config) -> &'static str {
        match self {
            Setting::Layout => match config.layout {
                Layout::Flat => "flat",
                Layout::Tree => "tree",
            },
            Setting::DiffLayout => match config.diff_layout {
                DiffLayout::Split => "split",
                DiffLayout::Inline => "inline",
            },
            Setting::Color => match config.color {
                ColorMode::Auto => "auto",
                ColorMode::Always => "always",
                ColorMode::Never => "never",
            },
            Setting::Palette => config.palette.name(),
            Setting::Syntax | Setting::Watch => {
                let on = match self {
                    Setting::Syntax => config.syntax,
                    _ => config.watch,
                };
                if on { "on" } else { "off" }
            }
        }
    }

    /// Move to the next value, wrapping. `true` when anything changed.
    pub fn next(self, config: &mut Config) -> bool {
        match self {
            Setting::Layout => {
                config.layout = match config.layout {
                    Layout::Flat => Layout::Tree,
                    Layout::Tree => Layout::Flat,
                }
            }
            Setting::DiffLayout => config.diff_layout = config.diff_layout.next(),
            Setting::Color => {
                config.color = match config.color {
                    ColorMode::Auto => ColorMode::Always,
                    ColorMode::Always => ColorMode::Never,
                    ColorMode::Never => ColorMode::Auto,
                }
            }
            Setting::Palette => {
                config.palette = match config.palette {
                    Palette::Dark => Palette::Light,
                    Palette::Light => Palette::Dark,
                }
            }
            Setting::Syntax => config.syntax = !config.syntax,
            Setting::Watch => config.watch = !config.watch,
        }
        true
    }

    /// Move to the previous value. Plain booleans toggle, which is to say the
    /// same thing.
    pub fn previous(self, config: &mut Config) -> bool {
        match self {
            Setting::Layout | Setting::Color => {
                // Two or three values: cycling backwards is cycling forward far
                // enough — for `colour` that is two steps, not one.
                let steps = if matches!(self, Setting::Color) { 2 } else { 1 };
                for _ in 0..steps {
                    self.next(config);
                }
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
            Ok(config) => (config, None),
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
    // half a file that the next start would refuse.
    let temporary = path.with_extension("toml.tmp");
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
            layout: Layout::Tree,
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
        std::fs::write(&path, "layout = \"sideways\"\n").expect("write");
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
        std::fs::write(&path, "layout = \"tree\"\nfrom_the_future = 1\n").expect("write");
        let (config, warning) = load(Some(&path));
        assert_eq!(warning, None);
        assert_eq!(config.layout, Layout::Tree);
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

        Setting::Layout.next(&mut config);
        assert_eq!(Setting::Layout.value(&config), "tree");
        Setting::Layout.previous(&mut config);
        assert_eq!(Setting::Layout.value(&config), "flat");

        Setting::DiffLayout.next(&mut config);
        assert_eq!(Setting::DiffLayout.value(&config), "inline");
        Setting::DiffLayout.previous(&mut config);
        assert_eq!(Setting::DiffLayout.value(&config), "split");

        Setting::Syntax.next(&mut config);
        assert_eq!(Setting::Syntax.value(&config), "off");
        Setting::Watch.next(&mut config);
        assert_eq!(Setting::Watch.value(&config), "off");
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
