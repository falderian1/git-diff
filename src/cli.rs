use std::path::PathBuf;

use clap::{Parser, ValueEnum};
use serde::{Deserialize, Serialize};

/// How the worktree is grouped for display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    /// One flat list, grouped by stage (staged / changes / conflicts / untracked).
    Flat,
    /// Directory hierarchy: folders fold, and staging a folder stages what is
    /// under it.
    Tree,
}

/// How the changes pane arranges its file lists around the patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum WorktreeStructure {
    /// One file list beside the patch, as before.
    #[default]
    Classic,
    /// Buckets in a narrow rail; the list shows only the chosen bucket.
    SectionRail,
    /// File chips in a band above a full-width patch.
    HorizontalBand,
    /// Two permanent lists — unstaged above, staged below — one cursor.
    StackedWorkbench,
}

/// How the header and footer present places and status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Chrome {
    /// Ruled manifest with every place, its digit and its count.
    #[default]
    Ledger,
    /// Path ending in the current place, followed by the full switcher.
    Breadcrumb,
    /// Five pressed keycaps with counts.
    #[serde(rename = "signal-deck")]
    SignalDeck,
}

/// How the header, body and footer are held apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FrameStyle {
    /// No air and no rule: the three regions touch, as they used to.
    Tight,
    /// One dim rule between regions, with no blank row.
    #[value(name = "line")]
    #[serde(rename = "line")]
    Hairline,
    /// A blank row of air, then a dim rule.
    #[default]
    #[value(name = "air")]
    #[serde(rename = "air")]
    Spaced,
    /// A blank row of air, then a heavy accented rule.
    Heavy,
}

/// Colour policy, `git --color` style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorMode {
    /// Detect from `NO_COLOR`, `COLORTERM` and `TERM`.
    Auto,
    /// Force the best the terminal advertises.
    Always,
    /// Monochrome: no colour, no reverse video.
    Never,
}

#[derive(Debug, Parser)]
#[command(
    name = "git-diff",
    version,
    about = "VS Code-style Git SCM in the terminal",
    long_about = None
)]
pub struct Cli {
    /// Repository path (defaults to the current directory).
    #[arg(value_name = "PATH", default_value = ".")]
    pub path: PathBuf,

    /// Render a single frame headlessly, print it, and exit.
    ///
    /// Intended for tests, screenshots and bug reports: it needs no pty, so it
    /// works over a pipe and in CI, where there is none.
    #[arg(long)]
    pub frame: bool,

    /// Keys to replay before rendering --frame, comma separated.
    ///
    /// Accepts single characters plus `space`, `enter`, `esc`, `tab`, `up`,
    /// `down`, `left`, `right`, `home`, `end`, `pageup`, `pagedown`, and any of
    /// those prefixed with `ctrl-` (e.g. `j,j,space,ctrl-c`).
    #[arg(long, value_name = "KEYS", requires = "frame")]
    pub keys: Option<String>,

    /// Initial layout, overriding the settings file.
    #[arg(long, value_enum, value_name = "LAYOUT")]
    pub layout: Option<Layout>,

    /// Worktree structure, overriding the settings file.
    #[arg(long, value_enum, value_name = "STRUCTURE")]
    pub structure: Option<WorktreeStructure>,

    /// Header and footer chrome, overriding the settings file.
    #[arg(long, value_enum, value_name = "CHROME")]
    pub chrome: Option<Chrome>,

    /// Separator style between header, body and footer.
    #[arg(long, value_enum, value_name = "STYLE")]
    pub frame_style: Option<FrameStyle>,

    /// Colour policy, overriding the settings file.
    #[arg(long, value_enum, value_name = "WHEN")]
    pub color: Option<ColorMode>,

    /// Never run the syntax pass, even in a build that has it.
    #[arg(long)]
    pub no_syntax: bool,

    /// Settings file to read and write (default: `$XDG_CONFIG_HOME/git-diff/config.toml`).
    #[arg(long, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Ignore the settings file: flags and defaults only, and nothing is written.
    #[arg(long)]
    pub no_config: bool,
}

impl Cli {
    /// Tokens passed to `--keys`, in order. Unknown tokens are skipped by the
    /// caller with a warning rather than aborting the render.
    pub fn key_tokens(&self) -> Vec<String> {
        Cli::split_keys(self.keys.as_deref().unwrap_or_default())
    }

    /// Split `--keys` on commas, ignoring empty fields so `"j,,l"` and a
    /// trailing comma both work.
    pub fn split_keys(raw: &str) -> Vec<String> {
        raw.split(',')
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .map(str::to_owned)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::Cli;

    #[test]
    fn splits_and_drops_empty_fields() {
        assert_eq!(Cli::split_keys("j,, l ,"), vec!["j", "l"]);
        assert!(Cli::split_keys("").is_empty());
    }
}
