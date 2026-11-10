use std::path::PathBuf;

use clap::{Parser, ValueEnum};

/// How the worktree is grouped for display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Layout {
    /// One flat list, grouped by stage (staged / changes / conflicts / untracked).
    Flat,
    /// Directory hierarchy (M1; accepted now so scripts can pass it).
    Tree,
}

/// Colour policy, `git --color` style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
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

    /// Initial layout.
    #[arg(long, value_enum, default_value = "flat")]
    pub layout: Layout,

    /// Colour policy.
    #[arg(long, value_enum, default_value = "auto")]
    pub color: ColorMode,

    /// Never run the syntax pass, even in a build that has it.
    #[arg(long)]
    pub no_syntax: bool,
}

impl Cli {
    /// Tokens passed to `--keys`, in order. Unknown tokens are skipped by the
    /// caller with a warning rather than aborting the render.
    pub fn key_tokens(&self) -> Vec<String> {
        split_keys(self.keys.as_deref().unwrap_or_default())
    }
}

/// Split `--keys` on commas, ignoring empty fields so `"j,,l"` and a trailing
/// comma both work.
pub fn split_keys(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::split_keys;

    #[test]
    fn splits_and_drops_empty_fields() {
        assert_eq!(split_keys("j,, l ,"), vec!["j", "l"]);
        assert!(split_keys("").is_empty());
    }
}
