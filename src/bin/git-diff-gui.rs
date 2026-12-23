use std::path::PathBuf;

use clap::Parser;
use git_diff::gui::run_gui;

#[derive(Debug, Parser)]
#[command(
    name = "git-diff-gui",
    version,
    about = "Native GitLab-style GUI for git-diff"
)]
struct Args {
    /// Repository path (defaults to the current directory).
    #[arg(value_name = "PATH", default_value = ".")]
    path: PathBuf,
}

fn main() -> eframe::Result {
    let args = Args::parse();
    run_gui(args.path)
}
