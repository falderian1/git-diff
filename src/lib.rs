//! `git-diff`: a VS Code-style Git SCM in the terminal.
//!
//! The binary is a thin shell around this library so the same code path can be
//! driven headlessly (`--frame`) and interactively.

pub mod app;
pub mod branches;
pub mod cli;
pub mod config;
pub mod diff;
pub mod editor;
pub mod git;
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
    let target = cli.repo.as_deref().unwrap_or(&cli.path);
    if let Some(url) = &cli.clone_url {
        git_init_or_clone::clone(url, target)?;
        return Repo::discover(target);
    }
    if cli.init {
        git_init_or_clone::init(target)?;
        return Repo::discover(target);
    }
    match Repo::discover(target) {
        Ok(repo) => Ok(repo),
        Err(err) => {
            if cli.no_config || cli.frame || cli.json {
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

/// One-shot repository creation for `--init` and `--clone`.
mod git_init_or_clone {
    use std::path::Path;
    use std::process::Command;

    use crate::git::exec::GitError;
    use crate::git::repo::RepoError;

    fn run(argv: Vec<String>, cwd: Option<&Path>) -> Result<(), RepoError> {
        let mut command = Command::new("git");
        command.args(&argv);
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        command
            .env("LC_ALL", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_PAGER", "cat")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE");
        let output = command.output().map_err(|source| {
            RepoError::Git(GitError::Spawn {
                argv: argv.clone(),
                source,
            })
        })?;
        if output.status.success() {
            Ok(())
        } else {
            Err(RepoError::Git(GitError::Exit {
                argv,
                code: output.status.code(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            }))
        }
    }

    pub fn init(path: &Path) -> Result<(), RepoError> {
        run(
            vec![
                "init".to_owned(),
                "-q".to_owned(),
                path.to_string_lossy().into_owned(),
            ],
            None,
        )
    }

    pub fn clone(url: &str, path: &Path) -> Result<(), RepoError> {
        if url.starts_with('-') {
            return Err(RepoError::Git(GitError::Spawn {
                argv: vec!["clone".to_owned(), url.to_owned()],
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "refusing clone URL that starts with '-'",
                ),
            }));
        }
        run(
            vec![
                "clone".to_owned(),
                "--".to_owned(),
                url.to_owned(),
                path.to_string_lossy().into_owned(),
            ],
            None,
        )
    }
}

pub fn run(cli: Cli) -> Result<(), Box<dyn Error>> {
    let repo = resolve_repo(&cli)?;
    if cli.json {
        let rendered = render_json(&cli, repo)?;
        let mut stdout = io::stdout().lock();
        writeln!(stdout, "{rendered}")?;
        stdout.flush()?;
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
    replay_keys(&mut app, cli);

    let mut terminal = Terminal::new(TestBackend::new(FRAME_WIDTH, FRAME_HEIGHT))?;
    terminal.draw(|frame| ui::draw(frame, &mut app))?;
    Ok(buffer_text(terminal.backend().buffer()))
}

/// Build the app, replay `--keys`, and serialize its current state as JSON.
///
/// The JSON shape is intentionally plain data: repository facts, the file
/// list, history, refs, stash and conflict state. Nothing here is terminal
/// specific, so scripts can read it without asking for a pty.
pub fn render_json(cli: &Cli, repo: Repo) -> Result<String, Box<dyn Error>> {
    let mut app = App::new(repo, cli)?;
    replay_keys(&mut app, cli);
    let head = match &app.snapshot.head {
        git::status::Head::Branch(name) => serde_json::json!({
            "kind": "branch", "name": name, "detached": false, "unborn": false
        }),
        git::status::Head::Detached(oid) => serde_json::json!({
            "kind": "detached", "oid": oid, "detached": true, "unborn": false
        }),
        git::status::Head::Unborn(name) => serde_json::json!({
            "kind": "unborn", "name": name, "detached": false, "unborn": true
        }),
    };
    let changes: Vec<serde_json::Value> = app
        .snapshot
        .entries
        .iter()
        .map(|entry| {
            serde_json::json!({
                "path": entry.path,
                "orig_path": entry.orig_path,
                "kind": match entry.kind {
                    git::status::Kind::Tracked => "tracked",
                    git::status::Kind::Unmerged => "unmerged",
                    git::status::Kind::Untracked => "untracked",
                    git::status::Kind::Ignored => "ignored",
                },
                "index": entry.xy.0.to_string(),
                "worktree": entry.xy.1.to_string(),
                "staged": entry.staged(),
                "unstaged": entry.unstaged(),
                "status": entry.indicator().to_string(),
            })
        })
        .collect();
    let range = app.history.selected_range().and_then(|(start, end)| {
        let newest = app.history.commits.get(start)?;
        let oldest = app.history.commits.get(end)?;
        Some(serde_json::json!({
            "newest": newest.oid,
            "oldest": oldest.oid,
            "count": end.saturating_sub(start) + 1,
        }))
    });
    let history_commits: Vec<serde_json::Value> = app
        .history
        .commits
        .iter()
        .enumerate()
        .map(|(index, commit)| {
            serde_json::json!({
                "oid": commit.oid,
                "short": commit.short(),
                "parents": commit.parents,
                "author": commit.author,
                "email": commit.email,
                "time": commit.time,
                "subject": commit.subject,
                "refs": commit.refs,
                "stats": app.history.stats.get(index).map(|(added, removed)| {
                    serde_json::json!({"added": added, "removed": removed})
                }),
            })
        })
        .collect();
    let branches: Vec<serde_json::Value> = app
        .branches
        .refs
        .branches
        .iter()
        .map(|branch| {
            serde_json::json!({
                "name": branch.name,
                "oid": branch.oid,
                "head": branch.head,
                "upstream": branch.upstream,
                "ahead": branch.ahead,
                "behind": branch.behind,
                "gone": branch.gone,
            })
        })
        .collect();
    let remotes: Vec<serde_json::Value> = app
        .branches
        .refs
        .remotes
        .iter()
        .map(|remote| {
            serde_json::json!({
                "name": remote.name,
                "remote": remote.remote,
                "branch": remote.branch,
                "oid": remote.oid,
                "head": remote.is_head,
                "tracked": remote.tracked,
            })
        })
        .collect();
    let tags: Vec<serde_json::Value> = app
        .branches
        .refs
        .tags
        .iter()
        .map(|tag| {
            serde_json::json!({
                "name": tag.name,
                "oid": tag.oid,
                "message": tag.message,
            })
        })
        .collect();
    let stash: Vec<serde_json::Value> = app
        .stash
        .entries
        .iter()
        .map(|entry| {
            serde_json::json!({
                "reference": entry.reference,
                "index": entry.index,
                "oid": entry.oid,
                "subject": entry.subject,
                "time": entry.time,
                "branch": entry.branch,
                "stats": entry.stats.map(|(files, added, removed)| {
                    serde_json::json!({"files": files, "added": added, "removed": removed})
                }),
            })
        })
        .collect();
    let submodules: Vec<serde_json::Value> = app
        .submodules
        .iter()
        .map(|submodule| {
            serde_json::json!({
                "path": submodule.path,
                "oid": submodule.oid,
                "status": submodule.status.to_string(),
            })
        })
        .collect();
    let workspace_tabs: Vec<String> = app
        .workspace_tabs
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    let merge = app.resolver.as_ref().map(|resolver| {
        let choices: Vec<serde_json::Value> = resolver
            .recipe_choices()
            .iter()
            .map(|choice| serde_json::json!(choice.key()))
            .collect();
        serde_json::json!({
            "path": resolver.path,
            "unresolved": resolver.unresolved(),
            "choices": choices,
        })
    });
    let focus = match app.focus {
        app::Focus::Worktree => "worktree",
        app::Focus::Diff => "diff",
        app::Focus::Inspector => "inspector",
    };
    let value = serde_json::json!({
        "repo": {
            "name": app.repo_name,
            "path": app.repo.workdir().to_string_lossy(),
            "head": head,
            "branch": app.snapshot.head.branch_name(),
            "upstream": app.snapshot.upstream,
            "ahead": app.snapshot.ahead,
            "behind": app.snapshot.behind,
            "operation": app.operation.map(|op| op.label()),
            "ci": app.ci_status,
            "web_base": app.web_base,
        },
        "place": app.place.title(),
        "focus": focus,
        "counts": {
            "staged": app.counts.staged,
            "changes": app.counts.changes,
            "conflicts": app.counts.conflicts,
            "untracked": app.counts.untracked,
        },
        "changes": changes,
        "selected": app.selected_entry().map(|entry| entry.path.clone()),
        "history": {
            "selected": app.history.selected,
            "selected_commit": app.history.selected_commit().map(|commit| commit.oid.clone()),
            "range": range,
            "commits": history_commits,
        },
        "branches": branches,
        "remotes": remotes,
        "tags": tags,
        "stash": stash,
        "submodules": submodules,
        "workspace_tabs": workspace_tabs,
        "merge": merge,
        "notice": app.notice,
    });
    Ok(serde_json::to_string_pretty(&value)?)
}

fn replay_keys(app: &mut App, cli: &Cli) {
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
}

fn run_tui(cli: &Cli, repo: Repo) -> Result<(), Box<dyn Error>> {
    require_terminal()?;
    let mut app = App::new(repo, cli)?;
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
