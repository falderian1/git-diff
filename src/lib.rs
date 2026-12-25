//! `git-diff`: a VS Code-style Git SCM in the terminal.
//!
//! The binary is a thin shell around this library so the same code path can be
//! driven headlessly (`--frame`) and interactively.

pub mod app;
pub mod branches;
pub mod cli;
pub mod config;
pub mod diff;
pub mod diagnostics;
pub mod editor;
pub mod git;
#[cfg(feature = "gui")]
pub mod gui;
pub mod history;
pub mod merge;
pub mod session;
pub mod stash;
pub mod syntax;
pub mod term;
pub mod ui;

use std::error::Error;
use std::io::{self, Write};
use std::time::Duration;

use ratatui::Terminal;
use ratatui::backend::{CrosstermBackend, TestBackend};
use ratatui::buffer::Buffer;

pub use crate::app::App;

use crate::cli::Cli;
use crate::git::Repo;
use crate::term::TerminalGuard;

/// Fixed frame geometry for `--frame`. Wide enough for a full SCM sidebar,
/// tall enough to see every section of a busy worktree; identical on every
/// machine so snapshot frames are stable.
pub const FRAME_WIDTH: u16 = 120;
pub const FRAME_HEIGHT: u16 = 40;

/// Find the repository to open: the requested path when it is inside a repo,
/// otherwise the last repository this profile opened (unless `--no-config` or
/// `--frame` asks for a pure, file-free run).
pub fn resolve_repo(cli: &Cli) -> Result<Repo, git::repo::RepoError> {
    match Repo::discover(&cli.path) {
        Ok(repo) => Ok(repo),
        Err(err) => {
            if cli.no_config || cli.frame {
                return Err(err);
            }
            let Some(last) = session::load_recent(cli.config.as_deref())
                .into_iter()
                .next()
            else {
                return Err(err);
            };
            Repo::discover(&last).map_err(|_| err)
        }
    }
}

pub fn run(cli: Cli) -> Result<(), Box<dyn Error>> {
    let repo = resolve_repo(&cli)?;
    if cli.plain_diff {
        let rendered = render_plain_diff(&cli, repo)?;
        let mut stdout = io::stdout().lock();
        write!(stdout, "{rendered}")?;
        stdout.flush()?;
        if !rendered.ends_with('\n') {
            writeln!(stdout)?;
        }
        Ok(())
    } else if cli.frame {
        let rendered = render_frame(&cli, repo)?;
        let mut stdout = io::stdout().lock();
        writeln!(stdout, "{rendered}")?;
        stdout.flush()?;
        Ok(())
    } else {
        run_tui(&cli, repo)
    }
}

/// Print the selected file's unified diff without colour, gutters or TUI
/// chrome. Useful for screen readers, pipes and copy/paste.
pub fn render_plain_diff(cli: &Cli, repo: Repo) -> Result<String, Box<dyn Error>> {
    let mut app = App::new(repo, cli)?;
    app.synchronous = true;
    app.welcome = false;
    app.select_first_entry();
    let _ = app.tick();
    if app.diff.is_none() {
        app.handle_key(term::input::key_from_token("enter").expect("enter token"));
    }
    app.plain_diff_text().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "no diff to show for the selected file (working tree clean?)",
        )
        .into()
    })
}

/// The interactive path needs a real terminal on both ends; failing here with a
/// sentence beats the raw `os error 6` crossterm would otherwise produce.
fn require_terminal() -> Result<(), Box<dyn Error>> {
    use std::io::IsTerminal;

    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::new(
            io::ErrorKind::NotConnected,
            "git-diff needs an interactive terminal (stdin and stdout must be a tty); \
             use --frame to render one frame headlessly",
        )
        .into());
    }
    Ok(())
}

/// Build the app, replay `--keys`, render one frame, and return it as text.
///
/// No pty, no raw mode: this is what the snapshot tests and the `--frame`
/// smoke check use. Keys that would quit stop the replay — the frame still
/// renders, so `--keys "ctrl-c"` documents the quit path instead of producing
/// empty output.
pub fn render_frame(cli: &Cli, repo: Repo) -> Result<String, Box<dyn Error>> {
    let mut app = App::new(repo, cli)?;
    for token in cli.key_tokens() {
        match term::input::key_from_token(&token) {
            Some(key) => {
                app.handle_key(key);
                if app.should_quit {
                    break;
                }
            }
            None => eprintln!("git-diff: ignoring unknown --keys token {token:?}"),
        }
    }

    let (width, height) = cli.frame_size();
    let mut terminal = Terminal::new(TestBackend::new(width, height))?;
    terminal.draw(|frame| ui::draw(frame, &mut app))?;
    Ok(buffer_text(terminal.backend().buffer()))
}

