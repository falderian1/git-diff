use std::path::PathBuf;

use clap::{Parser, ValueEnum};
use serde::{Deserialize, Serialize};

/// How the pane that owns the keys is marked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FocusStyle {
    /// A full rule around the active pane, with corners at each end.
    Border,
    /// The inactive pane drops back in contrast.
    #[default]
    Dim,
    /// The active pane gets a soft background wash.
    Wash,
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

    /// Frame size for --frame, written as WIDTHxHEIGHT (default 120x40).
    #[arg(long, value_name = "WxH", requires = "frame", value_parser = parse_size)]
    pub size: Option<(u16, u16)>,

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

    /// Print the selected unified diff as plain text and exit.
    #[arg(long)]
    pub plain_diff: bool,
}

fn parse_size(raw: &str) -> Result<(u16, u16), String> {
    let (width, height) = raw
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("expected WIDTHxHEIGHT, got {raw:?}"))?;
    let width = width
        .parse::<u16>()
        .map_err(|_| format!("invalid frame width in {raw:?}"))?;
    let height = height
        .parse::<u16>()
        .map_err(|_| format!("invalid frame height in {raw:?}"))?;
    if !(20..=400).contains(&width) || !(8..=200).contains(&height) {
        return Err(format!(
            "frame size {width}x{height} out of range (width 20-400, height 8-200)"
        ));
    }
    Ok((width, height))
}

impl Cli {
    /// Pixel-free frame size for `--frame`, falling back to the legacy default.
    pub fn frame_size(&self) -> (u16, u16) {
        self.size.unwrap_or((crate::FRAME_WIDTH, crate::FRAME_HEIGHT))
    }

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

    #[test]
    fn frame_size_flag_parses_and_bounds() {
        use clap::Parser as _;
        let cli = Cli::try_parse_from(["git-diff", "--frame", "--size", "80x24"]).unwrap();
        assert_eq!(cli.frame_size(), (80, 24));
        assert!(Cli::try_parse_from(["git-diff", "--size", "80x24"]).is_err());
        assert!(Cli::try_parse_from(["git-diff", "--frame", "--size", "10x24"]).is_err());
        assert!(Cli::try_parse_from(["git-diff", "--frame", "--size", "nope"]).is_err());
    }
}
