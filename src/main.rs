use std::process::ExitCode;

use clap::Parser;
use git_diff::cli::Cli;

fn main() -> ExitCode {
    let cli = Cli::parse();
    match git_diff::run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            // Errors go to stderr, never into the TUI: by the time we get here
            // the guard has restored the terminal.
            eprintln!("git-diff: {err}");
            ExitCode::FAILURE
        }
    }
}