fn run_tui(cli: &Cli, repo: Repo) -> Result<(), Box<dyn Error>> {
    require_terminal()?;
    let mut app = App::new(repo, cli)?;
    // crossterm strips colour globally when NO_COLOR is set, even though the
    // app's own policy (`--color always`) resolved the depth as colour-capable.
    // Push the resolved policy down before the first draw.
    crossterm::style::force_color_output(app.depth != term::theme::ColorDepth::Mono);
    let mut guard = TerminalGuard::enter()?;

    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;

    // Draw once, then only when something changed: an idle SCM must not burn a
    // core repainting identical frames.
    terminal.draw(|frame| ui::draw(frame, &mut app))?;

    while !app.should_quit {
        let mut dirty = false;
        match term::input::poll(Duration::from_millis(150))? {
            Some(term::input::Input::Key(key)) => {
                app.handle_key(key);
                dirty = true;
            }
            Some(term::input::Input::Mouse(mouse)) => {
                dirty = app.handle_mouse(mouse);
            }
            Some(term::input::Input::Resize(_, _)) => {
                terminal.clear()?;
                dirty = true;
            }
            None => {}
        }

        if app.should_quit {
            break;
        }

        // A push or a fetch that needs a password cannot be answered through a
        // pipe. Hand the terminal to git, then take it back: the alternate
        // screen comes down so git's prompt is legible, and the frame is
        // repainted from scratch afterwards.
        if let Some(request) = app.take_passthrough() {
            terminal.draw(|frame| ui::draw(frame, &mut app))?;
            let result = match guard.suspend() {
                Ok(()) => git::sync::run_attached(&app.repo, &request),
                Err(err) => Err(format!("could not leave the alternate screen: {err}")),
            };
            guard.resume()?;
            terminal.clear()?;
            app.after_passthrough(result);
            dirty = true;
        }

        // The editor needs the same handover as git's password prompt: the
        // alternate screen comes down so the file is readable, then the frame
        // is repainted from whatever the editor left behind.
        if let Some((program, args)) = app.take_editor() {
            terminal.draw(|frame| ui::draw(frame, &mut app))?;
            let result = match guard.suspend() {
                Ok(()) => run_editor(&program, &args),
                Err(err) => Err(format!("could not leave the alternate screen: {err}")),
            };
            guard.resume()?;
            terminal.clear()?;
            app.after_editor(result);
            dirty = true;
        }

        // Writes finish on the worker thread and the repository changes under
        // us; both arrive here, never in the middle of a draw.
        dirty |= app.tick();

        if dirty {
            terminal.draw(|frame| ui::draw(frame, &mut app))?;
        }
    }

    app.save_session();
    Ok(())
}

/// Run the user's editor with the terminal, and wait for it. No shell: the
/// program and its arguments are exactly what `editor::argv` built.
fn run_editor(program: &str, args: &[String]) -> Result<String, String> {
    let status = std::process::Command::new(program)
        .args(args)
        .status()
        .map_err(|err| format!("could not run {program}: {err}"))?;
    if status.success() {
        Ok(String::new())
    } else {
        Err(format!(
            "{program} exited with {}",
            status
                .code()
                .map(|code| code.to_string())
                .unwrap_or_else(|| "a signal".to_owned())
        ))
    }
}

/// Flatten a rendered buffer into text, one line per row, trailing blanks
/// trimmed. Style is dropped on purpose: snapshots must not depend on the
/// colour depth of the machine that generated them.
fn buffer_text(buffer: &Buffer) -> String {
    let area = buffer.area;
    let mut text = String::with_capacity((area.width as usize + 1) * area.height as usize);

    for y in 0..area.height {
        let mut line = String::with_capacity(area.width as usize);
        for x in 0..area.width {
            if let Some(cell) = buffer.cell((x, y)) {
                line.push_str(cell.symbol());
            }
        }
        text.push_str(line.trim_end());
        if y + 1 < area.height {
            text.push('\n');
        }
    }

    text
}
