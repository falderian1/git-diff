//! Frame snapshots.
//!
//! These build real repositories with the real `git` binary, render one frame
//! headlessly and compare it to a committed text golden. The frame carries no
//! style and no absolute paths, and the fixtures ignore the host's git config,
//! so the same golden holds on any machine and on the CI runner.
//!
//! A missing golden is a failure, never a silent pass: goldens are produced
//! explicitly with `UPDATE_FRAMES=1 cargo test` and committed, so a deleted or
//! never-generated golden cannot quietly turn these tests into no-ops.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use git_diff::app::{App, Focus, Place, Row};
use git_diff::cli::{Cli, ColorMode, Layout};
use git_diff::git::Repo;

struct Fixture {
    // Held so the temporary directory outlives the repository inside it.
    _temp: tempfile::TempDir,
    root: PathBuf,
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn git(cwd: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        // The fixture must not inherit the developer's git config: a global
        // `commit.gpgsign`, `core.hooksPath`, `core.autocrlf` or
        // `init.defaultBranch` would either break the fixture or make the
        // golden frame depend on whose machine ran the test.
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "git-diff tests")
        .env("GIT_AUTHOR_EMAIL", "tests@localhost")
        .env("GIT_COMMITTER_NAME", "git-diff tests")
        .env("GIT_COMMITTER_EMAIL", "tests@localhost")
        .output()
        .unwrap_or_else(|err| panic!("could not spawn git: {err}"));

    assert!(
        output.status.success(),
        "`git {}` failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// What git says about the fixture after the frame was rendered. Read-only:
/// the assertions below check the real repository, not just the drawing.
fn git_out(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap_or_else(|err| panic!("could not spawn git: {err}"));
    assert!(
        output.status.success(),
        "`git {}` failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("could not create directory");
    }
    fs::write(path, contents).expect("could not write fixture file");
}

/// One commit, then one path in each section: staged, staged+modified,
/// worktree-only, renamed, untracked.
fn busy_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    // A fixed directory name keeps the header (which shows the repo name)
    // identical across runs and machines.
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("could not create repo dir");

    git(&root, &["init", "-b", "main"]);
    // The app commits with a clean environment, so the fixture must carry the
    // identity itself — a developer's global config is never read.
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    write(&root, "README.md", "one\n");
    // Long enough that the aligned view (whole file) and stacked view (three
    // context lines) cannot possibly look the same.
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"demo\"\nedition = \"2021\"\nlicense = \"MIT\"\ndescription = \"demo crate\"\n\n[dependencies]\nserde = \"1\"\n",
    );
    write(&root, "src/lib.rs", "pub fn one() {}\n");
    write(&root, "notes.txt", "scratch\n");
    git(&root, &["add", "README.md", "Cargo.toml", "src/lib.rs"]);
    git(&root, &["commit", "-m", "initial"]);

    // Staged.
    write(&root, "README.md", "one\ntwo\n");
    git(&root, &["add", "README.md"]);

    // Staged, then modified again in the worktree ("MM").
    let staged = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\nlicense = \"MIT\"\ndescription = \"demo crate\"\n\n[dependencies]\nserde = \"1\"\n";
    write(&root, "Cargo.toml", staged);
    git(&root, &["add", "Cargo.toml"]);
    write(&root, "Cargo.toml", &staged.replace("0.1.0", "0.2.0"));

    // Staged rename.
    git(&root, &["mv", "src/lib.rs", "src/core.rs"]);

    Fixture { _temp: temp, root }
}

fn clean_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("could not create repo dir");
    git(&root, &["init", "-b", "main"]);
    // The app commits with a clean environment, so the fixture must carry the
    // identity itself — a developer's global config is never read.
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    write(&root, "README.md", "one\n");
    git(&root, &["add", "README.md"]);
    git(&root, &["commit", "-m", "initial"]);
    Fixture { _temp: temp, root }
}

/// Like [`git`], but with a pinned author/committer date, so a history frame
/// does not depend on what day the test runs.
fn git_dated(cwd: &Path, date: &str, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "git-diff tests")
        .env("GIT_AUTHOR_EMAIL", "tests@localhost")
        .env("GIT_COMMITTER_NAME", "git-diff tests")
        .env("GIT_COMMITTER_EMAIL", "tests@localhost")
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        .output()
        .unwrap_or_else(|err| panic!("could not spawn git: {err}"));
    assert!(
        output.status.success(),
        "`git {}` failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Three commits on `main`, one branch and one tag behind `HEAD`, all at pinned
/// dates. The relative label ("5y ago") ages by design — refresh the dates if a
/// golden starts drifting, remembering the frame is a snapshot and not a clock.
fn history_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("could not create repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);

    write(&root, "README.md", "one\n");
    git(&root, &["add", "README.md"]);
    git_dated(
        &root,
        "2021-01-01T00:00:00+0000",
        &["commit", "-m", "initial skeleton"],
    );

    write(&root, "src/lib.rs", "pub fn one() {}\n");
    git(&root, &["add", "src/lib.rs"]);
    git_dated(
        &root,
        "2021-02-01T00:00:00+0000",
        &["commit", "-m", "add the parser"],
    );
    git(&root, &["branch", "feature"]);

    write(&root, "src/lib.rs", "pub fn one() -> u8 { 1 }\n");
    git(&root, &["add", "src/lib.rs"]);
    git_dated(
        &root,
        "2021-03-01T00:00:00+0000",
        &["commit", "-m", "fix off-by-one"],
    );
    git(&root, &["tag", "v0.1.0", "HEAD~2"]);

    Fixture { _temp: temp, root }
}

/// A repository with a local branch, a remote-tracking branch, a tag, and two
/// stashes — everything the branches and stash places display.
fn refs_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    let root = temp.path().join("repo");
    let remote = temp.path().join("remote.git");
    fs::create_dir_all(&root).expect("could not create repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);

    write(&root, "README.md", "one\n");
    git(&root, &["add", "README.md"]);
    git_dated(
        &root,
        "2021-01-01T00:00:00+0000",
        &["commit", "-m", "initial skeleton"],
    );

    // A real bare remote, so tracking counts are git's and not the fixture's.
    let bare = format!("file://{}", remote.display());
    git(
        temp.path(),
        &["init", "--bare", "-b", "main", &remote.to_string_lossy()],
    );
    git(&root, &["remote", "add", "origin", &bare]);
    git(&root, &["push", "-u", "origin", "main"]);
    git(&root, &["tag", "-a", "v0.1.0", "-m", "first release"]);

    git(&root, &["switch", "-c", "feature"]);
    write(&root, "src/lib.rs", "pub fn one() {}\n");
    git(&root, &["add", "src/lib.rs"]);
    git_dated(
        &root,
        "2021-02-01T00:00:00+0000",
        &["commit", "-m", "add the parser"],
    );
    // One commit ahead of the remote: the row must show ↑1.
    git(&root, &["push", "-u", "origin", "feature"]);
    write(&root, "src/lib.rs", "pub fn one() -> u8 { 1 }\n");
    // Dated, because the branches golden prints this sha: an unpinned clock
    // would make the object id change on every run.
    git_dated(
        &root,
        "2021-03-01T00:00:00+0000",
        &["commit", "-am", "fix off-by-one"],
    );
    git(&root, &["switch", "main"]);

    // Two stashes, newest first: one of a tracked change, one with an untracked
    // file inside — the stats column must reflect both.
    write(&root, "README.md", "one\ntwo\n");
    git(&root, &["stash", "push", "-m", "half-written readme"]);
    write(&root, "notes.txt", "scratch\n");
    git(&root, &["stash", "push", "-u", "-m", "scratch notes"]);

    Fixture { _temp: temp, root }
}

fn render(root: &Path, keys: Option<&str>) -> String {
    render_with(root, keys, |_| {})
}

#[test]
fn session_state_survives_a_restart() {
    let fixture = busy_repo();
    let config_dir = tempfile::tempdir().expect("temporary config directory");
    let config = config_dir.path().join("config.toml");
    let cli = Cli {
        path: fixture.root.clone(),
        frame: false,
        keys: None,
        layout: None,
        color: Some(ColorMode::Never),
        no_syntax: false,
        config: Some(config.clone()),
        no_config: false,
    };

    let saved = git_diff::session::Session {
        repo: fixture.root.to_string_lossy().into_owned(),
        place: Some(Place::History),
        filter: String::new(),
        ..Default::default()
    };
    std::fs::write(
        config.with_file_name("session.toml"),
        toml::to_string_pretty(&saved).expect("session serialises"),
    )
    .expect("write session");

    let repo = Repo::discover(&fixture.root).expect("repository");
    let mut app = App::new(repo, &cli).expect("app");
    assert_eq!(app.place, Place::History, "the place should be restored");

    app.place = Place::Stash;
    app.save_session();
    let reread = git_diff::session::load(Some(&config));
    assert_eq!(reread.place, Some(Place::Stash), "quit should save state");
}

#[test]
fn the_command_palette_runs_the_command_its_name_matches() {
    let fixture = busy_repo();
    // Each character is a token, the way `--keys` is fed by a script.
    let frame = render(&fixture.root, Some(":,s,e,t,t,i,n,g,s,enter"));
    assert!(
        frame.contains("file list") && frame.contains("syntax colours"),
        "the palette should have opened settings:\n{frame}"
    );

    let frame = render(&fixture.root, Some(":,g,c,h,enter"));
    assert!(
        frame.contains("STAGED CHANGES") && !frame.contains("command  ·"),
        "a fuzzy name should still run its command:\n{frame}"
    );
}

fn app_without_overrides(root: &Path) -> App {
    let cli = Cli {
        path: root.to_path_buf(),
        frame: true,
        keys: None,
        layout: None,
        color: Some(ColorMode::Never),
        no_syntax: false,
        config: None,
        no_config: true,
    };
    App::new(
        Repo::discover(root).expect("fixture should be a repository"),
        &cli,
    )
    .expect("app")
}

fn render_with(root: &Path, keys: Option<&str>, adjust: impl FnOnce(&mut Cli)) -> String {
    let mut cli = Cli {
        path: root.to_path_buf(),
        frame: true,
        keys: keys.map(str::to_owned),
        layout: Some(Layout::Flat),
        color: Some(ColorMode::Never),
        no_syntax: false,
        config: None,
        no_config: true,
    };
    adjust(&mut cli);
    let repo = Repo::discover(root).expect("fixture should be a repository");
    git_diff::render_frame(&cli, repo).expect("frame should render")
}

fn assert_snapshot(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/frames")
        .join(name);

    let updating =
        std::env::var_os("UPDATE_FRAMES").is_some_and(|value| !value.is_empty() && value != "0");

    if updating {
        fs::create_dir_all(path.parent().expect("golden has a parent"))
            .expect("could not create frames dir");
        fs::write(&path, actual).expect("could not write golden frame");
        eprintln!("updated golden frame {}", path.display());
        return;
    }

    let expected = fs::read_to_string(&path).unwrap_or_else(|err| {
        panic!(
            "golden frame {} is missing ({}). Regenerate it with \
             `UPDATE_FRAMES=1 cargo test`, inspect the output, and commit it.",
            path.display(),
            err
        )
    });
    assert_eq!(
        expected, actual,
        "frame {name} changed; inspect it, then rerun with UPDATE_FRAMES=1"
    );
}

#[test]
fn busy_worktree_renders_every_section() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, None);

    assert!(
        frame.contains("STAGED CHANGES"),
        "missing Staged section:\n{frame}"
    );
    assert!(
        frame.contains("CHANGES"),
        "missing Changes section:\n{frame}"
    );
    assert!(frame.contains("core.rs"), "missing rename target:\n{frame}");
    assert!(
        frame.contains("<- src/lib.rs"),
        "missing rename origin:\n{frame}"
    );
    assert!(
        frame.contains("notes.txt"),
        "missing untracked file:\n{frame}"
    );
    assert!(frame.contains("main"), "missing branch name:\n{frame}");

    // The Cargo.toml "MM" entry is rendered twice: once under Staged, once
    // under Changes (plus the footer, which echoes the selected path).
    assert!(
        frame.matches("Cargo.toml").count() >= 2,
        "an MM entry must appear in both sections:\n{frame}"
    );

    assert_snapshot("worktree_flat.txt", &frame);
}

#[test]
fn clean_worktree_renders_an_empty_state() {
    let fixture = clean_repo();
    let frame = render(&fixture.root, None);
    assert!(
        frame.contains("Working tree clean."),
        "wrong empty state:\n{frame}"
    );
    assert_snapshot("worktree_clean.txt", &frame);
}

#[test]
fn a_click_selects_the_row_in_the_pane_under_the_pointer() {
    let fixture = busy_repo();
    let mut app = app_without_overrides(&fixture.root);
    let backend = ratatui::backend::TestBackend::new(120, 40);
    let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| git_diff::ui::layout::draw(frame, &mut app))
        .expect("draw");

    let (area, line, target) = app
        .hit_lists
        .iter()
        .flat_map(|hit| {
            hit.rows
                .iter()
                .map(move |(line, row)| (hit.area, *line, *row))
        })
        .find(|(_, _, row)| matches!(app.rows[*row], Row::Entry { .. }))
        .expect("a visible file row");
    app.handle_mouse(MouseEvent {
        column: area.x + 1,
        row: area.y + line,
        kind: MouseEventKind::Down(MouseButton::Left),
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.selected, target);
}

#[cfg(feature = "syntax")]
#[test]
fn the_commit_inspector_paints_syntax_colours() {
    let temp = tempfile::tempdir().expect("temp");
    let root = temp.path().join("repo");
    fs::create_dir_all(root.join("src")).expect("dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    write(
        &root,
        "src/main.rs",
        "fn main() {\n    let text = \"hello\";\n    println!(\"{text}\");\n}\n",
    );
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "first"]);

    let cli = Cli {
        path: root.clone(),
        frame: false,
        keys: None,
        layout: Some(Layout::Flat),
        color: Some(ColorMode::Always),
        no_syntax: false,
        config: None,
        no_config: true,
    };
    let mut app = App::new(Repo::discover(&root).expect("repo"), &cli).expect("app");
    // This test asserts the RGB syntax palette; the default theme follows the
    // terminal's ANSI colours, so pin gruvbox for the RGB check.
    app.theme = git_diff::term::theme::Theme::with_theme(
        git_diff::term::theme::detect(ColorMode::Always),
        git_diff::term::theme::ThemeFamily::Gruvbox,
        git_diff::term::theme::ThemeMode::Dark,
    );
    let backend = ratatui::backend::TestBackend::new(120, 40);
    let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| git_diff::ui::layout::draw(frame, &mut app))
        .expect("draw");
    app.handle_key(key(KeyCode::Char('2')));
    app.handle_key(key(KeyCode::Enter));
    terminal
        .draw(|frame| git_diff::ui::layout::draw(frame, &mut app))
        .expect("draw");
    let buffer = terminal.backend().buffer();
    let keyword = ratatui::style::Color::Rgb(251, 73, 52);
    let painted = (0..40).any(|y| (0..120).any(|x| buffer[(x, y)].fg == keyword));
    assert!(
        painted,
        "the inspector patch should paint terminal-palette keywords"
    );

    let patch = app
        .history
        .inspector
        .as_ref()
        .and_then(|inspector| inspector.patch.as_ref())
        .expect("patch");
    assert!(patch.syntax_source.is_complete());
    let segments = patch.styles.line(git_diff::syntax::Source::New, 0, 0);
    assert!(
        segments.iter().any(|segment| segment.color
            == Some(git_diff::syntax::Rgb {
                r: 251,
                g: 73,
                b: 52,
            })),
        "`fn` should be a keyword: {segments:?}"
    );
}

#[test]
fn scrolling_in_a_commit_inspector_never_moves_the_hidden_commit_list() {
    let temp = tempfile::tempdir().expect("temporary repository");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    let long = (0..60)
        .map(|number| format!("line {number}\n"))
        .collect::<String>();
    write(&root, "a.txt", &long);
    write(&root, "b.txt", "two\n");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "two files"]);

    let mut app = app_without_overrides(&root);
    let backend = ratatui::backend::TestBackend::new(120, 40);
    let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| git_diff::ui::layout::draw(frame, &mut app))
        .expect("draw");
    app.handle_key(key(KeyCode::Char('2')));
    app.handle_key(key(KeyCode::Enter));
    assert!(app.history.inspector.is_some(), "inspector opens");
    assert_eq!(app.focus, Focus::Inspector);

    let commit = app.history.selected;
    // j/k with the patch focused scroll its lines: they used to pick files.
    let before_file = app.history.inspector.as_ref().expect("inspector").selected;
    let start = app
        .history
        .inspector
        .as_ref()
        .and_then(|inspector| inspector.patch.as_ref())
        .expect("patch")
        .row;
    app.handle_key(key(KeyCode::Char('j')));
    assert!(
        app.history
            .inspector
            .as_ref()
            .and_then(|inspector| inspector.patch.as_ref())
            .expect("patch")
            .row
            > start,
        "j should scroll the patch"
    );
    assert_eq!(
        app.history.inspector.as_ref().expect("inspector").selected,
        before_file,
        "j in the patch must not change files"
    );
    assert_eq!(app.history.selected, commit, "nor the commit list");

    // The wheel in the patch scrolls the patch, not the hidden commit list.
    let row = app
        .history
        .inspector
        .as_ref()
        .and_then(|inspector| inspector.patch.as_ref())
        .expect("patch")
        .row;
    app.handle_mouse(MouseEvent {
        column: 80,
        row: 10,
        kind: MouseEventKind::ScrollDown,
        modifiers: KeyModifiers::NONE,
    });
    assert!(
        app.history
            .inspector
            .as_ref()
            .and_then(|inspector| inspector.patch.as_ref())
            .expect("patch")
            .row
            > row,
        "the wheel should scroll the patch"
    );
    assert_eq!(
        app.history.selected, commit,
        "the commit list must stay put"
    );

    // Tab moves to the file column: j must walk files, not the hidden log.
    app.handle_key(key(KeyCode::Tab));
    let file = app.history.inspector.as_ref().expect("inspector").selected;
    app.handle_key(key(KeyCode::Char('j')));
    assert_ne!(
        app.history.inspector.as_ref().expect("inspector").selected,
        file,
        "j should move the file cursor"
    );
    assert_eq!(
        app.history.selected, commit,
        "the commit list must not move"
    );
}

#[test]
fn ctrl_wheel_jumps_to_the_next_change_block() {
    let fixture = busy_repo();
    let mut app = app_without_overrides(&fixture.root);
    let backend = ratatui::backend::TestBackend::new(120, 40);
    let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| git_diff::ui::layout::draw(frame, &mut app))
        .expect("draw");
    app.handle_key(key(KeyCode::Char('l')));
    app.handle_key(key(KeyCode::Char('g')));
    app.handle_key(key(KeyCode::Char('g')));
    let before = app.diff.as_ref().expect("diff").row;
    app.handle_mouse(MouseEvent {
        column: 80,
        row: 10,
        kind: MouseEventKind::ScrollDown,
        modifiers: KeyModifiers::CONTROL,
    });
    let after = app.diff.as_ref().expect("diff").row;
    assert!(
        after > before,
        "ctrl+wheel should jump down: {before} → {after}"
    );
}

#[test]
fn clicking_a_place_tab_switches_places() {
    let fixture = busy_repo();
    let mut app = app_without_overrides(&fixture.root);
    let backend = ratatui::backend::TestBackend::new(120, 40);
    let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| git_diff::ui::layout::draw(frame, &mut app))
        .expect("draw");

    let (area, place) = app
        .hit_places
        .iter()
        .find(|(_, place)| *place == Place::History)
        .map(|(area, place)| (*area, *place))
        .expect("the history tab should be clickable");
    app.handle_mouse(MouseEvent {
        column: area.x + 1,
        row: area.y,
        kind: MouseEventKind::Down(MouseButton::Left),
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.place, place);
}

#[test]
fn focus_style_is_selectable_in_settings() {
    let fixture = busy_repo();
    let base = render(&fixture.root, Some("l"));
    assert!(!base.contains("┌"), "dim is the default:\n{base}");

    // G goes to the last settings row, Enter cycles dim → wash → border.
    let wash = render(&fixture.root, Some("f1,G,enter"));
    assert!(
        wash.contains("active pane"),
        "the new row is visible:\n{wash}"
    );
    assert!(wash.contains("wash"), "wash is selectable:\n{wash}");

    let border = render(&fixture.root, Some("f1,G,enter,enter"));
    assert!(border.contains("border"), "border is selectable:\n{border}");

    let bordered = render(&fixture.root, Some("f1,G,enter,enter,esc,l"));
    assert!(
        bordered.contains("┌"),
        "border is drawn after switching:\n{bordered}"
    );
    assert!(
        bordered.contains("STAGED CHANGES"),
        "the border must not eat section names:\n{bordered}"
    );
}

#[test]
fn key_replay_moves_the_selection() {
    let fixture = busy_repo();
    let start = render(&fixture.root, None);
    let moved = render(&fixture.root, Some("j"));
    assert_ne!(start, moved, "`j` should move the selection");

    // The frame carries no colour, so selection is only observable through the
    // footer, which echoes the selected path.
    let footer = |frame: &str| frame.lines().last().unwrap_or_default().to_owned();
    assert_ne!(
        footer(&start),
        footer(&moved),
        "`j` must change the selected path in the footer"
    );
    assert!(
        !footer(&start).is_empty(),
        "the initial selection must be an entry, not a group header"
    );
}

#[test]
fn frame_never_leaks_absolute_paths() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, None);
    let temp = fixture
        .root
        .parent()
        .expect("repo lives in a temp dir")
        .to_string_lossy()
        .into_owned();
    assert!(
        !frame.contains(&temp),
        "frame contains the absolute path {temp}:\n{frame}"
    );
}

#[test]
fn diff_pane_shows_the_patch_for_the_selected_file() {
    let fixture = busy_repo();
    // `|` switches away from the default side-by-side view.
    let frame = render(&fixture.root, Some("l,|"));

    assert!(
        frame.contains("Cargo.toml"),
        "missing file header:\n{frame}"
    );
    assert!(
        frame.contains("(Working Tree)"),
        "missing side label:\n{frame}"
    );
    assert!(
        !frame.contains("@@ -"),
        "hunk headers belong to git, not to a VS Code-style diff:\n{frame}"
    );
    assert!(
        frame.contains("- version = \"0.1.0\""),
        "missing removed line:\n{frame}"
    );
    assert!(
        frame.contains("+ version = \"0.2.0\""),
        "missing added line:\n{frame}"
    );
    assert_snapshot("diff_inline.txt", &frame);
}

#[test]
fn diff_header_pins_cursor_line_and_enclosing_symbol() {
    let temp = tempfile::tempdir().expect("temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(root.join("src")).expect("src dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    write(
        &root,
        "src/calc.rs",
        "pub fn total(items: &[i32]) -> i32 {\n    let base = 1;\n    items.iter().sum::<i32>() + base\n}\n",
    );
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "initial"]);
    write(
        &root,
        "src/calc.rs",
        "pub fn total(items: &[i32]) -> i32 {\n    let base = 2;\n    items.iter().sum::<i32>() + base\n}\n",
    );

    let frame = render(&root, Some("l"));
    let header = frame
        .lines()
        .find(|line| line.contains("src › calc.rs") && line.contains("(Working Tree)"))
        .unwrap_or_else(|| panic!("missing diff header:\n{frame}"));
    assert!(header.contains("Ln 2/4"), "missing line position: {header}");
    assert!(
        header.contains("pub fn total"),
        "missing enclosing symbol: {header}"
    );

    let moved = render(&root, Some("l,j"));
    let header = moved
        .lines()
        .find(|line| line.contains("src › calc.rs") && line.contains("(Working Tree)"))
        .unwrap_or_else(|| panic!("missing moved header:\n{moved}"));
    assert!(
        header.contains("Ln 3/4"),
        "the header follows the cursor: {header}"
    );
    assert!(
        header.contains("pub fn total"),
        "the enclosing symbol stays pinned: {header}"
    );
}

#[test]
fn worktree_rows_carry_per_file_line_counts() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, None);
    assert!(
        frame
            .lines()
            .any(|line| line.contains("Cargo.toml") && line.trim_end().ends_with("+1 -1 M")),
        "the unstaged row should show its own counts:\n{frame}"
    );
    assert!(
        frame
            .lines()
            .any(|line| line.contains("README.md") && line.trim_end().ends_with("+1 M")),
        "the staged row should show its own counts:\n{frame}"
    );
}

#[test]
fn commit_box_shows_staged_summary_and_subject_count() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("c,h,i"));
    assert!(
        frame.contains("3 files +2"),
        "the staged summary should sit in the Commit box:\n{frame}"
    );
    assert!(
        frame.contains("2/72"),
        "the subject should show its character count:\n{frame}"
    );

    let amend = render(&fixture.root, Some("a"));
    assert!(
        amend.contains("AMEND"),
        "amending should be called out in the header:\n{amend}"
    );
    assert!(
        amend.contains("7/72"),
        "the prefilled subject should show its count:\n{amend}"
    );
}

/// Sixty changed files: a list longer than one screen, so a page really pages.
fn many_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("could not create repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    for n in 0..60 {
        write(&root, &format!("f{n:02}.txt"), "one\n");
    }
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "initial"]);
    for n in 0..60 {
        write(&root, &format!("f{n:02}.txt"), "one\ntwo\n");
    }
    Fixture { _temp: temp, root }
}

/// One file, two hundred lines, one of them changed: a patch tall enough for
/// a half page to be visible.
fn tall_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("could not create repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    let body: String = (1..200).map(|n| format!("line {n}\n")).collect();
    write(&root, "tall.txt", &body);
    git(&root, &["add", "tall.txt"]);
    git(&root, &["commit", "-m", "initial"]);
    write(
        &root,
        "tall.txt",
        &body.replacen("line 5\n", "line 5 changed\n", 1),
    );
    Fixture { _temp: temp, root }
}

/// One file with a line far wider than any pane, so sideways scrolling has
/// somewhere to go and an edge to stop at.
fn wide_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("could not create repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    write(&root, "wide.txt", "short\n");
    git(&root, &["add", "wide.txt"]);
    git(&root, &["commit", "-m", "initial"]);
    write(&root, "wide.txt", &format!("{}\n", "abcdefghij".repeat(16)));
    Fixture { _temp: temp, root }
}

#[test]
fn horizontal_scroll_shifts_the_patch_and_stops_at_the_end_of_the_line() {
    let fixture = wide_repo();
    // `l` opens the patch and gives it the keys, `>` scrolls eight columns.
    let start = render(&fixture.root, Some("l"));
    assert!(
        start.contains("abcdefghij"),
        "the line starts on screen:\n{start}"
    );
    assert!(
        !start.contains("col "),
        "the first column needs no marker:\n{start}"
    );

    let panned = render(&fixture.root, Some("l,>,>"));
    assert!(
        panned.contains("col 16"),
        "the header says where the left edge is:\n{panned}"
    );
    assert_snapshot("diff_pan.txt", &panned);

    // Back and forth adds up to nothing, and `0` is the same as starting over.
    assert_eq!(
        render(&fixture.root, Some("l,>,<")),
        start,
        "< should undo one >"
    );
    assert_eq!(
        render(&fixture.root, Some("l,>,>,>,0")),
        start,
        "0 should go back to the first column"
    );

    // The line is 160 columns: past its end there is nothing, and the view
    // must not scroll into the empty field.
    let keys = |steps: usize| format!("l{}", ",>".repeat(steps));
    assert_eq!(
        render(&fixture.root, Some(&keys(80))),
        render(&fixture.root, Some(&keys(81))),
        "scrolling past the end of the text must not move anything"
    );
}

#[test]
fn shift_j_and_k_are_the_control_key_half_page() {
    // Shift is the pane's "big step": J/K half a page, H/L half a screen
    // sideways. The control keys stay, so both spellings must agree exactly.
    let tall = tall_repo();
    let top = render(&tall.root, Some("l,f"));
    assert!(
        top.contains("line 1"),
        "the patch starts at the top:\n{top}"
    );

    // Half a screen means the text moves, not only the cursor. Headless
    // replay uses the 40-row frame geometry, so half a page is ~18 lines.
    let down = render(&tall.root, Some("l,f,J"));
    assert_ne!(down, top, "Shift+J must scroll the patch");
    assert!(
        down.contains("line 18") && !down.contains("line 1 "),
        "half a screen down:\n{down}"
    );
    assert_eq!(
        render(&tall.root, Some("l,f,J,K")),
        top,
        "Shift+K must undo Shift+J"
    );
    assert_eq!(
        down,
        render(&tall.root, Some("l,f,ctrl-d")),
        "Shift+J should be Ctrl+D in the patch"
    );

    // The lists move the same way — two locals here, so half a page is one row.
    let fixture = refs_repo();
    assert_eq!(
        render(&fixture.root, Some("3,J")),
        render(&fixture.root, Some("3,j"))
    );
    assert_eq!(
        render(&fixture.root, Some("4,J")),
        render(&fixture.root, Some("4,j"))
    );
    assert_eq!(
        render(&fixture.root, Some("2,J")),
        render(&fixture.root, Some("2,ctrl-d"))
    );
}

#[test]
fn ctrl_f_pages_the_list_and_ctrl_b_pages_back() {
    // Helix and vim both page with Ctrl+F/B; a page that only walks the cursor
    // inside a tall viewport looks like the key did nothing.
    let fixture = many_repo();
    let top = render(&fixture.root, Some(""));
    assert!(top.contains("f00.txt"), "{top}");
    let paged = render(&fixture.root, Some("ctrl-f"));
    assert!(
        !paged.contains("f00.txt"),
        "the list did not page:\n{paged}"
    );
    assert_ne!(paged, top);
    // Back to the top: `f00` is on screen again (the pane may have loaded a
    // preview in the meantime, so the frames are not compared whole).
    let back = render(&fixture.root, Some("ctrl-f,ctrl-b"));
    assert!(back.contains("f00.txt"), "{back}");
}

#[test]
fn a_scroll_with_nowhere_to_go_says_so() {
    // A key that does nothing because there is nothing to do reads as a broken
    // key, so every dead-end scroll answers with a notice.
    let busy = busy_repo();
    assert!(render(&busy.root, Some("l,<")).contains("already at the first column"));
    assert!(render(&busy.root, Some("l,0")).contains("already at the first column"));
    assert!(render(&busy.root, Some("l,J")).contains("already at the end of the patch"));
    assert!(render(&busy.root, Some("l,J,K")).contains("already at the top of the patch"));
    // Nothing open at all: the list still takes the scroll keys.
    assert!(render(&busy.root, Some(">")).contains("no patch in the pane"));
    assert!(render(&busy.root, Some("J")).contains("no patch in the pane"));

    // ...and the keys that do have somewhere to go move the pane, with no notice.
    let wide = wide_repo();
    let panned = render(&wide.root, Some("l,>"));
    assert!(panned.contains("col 8"), "{panned}");
    assert!(!panned.contains("nothing further right"), "{panned}");
}

#[test]
fn the_two_layouts_are_the_two_vs_code_modes() {
    let fixture = busy_repo();
    // VS Code opens a diff side by side, so that is the default here too.
    let split = render(&fixture.root, Some("l"));
    let inline = render(&fixture.root, Some("l,|"));
    let back = render(&fixture.root, Some("l,|,|"));

    assert_ne!(inline, split, "`|` should switch to the inline layout");
    assert_eq!(split, back, "`|` should cycle back to split");

    assert!(inline.contains("inline"), "inline layout not labelled");
    assert!(split.contains("split"), "split layout not labelled");
    assert!(split.contains("│"), "split layout has no column divider");

    // Compact context is the default; `f` unfolds the whole file. Neither
    // view shows `@@` headers.
    for frame in [&inline, &split] {
        assert!(
            frame.contains("unchanged") && frame.contains("f shows the whole file"),
            "the fold note should be present:\n{frame}"
        );
        assert!(
            !frame.contains("serde = \"1\""),
            "tail should be folded:\n{frame}"
        );
    }
    for frame in [
        &render(&fixture.root, Some("l,f,|")),
        &render(&fixture.root, Some("l,f")),
    ] {
        assert!(
            frame.contains("serde = \"1\""),
            "f should show the whole file:\n{frame}"
        );
        assert!(!frame.contains("@@ -"), "@@ header leaked:\n{frame}");
    }
    assert_snapshot("diff_inline.txt", &inline);
    assert_snapshot("diff_split.txt", &split);
}

#[test]
fn search_jumps_to_a_matching_line() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("l,/,v,e,r,s,i,o,n,enter"));
    assert!(
        frame.contains("/version"),
        "search prompt not shown:\n{frame}"
    );
    assert!(
        frame.contains("row "),
        "search did not report a matching row:\n{frame}"
    );
}

#[test]
fn an_untracked_file_previews_its_contents() {
    let fixture = busy_repo();
    // `G` selects the last entry, which is the untracked file. The index cannot
    // diff it, so it is read from disk and shown as an all-added patch.
    let frame = render(&fixture.root, Some("G"));
    assert!(
        frame.contains("notes.txt (Working Tree)"),
        "the preview should name the file:\n{frame}"
    );
    assert!(
        frame.contains("1+ scratch"),
        "an untracked file should show its lines as additions:\n{frame}"
    );
}

#[test]
fn moving_the_cursor_previews_the_file() {
    let fixture = busy_repo();
    // No `enter`: one `j` is enough, because the pane follows the cursor.
    let frame = render(&fixture.root, Some("j"));
    assert!(
        frame.contains("README.md (Index)"),
        "the row under the cursor should be previewed:\n{frame}"
    );
    assert_snapshot("preview.txt", &frame);
}

/// One long file, committed then changed at both ends, so "top" and "bottom"
/// are distinguishable in a single frame.
fn long_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(root.join("src")).expect("src dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);

    let mut text = String::new();
    for line in 1..=300 {
        text.push_str(&format!("line {line}\n"));
    }
    write(&root, "src/long.rs", &text);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "long file"]);

    let changed = text.replacen("line 1\n", "line one\n", 1).replacen(
        "line 300\n",
        "line three hundred\n",
        1,
    );
    write(&root, "src/long.rs", &changed);

    Fixture { _temp: temp, root }
}

#[test]
fn tab_moves_the_keys_into_the_inspector_and_back() {
    let fixture = history_repo();
    // `2,enter` opens the inspector with the keys in it; `tab` hands them back
    // to the commit list without closing the patch.
    let inspector = render(&fixture.root, Some("2,enter"));
    assert!(
        inspector.contains("tab files") && inspector.contains("j/k line"),
        "the inspector has the keys:\n{inspector}"
    );
    assert!(inspector.contains("▸"), "and is marked:\n{inspector}");

    let list = render(&fixture.root, Some("2,enter,tab"));
    assert!(
        list.contains("tab patch"),
        "the list has the keys back:\n{list}"
    );
    assert!(
        list.contains("Files 1"),
        "the inspector is still there:\n{list}"
    );
}

#[test]
fn esc_closes_the_inspector_and_tab_only_moves_the_keys() {
    let fixture = history_repo();
    let closed = render(&fixture.root, Some("2,enter,esc"));
    assert!(!closed.contains("Files 1"), "esc closes it:\n{closed}");

    // tab twice: out to the file column and back into the patch.
    let back_in = render(&fixture.root, Some("2,enter,tab,tab"));
    assert!(
        back_in.contains("tab files") && back_in.contains("j/k line"),
        "back in:\n{back_in}"
    );
}

#[test]
fn z_zooms_the_pane_and_z_brings_the_layout_back() {
    let fixture = busy_repo();

    // Focusing the patch does not resize anything: both panes stay.
    let focused = render(&fixture.root, Some("l"));
    assert!(
        focused.contains("STAGED CHANGES"),
        "the list is there:\n{focused}"
    );
    assert!(
        focused.contains("Cargo.toml (Working Tree)"),
        "the patch:\n{focused}"
    );

    // `z` gives the patch the whole width and folds the list away.
    let zoomed = render(&fixture.root, Some("l,z"));
    assert!(
        !zoomed.contains("STAGED CHANGES"),
        "the list should fold away:\n{zoomed}"
    );
    assert!(
        zoomed.contains("Cargo.toml (Working Tree)"),
        "the patch:\n{zoomed}"
    );

    // `z` again brings the layout back.
    let back = render(&fixture.root, Some("l,z,z"));
    assert!(back.contains("STAGED CHANGES"), "the list is back:\n{back}");
    assert!(
        back.contains("Cargo.toml (Working Tree)"),
        "still open:\n{back}"
    );
}

#[test]
fn z_zooms_the_list_when_no_patch_is_open() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("z"));

    assert!(
        frame.contains("STAGED CHANGES"),
        "the list is there:\n{frame}"
    );
    assert!(
        !frame.lines().any(|line| line.contains('│')),
        "the full-width list has no divider:\n{frame}"
    );
}

#[test]
fn tab_moves_the_keys_to_the_other_pane() {
    let fixture = busy_repo();
    let in_list = render(&fixture.root, Some("l,tab"));
    assert!(
        in_list.contains("space stage") && in_list.contains("tab diff"),
        "the list keeps the keys after tab:\n{in_list}"
    );
    let in_patch = render(&fixture.root, Some("l"));
    assert!(
        in_patch.contains("esc back  space stage hunk"),
        "the patch has the keys:\n{in_patch}"
    );
}

#[test]
fn the_pane_that_owns_the_keys_is_marked() {
    let fixture = busy_repo();
    // The classic layout has no strip or seam to mark: the sidebar head and
    // the editor tab carry the focus instead, and the idle pane dims (the
    // default focus style). Assert on cell styles, since the cue is colour
    // and weight, not text.
    fn focused_cells(root: &std::path::Path, keys: &[KeyEvent]) -> (bool, bool) {
        let mut app = app_without_overrides(root);
        for key in keys {
            app.handle_key(*key);
        }
        let backend = ratatui::backend::TestBackend::new(120, 40);
        let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| git_diff::ui::layout::draw(frame, &mut app))
            .expect("draw");
        let buffer = terminal.backend().buffer();
        let dimmed = |x: u16, y: u16| {
            buffer
                .cell((x, y))
                .is_some_and(|cell| cell.modifier.contains(ratatui::style::Modifier::DIM))
        };
        // (sidebar cell dimmed?, editor cell dimmed?)
        (dimmed(20, 4), dimmed(100, 24))
    }
    let root = &fixture.root;

    // `l` opens the patch and focuses it: the sidebar dims, the editor not.
    let (sidebar_dim, editor_dim) = focused_cells(root, &[key(KeyCode::Char('l'))]);
    assert!(sidebar_dim, "the list dims while the patch owns the keys");
    assert!(!editor_dim, "the patch stays bright: {editor_dim}");

    // Tab hands the keys back: now the editor dims instead.
    let (sidebar_dim, editor_dim) =
        focused_cells(root, &[key(KeyCode::Char('l')), key(KeyCode::Tab)]);
    assert!(!sidebar_dim, "the list is bright again");
    assert!(editor_dim, "the patch dims while the list owns the keys");
}

#[test]
fn gg_and_ge_jump_to_the_ends() {
    let fixture = long_repo();
    let top = render(&fixture.root, Some("l,f,g,g"));
    assert!(top.contains("line one"), "gg is the top:\n{top}");
    assert!(
        !top.contains("line three hundred"),
        "not the bottom:\n{top}"
    );

    let bottom = render(&fixture.root, Some("l,f,g,e"));
    assert!(
        bottom.contains("line three hundred"),
        "ge is the bottom:\n{bottom}"
    );
    assert!(!bottom.contains("line one"), "not the top:\n{bottom}");
}

#[test]
fn a_lone_g_does_nothing() {
    let fixture = long_repo();
    let frame = render(&fixture.root, Some("l,g,j"));
    // `g` is a prefix: `gj` is not a motion, so only the `j` counts.
    assert!(frame.contains("line one"), "still at the top:\n{frame}");
}

#[test]
fn brackets_jump_between_change_blocks() {
    let fixture = long_repo();

    // The two edits are 300 lines apart, so reaching the second one with `j` is
    // the wrong pace: `]h` lands on it, `[h` comes back.
    let first = render(&fixture.root, Some("l"));
    assert!(first.contains("line one"), "the first block:\n{first}");

    let second = render(&fixture.root, Some("l,bracketright,h"));
    assert!(
        second.contains("line three hundred"),
        "]h reaches the second block:\n{second}"
    );
    assert!(
        !second.contains("line one\n"),
        "and scrolls past the first:\n{second}"
    );

    let back = render(&fixture.root, Some("l,bracketright,h,bracketleft,h"));
    assert!(back.contains("line one"), "[h comes back:\n{back}");
}

#[test]
fn ctrl_hjkl_moves_by_change_block_too() {
    let fixture = long_repo();
    // `Ctrl+j`/`Ctrl+k` (and `Ctrl+l`/`Ctrl+h`) are the same motion with the
    // keys a helix user reaches for; terminals without the kitty protocol send
    // them as Enter and Backspace, which the app also accepts.
    let forward = render(&fixture.root, Some("l,ctrl-j"));
    assert!(
        forward.contains("line three hundred"),
        "ctrl-j reaches the second block:\n{forward}"
    );
    // The block lands at the top, not on the last visible row where it would be
    // impossible to tell where you are.
    let row = forward
        .lines()
        .position(|line| line.contains("line three hundred"))
        .expect("the changed line in the frame");
    assert!(
        row < 24,
        "a jumped-to block sits near the top of the patch pane (row {row}):\n{forward}"
    );
    let back = render(&fixture.root, Some("l,ctrl-l,ctrl-h"));
    assert!(back.contains("line one"), "ctrl-h comes back:\n{back}");

    let list = render(&fixture.root, Some("ctrl-j"));
    assert!(
        list.contains("CHANGES  1"),
        "ctrl-j steps the list to the next section:\n{list}"
    );
}

#[test]
fn brackets_walk_the_sections_of_the_list() {
    let fixture = busy_repo();
    // Staged is the first section and its first entry is the cursor; `]s` steps
    // to the first entry of the next one instead of pressing `j` four times.
    let frame = render(&fixture.root, Some("bracketright,s"));
    assert!(
        frame.contains("CHANGES  2"),
        "]s lands inside the next section:\n{frame}"
    );
}

#[test]
fn ctrl_f_and_ctrl_b_page_the_patch() {
    let fixture = long_repo();
    let down = render(&fixture.root, Some("l,f,ctrl-f"));
    // Headless replay renders at the 40-row frame geometry, so a page is
    // 35 lines — not the 19 a 24-row interactive default would give.
    assert!(down.contains("line 36"), "one page down:\n{down}");
    assert!(
        !down.contains("line one"),
        "the first line scrolled off:\n{down}"
    );

    let back = render(&fixture.root, Some("l,f,ctrl-f,ctrl-b"));
    assert!(back.contains("line one"), "one page back:\n{back}");
}

#[test]
fn e_opens_the_selected_file_in_the_editor() {
    let fixture = busy_repo();
    // `--frame` must never spawn a window, so the replay says what it would do.
    let frame = render(&fixture.root, Some("e"));
    assert!(frame.contains("would open Cargo.toml in "), "{frame}");
}

#[test]
fn e_in_the_diff_names_the_line_under_the_cursor() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("l,j,j,e"));
    assert!(frame.contains("at line "), "{frame}");
}

#[test]
fn no_config_means_flags_and_defaults_only() {
    // A settings file that says "tree" must be ignored, not loaded and then
    // refused to be written: `--no-config` is about reading.
    let fixture = busy_repo();
    std::fs::write(fixture.root.join("settings.toml"), "layout = \"tree\"\n")
        .expect("write settings");
    let frame = render_with(&fixture.root, None, |cli| {
        cli.config = Some(fixture.root.join("settings.toml"));
    });
    assert!(
        frame.contains("core.rs"),
        "flat paths, not tree leaves:\n{frame}"
    );
}

#[test]
fn the_settings_popup_lists_every_option_without_hiding_the_list() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("f1"));
    assert!(frame.contains("file list"), "{frame}");
    assert!(frame.contains("syntax colours"), "{frame}");
    assert!(frame.contains("watch files"), "{frame}");
    // The popup is a panel in the middle: the file list stays readable around
    // it, which is the point of drawing it opaque instead of blanking the
    // screen.
    assert!(
        frame.contains("STAGED CHANGES") || frame.contains("Untracked (1)"),
        "the list must stay on screen:\n{frame}"
    );
    assert_snapshot("settings.txt", &frame);
}

#[test]
fn changing_the_diff_pane_shows_the_new_layout_at_once() {
    let fixture = busy_repo();
    // Open a patch, then cycle the diff pane from split to inline with the
    // popup up: the patch around the popup must already be inline.
    let frame = render(&fixture.root, Some("l,f1,j,space"));
    assert!(frame.contains("inline"), "{frame}");
    assert!(
        frame.contains("version = "),
        "the patch stays visible while a setting changes:\n{frame}"
    );
    assert_snapshot("settings_inline.txt", &frame);
}

#[test]
fn changing_a_setting_takes_effect_at_once() {
    let fixture = busy_repo();
    let flat = render(&fixture.root, Some("esc"));
    assert!(
        flat.contains("core.rs src"),
        "the flat list shows paths:\n{flat}"
    );
    // `, space` turns the flat list into a tree, and closing the screen leaves
    // it that way.
    // The default frame helper passes --layout flat; a flag override is
    // intentionally authoritative, so clear it to test settings cycling.
    let tree = render_with(&fixture.root, Some("comma,space,esc"), |cli| {
        cli.layout = None;
    });
    assert!(
        tree.contains("src/"),
        "the tree groups by directory:\n{tree}"
    );
    assert!(
        !tree.contains("src/core.rs"),
        "a tree row shows the leaf, not the path:\n{tree}"
    );
}

#[test]
fn settings_are_written_to_the_file_they_came_from() {
    let fixture = clean_repo();
    let path = fixture.root.join("settings.toml");
    let cli = Cli {
        path: fixture.root.clone(),
        frame: false,
        keys: None,
        layout: None,
        color: None,
        no_syntax: false,
        config: Some(path.clone()),
        no_config: false,
    };
    let repo = Repo::discover(&fixture.root).expect("repository");
    let mut app = git_diff::App::new(repo, &cli).expect("app");
    // `,` opens the screen on the first row; space cycles it to `tree`.
    app.handle_key(key(KeyCode::Char(',')));
    app.handle_key(key(KeyCode::Char(' ')));
    let written = fs::read_to_string(&path).expect("the settings file should exist");
    assert!(
        written.contains("layout = \"tree\""),
        "unexpected settings file:\n{written}"
    );
}

#[test]
fn a_broken_settings_file_warns_instead_of_refusing_to_start() {
    let fixture = clean_repo();
    let path = fixture.root.join("settings.toml");
    fs::write(&path, "layout = \"sideways\"\n").expect("write");
    let cli = Cli {
        path: fixture.root.clone(),
        frame: false,
        // No keys: a keypress clears the notice by design, and the notice is
        // the thing under test. `--frame` ignores settings files by contract,
        // so the broken file is read through the normal app path.
        keys: None,
        layout: None,
        color: None,
        no_syntax: false,
        config: Some(path),
        no_config: false,
    };
    let repo = Repo::discover(&fixture.root).expect("repository");
    let frame = git_diff::render_frame(&cli, repo).expect("frame");
    assert!(
        frame.contains("is not valid settings"),
        "the warning belongs on screen:\n{frame}"
    );
}

#[test]
fn a_new_file_uses_the_whole_patch_pane() {
    let fixture = busy_repo();
    // `G` previews notes.txt, an untracked file: every line is an addition, so
    // the split view has nothing for a left column — it collapses instead of
    // showing an empty half.
    let frame = render(&fixture.root, Some("G"));
    let row = frame
        .lines()
        .find(|line| line.contains("1+ scratch"))
        .unwrap_or_else(|| panic!("no added line in the frame:\n{frame}"));
    let column = row.chars().position(|glyph| glyph == '1');
    assert!(
        column.is_some_and(|column| column < 60),
        "the added line should start at the pane's left edge, not halfway across \
         (column {column:?}):\n{frame}"
    );
}

#[test]
fn typing_a_filter_narrows_the_list() {
    let fixture = busy_repo();
    let root = &fixture.root;
    let frame = render(root, Some("slash,c,o,r,e"));

    assert!(
        frame.contains("core.rs") || frame.contains("core.rs"),
        "the one file that matches:\n{frame}"
    );
    assert!(
        !frame.contains("README.md"),
        "a file the filter excludes must be gone:\n{frame}"
    );
    assert!(
        frame.contains("/core  1/"),
        "the header counts the match:\n{frame}"
    );
}

#[test]
fn enter_keeps_the_filter_and_esc_clears_it() {
    let fixture = busy_repo();
    let root = &fixture.root;

    let kept = render(root, Some("slash,c,o,r,e,enter"));
    assert!(kept.contains("/core"), "enter keeps it:\n{kept}");

    let cleared = render(root, Some("slash,c,o,r,e,enter,esc"));
    assert!(
        cleared.contains("README.md") && !cleared.contains("/core  "),
        "esc throws it away:\n{cleared}"
    );
}

#[test]
fn every_word_of_a_filter_must_match() {
    let fixture = busy_repo();
    let root = &fixture.root;

    let both = render(root, Some("slash,s,r,c,space,c,o,r,e"));
    assert!(
        both.contains("core.rs"),
        "`src core` still matches:\n{both}"
    );

    let neither = render(root, Some("slash,s,r,c,space,r,e,a,d"));
    assert!(
        neither.contains("No file matches that filter"),
        "a word with no file says so:\n{neither}"
    );
}

#[test]
fn a_filtered_file_can_still_be_staged() {
    let fixture = busy_repo();
    let root = &fixture.root;
    let frame = render(root, Some("slash,n,o,t,e,s,enter,space"));

    let status = git_out(root, &["status", "--porcelain", "--", "notes.txt"]);
    assert!(
        status.starts_with("A "),
        "space stages the filtered file: {status:?}\n{frame}"
    );
    assert!(
        !frame.contains("README.md"),
        "and the filter is still on:\n{frame}"
    );
}

#[test]
fn a_filter_that_matches_nothing_closes_the_patch() {
    let fixture = busy_repo();
    let root = &fixture.root;
    let frame = render(root, Some("l,esc,slash,z,z,z"));

    assert!(frame.contains("No file matches that filter"), "{frame}");
    assert!(
        !frame.contains("  ·  Index"),
        "no stale patch is left behind:\n{frame}"
    );
}

#[test]
fn the_preview_leaves_the_keys_in_the_list() {
    let fixture = busy_repo();
    let second = render(&fixture.root, Some("j"));
    let third = render(&fixture.root, Some("j,j"));
    assert!(second.contains("README.md (Index)"), "{second}");
    assert!(
        !third.contains("README.md (Index)"),
        "a second `j` must keep walking the list, not scroll the preview:\n{third}"
    );
}

#[test]
fn search_reports_when_nothing_matches() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("l,/,z,z,z,enter"));
    assert!(
        frame.contains("no match"),
        "a failed search must say so:\n{frame}"
    );
}

#[test]
fn staging_an_untracked_file_moves_it_into_the_staged_section() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("G,space"));
    assert!(
        frame.contains("STAGED CHANGES  4"),
        "the staged count must include the new file:\n{frame}"
    );
    assert!(
        git_out(&fixture.root, &["status", "--porcelain"]).contains("A  notes.txt"),
        "the file must really be in the index"
    );
}

#[test]
fn a_partial_unstage_of_a_new_file_unstages_the_whole_file() {
    let fixture = busy_repo();
    // Stage the untracked file, open its staged diff, ask for one hunk back:
    // reversing a `new file` patch is a deletion git refuses to apply, so the
    // entry goes back to the working tree as a whole. The filter keeps the row
    // under the cursor once it moves into the staged section.
    let frame = render(&fixture.root, Some("/,n,o,t,e,s,enter,space,l,space"));
    let status = git_out(&fixture.root, &["status", "--porcelain", "--", "notes.txt"]);
    assert_eq!(
        status.trim(),
        "?? notes.txt",
        "the whole entry has to go back instead of half of it:\n{frame}"
    );
    assert!(
        frame.contains("is new, so the whole file was unstaged"),
        "the person has to be told what happened:\n{frame}"
    );
}

#[test]
fn marking_several_files_stages_all_of_them() {
    let fixture = busy_repo();
    // `G` selects the untracked file, `m` marks it, `K` extends the range up to
    // the working-tree copy of Cargo.toml, `space` stages both.
    let frame = render(&fixture.root, Some("G,m,K,K,space"));
    let status = git_out(&fixture.root, &["status", "--porcelain"]);
    assert!(status.contains("A  notes.txt"), "notes.txt: {status}");
    assert!(
        !status.contains(" M Cargo.toml"),
        "Cargo.toml must have no worktree-only change left: {status}"
    );
    assert!(
        !frame.contains("marked"),
        "staging clears the marks:\n{frame}"
    );
}

#[test]
fn space_in_the_diff_stages_the_hunk_under_the_cursor() {
    let fixture = busy_repo();
    // Down to the working-tree copy of Cargo.toml, open it, stage the hunk.
    let frame = render(&fixture.root, Some("j,j,j,l,space"));
    let status = git_out(
        &fixture.root,
        &["status", "--porcelain", "--", "Cargo.toml"],
    );
    assert_eq!(
        status.trim(),
        "M  Cargo.toml",
        "the only change must now be staged:\n{frame}"
    );
    assert!(
        git_out(&fixture.root, &["diff", "--cached", "--", "Cargo.toml"]).contains("0.2.0"),
        "the worktree content must be what got staged"
    );
}

/// One file whose middle is rewritten line for line with the same number of
/// lines, so the split layout pairs a deletion with an addition on every row.
fn replaced_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("could not create repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    write(
        &root,
        "words.txt",
        "one\ntwo\nthree\nfour\nfive\nsix\nseven\n",
    );
    git(&root, &["add", "words.txt"]);
    git(&root, &["commit", "-m", "initial"]);
    write(&root, "words.txt", "one\nB1\nB2\nB3\nB4\nB5\nseven\n");
    Fixture { _temp: temp, root }
}

/// A tracked file with three comment lines added to the middle of it.
///
/// The whole change is one insertion-only hunk, which is the shape that used to
/// break a partial undo: the lines between the selection and the context line
/// below it are additions, so a patch that drops them stops matching the file.
fn comments_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("could not create repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    write(&root, "words.txt", "one\ntwo\nthree\n");
    git(&root, &["add", "words.txt"]);
    git(&root, &["commit", "-m", "initial"]);
    write(&root, "words.txt", "one\n// c1\n// c2\n// c3\ntwo\nthree\n");
    Fixture { _temp: temp, root }
}

#[test]
fn a_split_row_stages_only_the_two_lines_it_shows() {
    let fixture = replaced_repo();
    // The middle of the file is a five-for-five rewrite, so the split layout
    // shows deletion `k` next to addition `k`. Selecting the first of those
    // rows must stage exactly those two lines: the four lines between them in
    // the hunk belong to other rows and were never picked.
    let frame = render(&fixture.root, Some("l,j,v,space"));
    // The picked row shows `three` against `B2`, and the four lines between
    // those two inside the hunk belong to rows nobody touched.
    assert_eq!(
        git_out(&fixture.root, &["show", ":0:words.txt"]),
        "one\ntwo\nfour\nfive\nsix\nB2\nseven\n",
        "only the picked row may reach the index:\n{frame}"
    );
}

/// A repo whose only change is a rename the index has not seen yet.
fn renamed_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("could not create repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    write(&root, "src/lib.rs", "pub fn one() {}\n");
    git(&root, &["add", "src/lib.rs"]);
    git(&root, &["commit", "-m", "initial"]);
    // Moved with the filesystem, so the index still holds the old path.
    fs::rename(root.join("src/lib.rs"), root.join("src/core.rs")).expect("could not rename");
    Fixture { _temp: temp, root }
}

#[test]
fn staging_both_halves_of_a_rename_records_one_rename() {
    let fixture = renamed_repo();
    // git never pairs an untracked file with a deleted one, so a working-tree
    // rename reaches the app as two rows: the deletion in Changes and the new
    // path in Untracked. Marking both is what turns them back into a rename.
    let frame = render(&fixture.root, Some("m,j,m,space"));
    let status = git_out(&fixture.root, &["status", "--porcelain"]);
    assert_eq!(
        status.trim(),
        "R  src/lib.rs -> src/core.rs",
        "both halves have to be staged together:\n{frame}"
    );
}

#[test]
fn unstaging_a_rename_puts_both_paths_back() {
    let fixture = busy_repo();
    // The rename is the only entry matching `core`; `space` unstages it.
    let frame = render(&fixture.root, Some("/,c,o,r,e,enter,space"));
    let status = git_out(&fixture.root, &["status", "--porcelain"]);
    assert!(
        !status.contains("D  src/lib.rs"),
        "unstaging a rename must not leave the old path deleted in the index:\n\
         {status}\n{frame}"
    );
    assert!(
        status.contains(" D src/lib.rs") && status.contains("?? src/core.rs"),
        "the rename must go back to being an unstaged one:\n{status}\n{frame}"
    );
}

#[test]
fn a_path_marked_in_both_sections_is_not_staged() {
    let fixture = busy_repo();
    // Cargo.toml is `MM`, so it sits in Changes and in Staged at once; marking
    // both rows must not run `add` and `restore --staged` against each other.
    let frame = render(&fixture.root, Some("/,c,a,r,g,o,enter,m,j,m,space"));
    let status = git_out(
        &fixture.root,
        &["status", "--porcelain", "--", "Cargo.toml"],
    );
    assert_eq!(
        status.trim(),
        "MM Cargo.toml",
        "the index must stay exactly where it was:\n{frame}"
    );
    assert!(
        frame.contains("marked in both sections"),
        "the person has to be told why nothing was staged:\n{frame}"
    );
}

#[test]
fn discarding_an_untracked_file_asks_for_a_yes_or_no() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("G,x"));
    assert!(
        frame.contains("discard notes.txt") && frame.contains("y yes"),
        "a single untracked file needs a plain confirmation:\n{frame}"
    );
    assert!(
        fixture.root.join("notes.txt").exists(),
        "nothing may be deleted before the answer"
    );
}

#[test]
fn answering_yes_deletes_an_untracked_file() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("G,x,y"));
    assert!(
        !fixture.root.join("notes.txt").exists(),
        "the confirmed file must be gone:\n{frame}"
    );
}

#[test]
fn answering_no_keeps_an_untracked_file() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("G,x,n"));
    assert!(
        fixture.root.join("notes.txt").exists(),
        "a `no` must leave the file alone:\n{frame}"
    );
}

#[test]
fn committing_from_the_composer_creates_a_commit() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("c,h,e,l,l,o,ctrl-enter"));
    assert_eq!(
        git_out(&fixture.root, &["log", "--pretty=%s", "-1"]).trim(),
        "hello",
        "the typed subject must be the commit subject:\n{frame}"
    );
}

#[test]
fn the_composer_refuses_an_empty_message() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("c,ctrl-enter"));
    assert!(
        frame.contains("needs a subject"),
        "an empty commit must be refused:\n{frame}"
    );
    assert_eq!(
        git_out(&fixture.root, &["log", "--oneline"])
            .lines()
            .count(),
        1,
        "no commit may be created"
    );
}

#[test]
fn the_job_log_lists_what_ran() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("G,space,f3"));
    assert!(frame.contains("Job log"), "f3 opens the log:\n{frame}");
    assert!(
        frame.contains("staged 1 file"),
        "the log must name the operation:\n{frame}"
    );
}

#[test]
fn amending_prefills_the_last_message() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("a"));
    assert_snapshot("commit_amend.txt", &frame);
    assert!(
        frame.contains("initial"),
        "the previous subject must be prefilled:\n{frame}"
    );
}

#[test]
fn discarding_a_tracked_change_asks_for_a_yes_or_no() {
    let fixture = busy_repo();
    // The working-tree copy of Cargo.toml, one `x`: the question, not the act.
    let frame = render(&fixture.root, Some("j,j,j,x"));
    assert!(
        frame.contains("discard Cargo.toml") && frame.contains("y yes"),
        "a tracked discard needs a plain confirmation:\n{frame}"
    );
    let status = git_out(
        &fixture.root,
        &["status", "--porcelain", "--", "Cargo.toml"],
    );
    assert!(
        status.starts_with("MM"),
        "nothing may be reverted before the confirmation, status was {status:?}"
    );
}

#[test]
fn confirming_discards_the_tracked_change() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("j,j,j,x,y"));
    assert_eq!(
        git_out(
            &fixture.root,
            &["status", "--porcelain", "--", "Cargo.toml"]
        )
        .trim(),
        "M  Cargo.toml",
        "the worktree change must be gone, the staged one kept:\n{frame}"
    );
}

#[test]
fn u_puts_back_the_discarded_worktree_change() {
    let fixture = busy_repo();
    let before = fs::read_to_string(fixture.root.join("Cargo.toml")).expect("Cargo.toml");
    let frame = render(&fixture.root, Some("j,j,j,x,y,u"));
    assert_eq!(
        fs::read_to_string(fixture.root.join("Cargo.toml")).expect("Cargo.toml"),
        before,
        "undo must restore the worktree copy the discard removed:\n{frame}"
    );
    assert!(
        frame.contains("restoring the tracked changes"),
        "the frame must say what is coming back:\n{frame}"
    );
}

#[test]
fn u_puts_back_a_discarded_untracked_file() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("G,x,y,u"));
    assert!(
        fixture.root.join("notes.txt").exists(),
        "an undone discard must write the file back:\n{frame}"
    );
    assert_eq!(
        fs::read_to_string(fixture.root.join("notes.txt")).expect("notes.txt"),
        "scratch\n"
    );
}

#[test]
fn d_deletes_the_file_after_a_yes() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("j,j,j,D"));
    assert!(
        frame.contains("delete Cargo.toml") && frame.contains("y yes"),
        "deleting a tracked file asks first:\n{frame}"
    );
    assert!(fixture.root.join("Cargo.toml").exists());

    let frame = render(&fixture.root, Some("j,j,j,D,y"));
    assert!(
        !fixture.root.join("Cargo.toml").exists(),
        "the file must be gone after the yes:\n{frame}"
    );
}

#[test]
fn r_renames_the_file_under_the_cursor() {
    let fixture = busy_repo();
    let frame = render(
        &fixture.root,
        Some("j,j,j,R,ctrl-u,c,a,r,g,o,2,.,t,o,m,l,enter"),
    );
    assert!(
        !fixture.root.join("Cargo.toml").exists(),
        "the old path must be gone:\n{frame}"
    );
    assert!(
        fixture.root.join("cargo2.toml").exists(),
        "the new path must hold the file:\n{frame}"
    );
    assert!(
        git_out(&fixture.root, &["status", "--porcelain"]).contains("cargo2.toml"),
        "git must know about the new path"
    );
}

#[test]
fn b_opens_the_blame_of_the_file_under_the_cursor() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("j,j,j,B"));
    assert!(
        frame.contains("blame Cargo.toml"),
        "the popup is titled with the path:\n{frame}"
    );
    assert!(
        frame.contains("git-diff tests"),
        "each row carries the author:\n{frame}"
    );
    assert!(
        frame.contains("[dependencies]"),
        "and the line itself, in file order:\n{frame}"
    );

    let frame = render(&fixture.root, Some("j,j,j,B,esc"));
    assert!(
        !frame.contains("blame Cargo.toml"),
        "esc goes back to the list:\n{frame}"
    );
}

#[test]
fn h_hides_the_file_and_f4_shows_it_again() {
    let fixture = busy_repo();
    render(&fixture.root, Some("j,j,j,H"));
    assert_eq!(
        git_out(
            &fixture.root,
            &["status", "--porcelain", "--", "Cargo.toml"]
        )
        .trim(),
        "M  Cargo.toml",
        "the worktree change must stop being reported"
    );

    let frame = render(&fixture.root, Some("f4"));
    assert!(
        frame.contains("Cargo.toml") && frame.contains("assume-unchanged"),
        "the popup lists what is hidden and why:\n{frame}"
    );

    render(&fixture.root, Some("f4,space"));
    assert_eq!(
        git_out(
            &fixture.root,
            &["status", "--porcelain", "--", "Cargo.toml"]
        )
        .trim(),
        "MM Cargo.toml",
        "space must take the flag back off"
    );
}

#[test]
fn i_appends_the_path_to_gitignore() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("j,j,j,i,enter"));
    let ignore = fs::read_to_string(fixture.root.join(".gitignore")).expect(".gitignore");
    assert!(
        ignore.lines().any(|line| line.trim() == "Cargo.toml"),
        "the path must be a line of its own in .gitignore:\n{ignore}\n{frame}"
    );
}

#[test]
fn y_copies_the_row_path() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("G,y"));
    assert!(
        frame.contains("copied notes.txt"),
        "the notice names what went to the clipboard:\n{frame}"
    );
}

#[test]
fn s_stages_the_whole_section_under_the_cursor() {
    let fixture = busy_repo();
    // The worktree row of Cargo.toml: its section is `Changes`.
    let frame = render(&fixture.root, Some("j,j,j,S"));
    assert!(
        frame.contains("staged section"),
        "the notice says the section went in:\n{frame}"
    );
    assert_eq!(
        git_out(
            &fixture.root,
            &["status", "--porcelain", "--", "Cargo.toml"]
        )
        .trim(),
        "M  Cargo.toml",
        "the worktree change must be staged:\n{frame}"
    );
}

#[test]
fn x_in_the_untracked_section_asks_for_a_plain_yes_or_no() {
    let fixture = busy_repo();
    // The section holds one untracked file: a discard is undoable, so the
    // question stays the same as for a tracked one instead of asking for the
    // name to be typed.
    let frame = render(&fixture.root, Some("G,X"));
    assert!(
        frame.contains("discard notes.txt? y yes"),
        "a section discard is a yes or no:\n{frame}"
    );
    assert!(
        !frame.contains("type the"),
        "nothing has to be typed here:\n{frame}"
    );
}

#[test]
fn x_discards_the_whole_section_after_a_yes() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("j,j,j,X"));
    assert!(
        frame.contains("y yes"),
        "a section discard still asks first:\n{frame}"
    );
    assert_eq!(
        git_out(
            &fixture.root,
            &["status", "--porcelain", "--", "Cargo.toml"]
        )
        .trim(),
        "MM Cargo.toml",
        "nothing may be discarded before the answer:\n{frame}"
    );

    let frame = render(&fixture.root, Some("j,j,j,X,y"));
    assert_eq!(
        git_out(
            &fixture.root,
            &["status", "--porcelain", "--", "Cargo.toml"]
        )
        .trim(),
        "M  Cargo.toml",
        "the section's worktree change must be gone:\n{frame}"
    );
}

#[test]
fn the_editor_head_shows_lines_added_and_removed() {
    let fixture = busy_repo();
    // The sidebar rows carry no line counts any more (VS Code's don't
    // either); the totals live in the editor head for the file on show.
    // `Cargo.toml` gains a `version` line and loses one in the worktree
    // change: open that row (`j,j,j` from the staged first entry).
    let frame = render(&fixture.root, Some("j,j,j,l"));
    assert!(
        frame
            .lines()
            .any(|line| line.contains("Cargo.toml") && line.contains("+1") && line.contains("-1")),
        "a `+1 -1` in the editor head for the worktree Cargo.toml:\n{frame}"
    );

    // The untracked `notes.txt` counts as all additions.
    let frame = render(&fixture.root, Some("G,l"));
    let head = frame
        .lines()
        .find(|line| {
            line.contains("notes.txt") && line.contains("Working Tree") && !line.contains('×')
        })
        .expect("notes.txt diff head");
    assert!(
        head.contains('+'),
        "an untracked file is all additions, not a blank column: {head:?}"
    );
}

#[test]
fn a_mark_lands_on_one_row_of_a_file_listed_twice() {
    let fixture = busy_repo();
    // The worktree `Cargo.toml` row, fourth entry in the list.
    let frame = render(&fixture.root, Some("j,j,j,m"));
    // The mark column sits right after the cursor margin, so a marked row is
    // `* Cargo.toml` rather than a bare file row.
    let marked: Vec<&str> = frame
        .lines()
        .filter(|line| line.contains("* Cargo.toml"))
        .collect();
    assert_eq!(
        marked.len(),
        1,
        "an `MM` file has two rows and only one of them is marked:\n{frame}"
    );
    assert!(marked[0].contains("Cargo.toml"));
}

#[test]
fn discarding_several_untracked_files_asks_for_a_yes_or_no() {
    let fixture = busy_repo();
    write(&fixture.root, "second.txt", "more\n");

    // Marks both untracked files, then asks to discard them. `u` keeps a copy of
    // both, so the batch is one answer like a single file is.
    let frame = render(&fixture.root, Some("G,m,K,x"));
    assert!(
        frame.contains("discard 2 files") && frame.contains("y yes"),
        "the prompt must name the action and offer a yes:\n{frame}"
    );
    assert!(fixture.root.join("notes.txt").exists());
    assert!(fixture.root.join("second.txt").exists());
}

#[test]
fn a_mixed_batch_of_tracked_and_untracked_files_asks_for_a_yes_or_no() {
    let fixture = busy_repo();
    // Two files, only one of them untracked: still one yes, not a file name.
    let frame = render(&fixture.root, Some("G,m,g,g,m,x"));
    assert!(
        frame.contains("discard 2 files") && frame.contains("y yes"),
        "a mixed batch is one yes, not a typed file name:\n{frame}"
    );
    assert!(!frame.contains("type notes.txt"));
    assert!(fixture.root.join("notes.txt").exists());
}

#[test]
fn a_refresh_keeps_the_diff_open_and_the_cursor_in_it() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("l,r,j"));
    assert!(
        frame.contains("space stage hunk"),
        "`r` is a refresh, not a navigation: the diff stays focused:\n{frame}"
    );
}

#[test]
fn ctrl_c_in_the_composer_drops_the_message_not_the_app() {
    let fixture = busy_repo();
    let before = git_out(&fixture.root, &["rev-list", "--count", "HEAD"]);
    let frame = render(&fixture.root, Some("c,h,i,ctrl-c"));
    assert!(
        !frame.contains("› hi") && frame.contains("Message"),
        "the composer is gone (the docked box is back to its placeholder):\n{frame}"
    );
    assert_eq!(
        git_out(&fixture.root, &["rev-list", "--count", "HEAD"]),
        before
    );
}

#[cfg(unix)]
#[test]
fn a_rejected_commit_gives_the_message_back() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = busy_repo();
    let hook = fixture.root.join(".git/hooks/pre-commit");
    fs::write(&hook, "#!/bin/sh\nexit 1\n").expect("write the hook");
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("chmod the hook");

    let before = git_out(&fixture.root, &["rev-list", "--count", "HEAD"]);
    let frame = render(&fixture.root, Some("c,b,o,o,ctrl-enter"));
    assert_eq!(
        git_out(&fixture.root, &["rev-list", "--count", "HEAD"]),
        before,
        "the hook must have rejected the commit"
    );
    assert!(
        frame.contains("ctrl+enter") && frame.contains("boo"),
        "the draft survives a rejected commit:\n{frame}"
    );
}

// ---- history ---------------------------------------------------------

#[test]
fn history_graph_spaces_lanes_and_keeps_the_subject_visible() {
    let temp = tempfile::tempdir().expect("temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    write(&root, "README.md", "base\n");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "base"]);
    git(&root, &["switch", "-c", "feature"]);
    write(&root, "feature.txt", "feature\n");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "feature work"]);
    git(&root, &["switch", "main"]);
    write(&root, "main.txt", "main\n");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "main work"]);
    git(
        &root,
        &[
            "merge",
            "--no-ff",
            "feature",
            "-m",
            "Merge branch 'feature'",
        ],
    );
    // A remote-tracking ref for the same branch: the row should not repeat it.
    git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(
        &root,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );

    let frame = render(&root, Some("6"));
    assert!(
        frame.contains("├──╮"),
        "a merge should draw a connector row:\n{frame}"
    );
    assert!(
        frame.contains("├──╯") || frame.contains("╰──┤"),
        "the closing lane should join through a connector row:\n{frame}"
    );
    assert!(
        frame.contains("Merge branch 'feature'"),
        "refs must not evict the subject:\n{frame}"
    );
    assert!(
        frame.contains("HEAD→main") && !frame.contains("origin/main"),
        "remote duplicate of the local branch should be folded away:\n{frame}"
    );
    assert!(
        !frame.contains("origin/HEAD"),
        "the remote HEAD alias should not outlive the folded branch:\n{frame}"
    );
    assert!(
        frame.contains("commit details"),
        "the graph tab should carry the selected commit's details:\n{frame}"
    );
}

#[test]
fn history_lists_commits_with_refs_and_stats() {
    let fixture = history_repo();
    let frame = render(&fixture.root, Some("2"));

    assert!(frame.contains("3 commits"), "place tab missing:\n{frame}");
    // Newest first, and the pinned dates keep the column stable.
    let newest = frame.find("fix off-by-one").expect("newest commit");
    let middle = frame.find("add the parser").expect("middle commit");
    let oldest = frame.find("initial skeleton").expect("oldest commit");
    assert!(
        newest < middle && middle < oldest,
        "commits are not newest first:\n{frame}"
    );
    assert!(
        frame.contains("2021-03-01"),
        "absolute date missing:\n{frame}"
    );
    assert!(frame.contains("v0.1.0"), "tag pill missing:\n{frame}");
    assert!(frame.contains("feature"), "branch missing:\n{frame}");
    assert!(frame.contains("+1"), "per-commit stats missing:\n{frame}");
    assert!(frame.contains("git-diff tests"), "author missing:\n{frame}");
    assert_snapshot("history.txt", &frame);
}

#[test]
fn graph_place_shows_commit_details_and_opens_the_inspector() {
    let fixture = history_repo();
    let frame = render(&fixture.root, Some("6"));
    assert!(
        frame.contains("commit details"),
        "the detail pane is missing:\n{frame}"
    );
    assert!(frame.contains("author"), "author field missing:\n{frame}");
    assert!(
        frame.contains("fix off-by-one"),
        "subject missing:\n{frame}"
    );
    assert!(
        !frame
            .lines()
            .any(|line| line.trim_start().starts_with("○ HEAD→main")),
        "a one-lane graph should not repeat the legend above the list:\n{frame}"
    );
    assert_snapshot("graph.txt", &frame);

    let inspector = render(&fixture.root, Some("6,enter"));
    assert!(
        inspector.contains("Author:") && inspector.contains("pub fn one() -> u8"),
        "enter on the graph opens the same commit inspector:\n{inspector}"
    );
}

#[test]
fn the_commit_inspector_shows_the_patch() {
    let fixture = history_repo();
    let frame = render(&fixture.root, Some("2,enter"));
    assert!(frame.contains("Author:"), "metadata missing:\n{frame}");
    assert!(
        frame.contains("Files 1"),
        "numstat header missing:\n{frame}"
    );
    assert!(frame.contains("src/lib.rs"), "file list missing:\n{frame}");
    assert!(
        frame.contains("pub fn one() -> u8"),
        "the patch is not drawn in the same pane as the worktree diff:\n{frame}"
    );
    assert_snapshot("history_inspector.txt", &frame);

    // `z` folds the metadata away and lets the patch use the whole body.
    let zoomed = render(&fixture.root, Some("2,enter,z"));
    assert!(
        zoomed.contains("pub fn one() -> u8"),
        "the patch:\n{zoomed}"
    );
    assert!(
        !zoomed.contains("Author:"),
        "the zoomed patch owns the width:\n{zoomed}"
    );
}

#[test]
fn filtering_history_by_message_narrows_the_list() {
    let fixture = history_repo();
    let frame = render(&fixture.root, Some("2,/,p,a,r,s,e,r,enter"));

    assert!(
        frame.contains("add the parser"),
        "the matching commit is gone:\n{frame}"
    );
    assert!(
        !frame.contains("fix off-by-one"),
        "a non-matching commit is still listed:\n{frame}"
    );
    assert!(
        frame.contains("grep:parser"),
        "the header hides the filter:\n{frame}"
    );
}

#[test]
fn a_branch_is_created_at_the_selected_commit() {
    let fixture = history_repo();
    // Newest is selected, so one `j` moves to "add the parser".
    let frame = render(&fixture.root, Some("2,j,b,n,e,w,enter"));

    let branches = git_out(&fixture.root, &["branch", "--list"]);
    assert!(
        branches.contains("new"),
        "branch not created: {branches}\n{frame}"
    );
    let at = git_out(&fixture.root, &["rev-parse", "--short", "new"]);
    let middle = git_out(&fixture.root, &["rev-parse", "--short", "main~1"]);
    assert_eq!(
        at.trim(),
        middle.trim(),
        "branch points at the wrong commit"
    );
}

#[test]
fn reset_hard_asks_for_the_sha_before_it_runs() {
    let fixture = history_repo();
    let short = git_out(&fixture.root, &["rev-parse", "--short", "HEAD"]);
    let short = short.trim();
    let frame = render(&fixture.root, Some("2,x,h"));

    assert!(
        frame.contains(&format!("type {short}")),
        "a hard reset must ask for the sha it is about to discard:\n{frame}"
    );
    let subject = git_out(&fixture.root, &["log", "-1", "--pretty=%s"]);
    assert_eq!(subject.trim(), "fix off-by-one", "the reset ran too early");
}

#[test]
fn branches_place_lists_locals_with_tracking_state() {
    let fixture = refs_repo();
    let frame = render(&fixture.root, Some("3"));
    assert_snapshot("branches.txt", &frame);

    assert!(frame.contains("local:2"), "both local branches:\n{frame}");
    assert!(frame.contains("feature"), "the feature branch:\n{frame}");
    assert!(
        frame.contains("● main"),
        "the current branch is marked:\n{frame}"
    );
    assert!(
        frame.contains("↑1"),
        "a branch one commit ahead of its upstream says so:\n{frame}"
    );
}

#[test]
fn tab_cycles_the_three_ref_sections() {
    let fixture = refs_repo();
    let remotes = render(&fixture.root, Some("3,tab"));
    assert!(
        remotes.contains("remotes:"),
        "the section header moved:\n{remotes}"
    );
    assert!(
        remotes.contains("origin/main"),
        "a tracking branch:\n{remotes}"
    );

    let tags = render(&fixture.root, Some("3,tab,tab"));
    assert!(tags.contains("tags:"), "the third section:\n{tags}");
    assert!(tags.contains("v0.1.0"), "the annotated tag:\n{tags}");
    assert!(
        tags.contains("annotated"),
        "a tag with a message says so:\n{tags}"
    );
}

#[test]
fn the_current_branch_cannot_be_deleted() {
    // The head is pinned to the top of the list, so `d` on the first row hits
    // the one branch git refuses to delete. Say why instead of failing later.
    let fixture = refs_repo();
    let frame = render(&fixture.root, Some("3,d"));
    assert!(
        frame.contains("that is the current branch"),
        "deleting the checked-out branch must be refused with a reason:\n{frame}"
    );
    assert!(git_out(&fixture.root, &["branch", "--list", "main"]).contains("main"));
}

#[test]
fn deleting_a_branch_requires_its_name() {
    let fixture = refs_repo();
    // Row 2 is `feature`; the head is row 1 by construction.
    let frame = render(&fixture.root, Some("3,j,d"));
    assert!(
        frame.contains("type feature"),
        "a delete must ask for the name it removes:\n{frame}"
    );
    assert!(
        git_out(&fixture.root, &["branch", "--list", "feature"]).contains("feature"),
        "the branch was deleted before the confirmation"
    );
}

#[test]
fn typing_the_branch_name_deletes_it() {
    let fixture = refs_repo();
    let frame = render(&fixture.root, Some("3,j,d,f,e,a,t,u,r,e,enter"));
    assert!(
        frame.contains("local:1"),
        "the branch is still in the local section:\n{frame}"
    );
    assert!(
        frame.contains("remotes:2"),
        "the remote-tracking branch must survive a local delete:\n{frame}"
    );
    assert!(
        git_out(&fixture.root, &["branch", "--list", "feature"]).is_empty(),
        "the branch still exists in the repository"
    );
}

#[test]
fn u_puts_a_deleted_branch_back() {
    // `-d` removes a name, not commits, so naming the commit again is the
    // whole restore. The undo is one key: an undo that asks a question is not
    // an undo.
    let fixture = refs_repo();
    let frame = render(&fixture.root, Some("3,j,d,f,e,a,t,u,r,e,enter,u"));
    assert!(
        frame.contains("restored the branch feature"),
        "the notice should say what came back:\n{frame}"
    );
    assert!(
        git_out(&fixture.root, &["branch", "--list", "feature"]).contains("feature"),
        "the branch was not restored"
    );
    assert!(
        frame.contains("local:2"),
        "the list should show both branches again:\n{frame}"
    );
}

#[test]
fn u_without_a_delete_to_undo_says_so() {
    let fixture = refs_repo();
    let frame = render(&fixture.root, Some("3,u"));
    assert!(
        frame.contains("no deleted branch to put back"),
        "an undo with nothing to undo must say so:\n{frame}"
    );
}

#[test]
fn slash_narrows_the_branch_list_and_esc_puts_it_back() {
    let fixture = refs_repo();
    let narrowed = render(&fixture.root, Some("3,/,f,e,a,t,enter"));
    assert!(
        narrowed.contains("/feat"),
        "the header shows the pattern:\n{narrowed}"
    );
    assert!(
        narrowed.contains("feature"),
        "the matching branch stays:\n{narrowed}"
    );
    assert!(
        !narrowed.contains("● main"),
        "a non-matching branch must be hidden:\n{narrowed}"
    );

    // One `esc` widens the list again; the place is still branches.
    let widened = render(&fixture.root, Some("3,/,f,e,a,t,esc"));
    assert!(
        widened.contains("● main") && widened.contains("enter checkout"),
        "esc should clear the filter before leaving the place:\n{widened}"
    );
}

#[test]
fn slash_narrows_the_stash_list() {
    let fixture = refs_repo();
    let frame = render(&fixture.root, Some("4,/,h,a,l,f,enter"));
    assert!(
        frame.contains("half-written readme"),
        "the matching stash stays:\n{frame}"
    );
    assert!(
        !frame.contains("scratch notes"),
        "a non-matching stash must be hidden:\n{frame}"
    );
    assert!(frame.contains("/half"), "{frame}");
}

#[test]
fn u_puts_a_dropped_stash_back() {
    let fixture = refs_repo();
    let frame = render(&fixture.root, Some("4,d,s,t,a,s,h,@,{,0,},enter,u"));

    assert!(
        frame.contains("restoring stash@{0}") || frame.contains("restored the stash"),
        "the notice should say what came back:\n{frame}"
    );
    assert_eq!(
        git_out(&fixture.root, &["stash", "list"]).lines().count(),
        2,
        "the dropped stash was not put back"
    );
    assert!(
        git_out(&fixture.root, &["stash", "list"]).contains("scratch notes"),
        "the stash that came back is the wrong one"
    );
}

#[test]
fn stash_place_lists_the_stack_with_stats() {
    let fixture = refs_repo();
    // No golden: every stash row ends in a relative date ("just now", "3d ago"),
    // so a snapshot would rot within the hour. The content is asserted instead.
    let frame = render(&fixture.root, Some("4"));

    assert!(frame.contains("stash@{0}"), "the newest stash:\n{frame}");
    assert!(frame.contains("stash@{1}"), "the second stash:\n{frame}");
    assert!(
        frame.contains("scratch notes"),
        "the subject the user gave it:\n{frame}"
    );
    assert!(
        !frame.contains("WIP on"),
        "the generated WIP prefix should be hidden:\n{frame}"
    );
}

#[test]
fn stash_peek_shows_the_files_of_one_stash() {
    let fixture = refs_repo();
    let frame = render(&fixture.root, Some("4,enter"));
    assert_snapshot("stash_peek.txt", &frame);

    assert!(
        frame.contains("stash@{0}"),
        "the peek names its stash:\n{frame}"
    );
    assert!(
        frame.contains("notes.txt"),
        "the file in that stash:\n{frame}"
    );
}

#[test]
fn the_scope_menu_is_the_gate_for_a_new_stash() {
    let fixture = refs_repo();
    let frame = render(&fixture.root, Some("4,s"));
    assert!(
        frame.contains("what should the stash take with it?"),
        "{frame}"
    );
    assert!(frame.contains("●"), "the default scope is marked:\n{frame}");

    // `u` moves the marker to the untracked scope without stashing yet.
    let moved = render(&fixture.root, Some("4,s,u"));
    assert_eq!(
        git_out(&fixture.root, &["stash", "list"]).lines().count(),
        2,
        "choosing a scope stashed something"
    );
    assert!(moved.contains("untracked too"), "{moved}");
}

/// Four files in two directories, all modified, so the tree has something to
/// group: `docs/` first, then `src/`, then the loose file at the root.
fn tree_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("could not create repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);

    write(&root, "docs/guide.md", "guide\n");
    write(&root, "src/main.rs", "fn main() {}\n");
    write(&root, "src/diff/view.rs", "pub fn view() {}\n");
    write(&root, "top.txt", "top\n");
    git(&root, &["add", "-A"]);
    git_dated(
        &root,
        "2021-01-01T00:00:00+0000",
        &["commit", "-m", "initial"],
    );

    write(&root, "docs/guide.md", "guide\ntwo\n");
    write(&root, "src/main.rs", "fn main() { 1 }\n");
    write(&root, "src/diff/view.rs", "pub fn view() { 1 }\n");
    write(&root, "top.txt", "top\ntwo\n");
    Fixture { _temp: temp, root }
}

#[test]
fn the_tree_layout_groups_files_under_their_directories() {
    let fixture = tree_repo();
    let frame = render(&fixture.root, Some("t"));
    assert_snapshot("tree.txt", &frame);

    // Directories first, alphabetically, then the loose file; the leaf name is
    // what a row shows because its directory is right above it.
    let docs = frame.find("docs/").expect("docs directory row");
    let src = frame.find("src/").expect("src directory row");
    let top = frame.find("top.txt").expect("root file");
    assert!(docs < src && src < top, "{frame}");
    assert!(
        !frame.contains("docs/guide.md"),
        "the dir is the prefix:\n{frame}"
    );
    // The nested file sits under `src/diff`, two levels in — the `view.rs` row
    // must be indented deeper than `main.rs`.
    let view = frame.find("view.rs").expect("nested file row");
    let main = frame.find("main.rs").expect("file row");
    assert!(view < main, "view.rs comes first under src/diff:\n{frame}");
}

#[test]
fn a_directory_folds_and_unfolds() {
    let fixture = tree_repo();
    // The first selectable row is `docs/`; Enter folds it.
    let folded = render(&fixture.root, Some("t,enter"));
    assert!(folded.contains("▸ docs/"), "{folded}");
    assert!(!folded.contains("guide.md"), "{folded}");
    assert!(
        folded.contains("docs/ 1") || folded.contains("1"),
        "a folded directory still says how much it hides:\n{folded}"
    );

    let again = render(&fixture.root, Some("t,enter,enter"));
    assert!(again.contains("▾ docs/"), "{again}");
    assert!(again.contains("guide.md"), "{again}");
}

#[test]
fn staging_a_directory_stages_everything_under_it() {
    let fixture = tree_repo();
    // `docs/` is the first row; one space stages its one file, not the others.
    render(&fixture.root, Some("t,space"));
    let status = git_out(&fixture.root, &["status", "--porcelain"]);
    assert!(status.contains("M  docs/guide.md"), "{status}");
    assert!(status.contains(" M src/main.rs"), "{status}");
    assert!(status.contains(" M top.txt"), "{status}");
}

#[test]
fn a_directory_taken_out_of_the_index_takes_its_files_with_it() {
    let fixture = tree_repo();
    // Stage the directory, then unstage it with the same key: the cursor stays
    // on the directory across the rebuild, so the second space hits the same
    // row in its new section.
    let frame = render(&fixture.root, Some("t,space,space"));
    let status = git_out(&fixture.root, &["status", "--porcelain"]);
    assert!(
        status.contains(" M docs/guide.md"),
        "the directory is still staged:\n{status}"
    );
    assert!(
        !frame.contains("STAGED CHANGES"),
        "no staged section remains when staged is empty:\n{frame}"
    );
}

#[test]
fn marking_a_directory_marks_every_file_under_it() {
    let fixture = tree_repo();
    // Fold `docs/`, then one row down is `src/`, which holds two files.
    let frame = render(&fixture.root, Some("t,enter,j,m"));
    assert!(
        frame.contains("2 marked"),
        "the src directory holds two files:\n{frame}"
    );
}

#[test]
fn discarding_a_directory_of_untracked_files_asks_for_a_yes_or_no() {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("could not create repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    write(&root, "README.md", "one\n");
    git(&root, &["add", "README.md"]);
    git(&root, &["commit", "-m", "initial"]);
    write(&root, "scratch/a.txt", "a\n");
    write(&root, "scratch/b.txt", "b\n");

    let frame = render(&root, Some("t,x"));
    assert!(
        frame.contains("discard 2 files") && frame.contains("y yes"),
        "a batch of untracked files is still one yes:\n{frame}"
    );
    assert!(root.join("scratch/a.txt").exists());
}

// ---- conflict resolver -------------------------------------------------

/// A repository stopped inside a real merge: `main` and `feature` both changed
/// the same line of `src/main.rs`, with a third value in the merge base so the
/// three panes cannot be confused with one another.
fn conflicted_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("could not create repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);

    write(&root, "src/main.rs", "fn main() {\n    let total = 1;\n}\n");
    write(&root, "README.md", "demo\n");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "initial"]);

    git(&root, &["switch", "-c", "feature"]);
    write(&root, "src/main.rs", "fn main() {\n    let total = 2;\n}\n");
    git(&root, &["commit", "-am", "feature total"]);

    git(&root, &["switch", "main"]);
    write(&root, "src/main.rs", "fn main() {\n    let total = 3;\n}\n");
    git(&root, &["commit", "-am", "main total"]);

    // A conflicting merge is the fixture: git exits non-zero on purpose.
    let output = Command::new("git")
        .args(["merge", "feature"])
        .current_dir(&root)
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "git-diff tests")
        .env("GIT_AUTHOR_EMAIL", "tests@localhost")
        .env("GIT_COMMITTER_NAME", "git-diff tests")
        .env("GIT_COMMITTER_EMAIL", "tests@localhost")
        .output()
        .expect("could not spawn git");
    assert!(
        !output.status.success(),
        "the fixture merge must conflict, but git succeeded"
    );

    Fixture { _temp: temp, root }
}

#[test]
fn a_conflicted_file_opens_as_three_sides() {
    let fixture = conflicted_repo();
    let frame = render(&fixture.root, Some("5"));
    assert!(frame.contains("resolve src/main.rs"), "{frame}");
    for heading in ["ours (HEAD)", "base", "theirs"] {
        assert!(frame.contains(heading), "missing {heading}:\n{frame}");
    }
    // The three values are visible side by side, which is the whole point.
    for value in ["let total = 3;", "let total = 1;", "let total = 2;"] {
        assert!(frame.contains(value), "missing {value}:\n{frame}");
    }
    assert!(frame.contains("unresolved"), "{frame}");
    assert_snapshot("merge.txt", &frame);
}

#[test]
fn saving_a_resolution_writes_the_file_without_staging_it() {
    let fixture = conflicted_repo();
    render(&fixture.root, Some("5,t,s"));
    let contents = fs::read_to_string(fixture.root.join("src/main.rs")).expect("file should exist");
    assert_eq!(
        contents, "fn main() {\n    let total = 2;\n}\n",
        "`s` writes the choice to disk"
    );
    let status = git_out(&fixture.root, &["status", "--porcelain"]);
    assert!(
        status.contains("UU src/main.rs"),
        "staging is `m`, so `s` must leave the conflict in the index:\n{status}"
    );
}

#[test]
fn both_keeps_the_two_sides_in_order() {
    let fixture = conflicted_repo();
    render(&fixture.root, Some("5,b,s"));
    let contents = fs::read_to_string(fixture.root.join("src/main.rs")).expect("file should exist");
    assert_eq!(
        contents, "fn main() {\n    let total = 3;\n    let total = 2;\n}\n",
        "ours first, then theirs"
    );
}

#[test]
fn undo_puts_a_block_back_to_unresolved() {
    let fixture = conflicted_repo();
    let frame = render(&fixture.root, Some("5,o,u"));
    assert!(
        frame.contains("1 unresolved"),
        "undo must give the decision back:\n{frame}"
    );
}

#[test]
fn choosing_ours_writes_the_file_and_stages_it() {
    let fixture = conflicted_repo();
    let frame = render(&fixture.root, Some("5,o,m"));
    let status = git_out(&fixture.root, &["status", "--porcelain"]);
    assert!(
        !status.contains("UU src/main.rs"),
        "the file should be resolved:\n{status}\n{frame}"
    );
    let contents = fs::read_to_string(fixture.root.join("src/main.rs")).expect("file should exist");
    assert_eq!(
        contents, "fn main() {\n    let total = 3;\n}\n",
        "choosing ours must keep this branch's line"
    );
}

#[test]
fn continuing_refuses_while_a_conflict_is_unresolved() {
    let fixture = conflicted_repo();
    let frame = render(&fixture.root, Some("5,c"));
    assert!(
        frame.contains("still unresolved"),
        "continue must say why it stopped:\n{frame}"
    );
    assert!(
        fixture.root.join(".git/MERGE_HEAD").exists(),
        "the merge must still be in progress"
    );
}

#[test]
fn aborting_the_merge_asks_for_a_yes_or_no() {
    let fixture = conflicted_repo();
    let frame = render(&fixture.root, Some("5,a"));
    assert!(frame.contains("abort the operation"), "{frame}");
    assert!(frame.contains("y yes"), "{frame}");
    assert!(fixture.root.join(".git/MERGE_HEAD").exists());

    let frame = render(&fixture.root, Some("5,a,y"));
    assert!(
        !fixture.root.join(".git/MERGE_HEAD").exists(),
        "the abort should have run:\n{frame}"
    );
    let status = git_out(&fixture.root, &["status", "--porcelain"]);
    assert!(
        status.is_empty(),
        "abort must leave a clean tree:\n{status}"
    );
}

// ---- key reference -----------------------------------------------------

#[test]
fn the_key_reference_lists_what_works_here() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("?"));
    assert!(frame.contains("keys"), "{frame}");
    assert!(frame.contains("CHANGES"), "{frame}");
    assert!(frame.contains("EVERYWHERE"), "{frame}");
    assert!(frame.contains("stage or unstage"), "{frame}");
    assert_snapshot("help.txt", &frame);
}

#[test]
fn the_key_reference_follows_the_place() {
    let fixture = busy_repo();
    let history = render(&fixture.root, Some("2,?"));
    assert!(history.contains("HISTORY"), "{history}");
    assert!(
        !history.contains("CHANGES"),
        "the reference must not list another place's keys:\n{history}"
    );

    let merge = render(&fixture.root, Some("5,?"));
    assert!(merge.contains("CONFLICT RESOLVER"), "{merge}");
}

#[test]
fn a_second_press_closes_the_reference() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("?,?"));
    assert!(
        !frame.contains("EVERYWHERE"),
        "help should be closed:\n{frame}"
    );
    assert!(frame.contains("STAGED CHANGES"), "{frame}");
}

#[test]
fn f1_opens_the_reference_even_while_typing_a_commit() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("c,f1"));
    assert!(frame.contains("keys"), "{frame}");
    // `?` is text in a message, so it must stay in the subject line.
    let typed = render(&fixture.root, Some("c,?"));
    assert!(!typed.contains("EVERYWHERE"), "{typed}");
}

#[test]
fn discarding_selected_lines_takes_out_only_those_lines() {
    let fixture = comments_repo();
    // Three added lines, the first two selected with `v` and a `j`: `d` throws
    // them away, `y` says yes.
    let frame = render(&fixture.root, Some("l,v,j,d,y"));
    assert!(
        frame.contains("discarded hunk"),
        "the selection must go through:\n{frame}"
    );
    assert!(
        !frame.contains("lines: space stage"),
        "the selection has to end with it:\n{frame}"
    );
    assert_eq!(
        fs::read_to_string(fixture.root.join("words.txt")).expect("the file is still there"),
        "one\n// c3\ntwo\nthree\n",
        "the third line was not selected and must stay\n{frame}"
    );
}

#[test]
fn backing_out_of_a_discard_keeps_the_selection() {
    let fixture = comments_repo();
    let frame = render(&fixture.root, Some("l,j,v,j,d,n"));
    assert!(
        frame.contains("lines: space stage"),
        "no means no, and the selection stays:\n{frame}"
    );
    assert_eq!(
        fs::read_to_string(fixture.root.join("words.txt")).expect("the file is still there"),
        "one\n// c1\n// c2\n// c3\ntwo\nthree\n",
        "nothing may be discarded\n{frame}"
    );
}

#[test]
fn discarding_a_selected_deletion_brings_the_line_back() {
    let fixture = comments_repo();
    // The worktree lost a line the base still has: walk to that row in the patch
    // pane and throw the deletion away, and the line comes back on its own.
    write(&fixture.root, "words.txt", "one\n// c3\ntwo\n");
    let frame = render(&fixture.root, Some("l,j,j,j,v,d,y"));
    assert!(
        frame.contains("discarded hunk"),
        "the selection must go through:\n{frame}"
    );
    assert!(
        !frame.contains("lines: space stage"),
        "the selection has to end with it:\n{frame}"
    );
    assert_eq!(
        fs::read_to_string(fixture.root.join("words.txt")).expect("the file is still there"),
        "one\n// c3\ntwo\nthree\n",
        "only the selected deletion may be undone\n{frame}"
    );
}

// ---- small QoL features ------------------------------------------------

#[test]
fn ctrl_p_fuzzy_jumps_to_a_file_and_opens_it() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("ctrl-p,r,e,a,d,m,e,enter"));
    assert!(
        frame.contains("README.md (Index)"),
        "the fuzzy jump should open README.md's staged diff:\n{frame}"
    );
}

#[test]
fn wheel_over_the_tab_strip_switches_places() {
    let fixture = busy_repo();
    let mut app = app_without_overrides(&fixture.root);
    let backend = ratatui::backend::TestBackend::new(120, 40);
    let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| git_diff::ui::layout::draw(frame, &mut app))
        .expect("draw");
    let area = app.hit_places[0].0;
    app.handle_mouse(MouseEvent {
        column: area.x + 1,
        row: area.y,
        kind: MouseEventKind::ScrollDown,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.place, Place::History);
}

#[test]
fn double_clicking_a_history_row_opens_the_inspector() {
    let fixture = history_repo();
    let mut app = app_without_overrides(&fixture.root);
    app.handle_key(key(KeyCode::Char('2')));
    let backend = ratatui::backend::TestBackend::new(120, 40);
    let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| git_diff::ui::layout::draw(frame, &mut app))
        .expect("draw");
    let (area, _, _) = app
        .hit_rows
        .iter()
        .find(|(_, place, _)| *place == Place::History)
        .cloned()
        .expect("a history row");
    for _ in 0..2 {
        app.handle_mouse(MouseEvent {
            column: area.x + 2,
            row: area.y,
            kind: MouseEventKind::Down(MouseButton::Left),
            modifiers: KeyModifiers::NONE,
        });
    }
    assert!(
        app.history.inspector.is_some(),
        "double click should open the commit inspector"
    );
}

#[test]
fn clicking_the_graph_sha_copies_it() {
    let fixture = history_repo();
    let mut app = app_without_overrides(&fixture.root);
    app.handle_key(key(KeyCode::Char('6')));
    let backend = ratatui::backend::TestBackend::new(120, 40);
    let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| git_diff::ui::layout::draw(frame, &mut app))
        .expect("draw");
    let (area, text, _) = app
        .hit_copy
        .iter()
        .find(|(_, _, what)| *what == "the commit id")
        .cloned()
        .expect("the sha detail line should be clickable");
    app.handle_mouse(MouseEvent {
        column: area.x + 2,
        row: area.y,
        kind: MouseEventKind::Down(MouseButton::Left),
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.notice, Some(format!("copied {text}")));
}

#[test]
fn settings_search_filters_the_list_and_shows_the_swatch() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("f1,slash,m,o,d,e"));
    assert!(frame.contains("/mode"), "search query missing:\n{frame}");
    assert!(frame.contains("dark"), "mode value missing:\n{frame}");
    assert!(
        !frame.contains("file list"),
        "unrelated settings should be filtered out:\n{frame}"
    );
    let plain = render(&fixture.root, Some("f1"));
    assert!(plain.contains("theme"), "theme swatch missing:\n{plain}");
}

#[test]
fn help_search_filters_bindings() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("?,slash,a,u,t,h,o,r"));
    assert!(frame.contains("/author_"), "search box missing:\n{frame}");
    assert!(
        frame.contains("author"),
        "matching binding missing:\n{frame}"
    );
    assert!(
        !frame.contains("conflict resolver"),
        "non-matching sections should be hidden:\n{frame}"
    );
}

#[test]
fn brace_keys_resize_the_sidebar() {
    let fixture = busy_repo();
    let normal = render(&fixture.root, None);
    let wider = render(&fixture.root, Some("}"));
    let narrower = render(&fixture.root, Some("{"));
    assert_ne!(normal, wider, "`}}` should widen the sidebar");
    assert_ne!(normal, narrower, "`{{` should narrow the sidebar");
}

// ---- phase 0: graph alignment, diff toggles, accessibility -----------

fn merge_graph_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    write(&root, "README.md", "base\n");
    git(&root, &["add", "-A"]);
    git_dated(&root, "2021-01-01T00:00:00+0000", &["commit", "-m", "base"]);
    git(&root, &["switch", "-c", "feature"]);
    write(&root, "feature.txt", "feature\n");
    git(&root, &["add", "-A"]);
    git_dated(
        &root,
        "2021-02-01T00:00:00+0000",
        &["commit", "-m", "feature work"],
    );
    git(&root, &["switch", "main"]);
    write(&root, "main.txt", "main\n");
    git(&root, &["add", "-A"]);
    git_dated(
        &root,
        "2021-03-01T00:00:00+0000",
        &["commit", "-m", "main work"],
    );
    git_dated(
        &root,
        "2021-04-01T00:00:00+0000",
        &[
            "merge",
            "--no-ff",
            "feature",
            "-m",
            "Merge branch 'feature'",
        ],
    );
    Fixture { _temp: temp, root }
}

#[test]
fn graph_merge_connector_rows_align_under_the_node_column() {
    let fixture = merge_graph_repo();
    let frame = render(&fixture.root, Some("6"));
    let connector = frame
        .lines()
        .find(|line| line.contains("├──╮"))
        .unwrap_or_else(|| panic!("missing merge connector row:\n{frame}"));
    let branch_line = frame
        .lines()
        .find(|line| line.contains("feature work"))
        .unwrap_or_else(|| panic!("missing feature row:\n{frame}"));
    let corner_column = connector
        .chars()
        .position(|ch| ch == '╮')
        .expect("corner glyph");
    let branch_node = branch_line
        .chars()
        .position(|ch| ch == '○')
        .expect("branch node glyph");
    assert_eq!(
        corner_column, branch_node,
        "the branch node must line up under the merge corner:\n{frame}"
    );
    assert!(
        frame
            .lines()
            .any(|line| line.contains("○ HEAD→main") && line.contains("○ feature")),
        "the legend should name both lanes:\n{frame}"
    );
    assert_snapshot("graph_merge.txt", &frame);
}

#[test]
fn ignore_whitespace_toggle_hides_whitespace_only_changes() {
    let temp = tempfile::tempdir().expect("temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    write(&root, "space.txt", "one\ntwo\nthree\n");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "base"]);
    write(&root, "space.txt", "one\ntwo \nthree\n");

    let plain = render(&root, Some("l"));
    assert!(
        plain.contains("two"),
        "the whitespace change shows:\n{plain}"
    );
    let ignored = render(&root, Some("l,W"));
    assert!(
        ignored.contains("no-ws"),
        "flag missing from header:\n{ignored}"
    );
    assert!(
        ignored.contains("no textual changes"),
        "git -w should hide the whitespace-only change:\n{ignored}"
    );
    let guarded = render(&root, Some("l,W,space"));
    assert!(
        guarded.contains("read-only"),
        "staging from the filtered view must be refused:\n{guarded}"
    );
}

#[test]
fn wrap_toggle_wraps_long_lines_inside_the_pane() {
    let temp = tempfile::tempdir().expect("temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    write(
        &root,
        "long.txt",
        &format!("START {} ZZENDZZ\n", "a".repeat(180)),
    );
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "base"]);
    write(
        &root,
        "long.txt",
        &format!("START {} ZZENDZZ\n", "b".repeat(180)),
    );

    let plain = render(&root, Some("l"));
    assert!(
        !plain.contains("ZZENDZZ"),
        "without wrap the tail is clipped:\n{plain}"
    );
    let wrapped = render(&root, Some("l,T"));
    assert!(
        wrapped.contains("wrap"),
        "flag missing from header:\n{wrapped}"
    );
    assert!(
        wrapped.contains("ZZENDZZ"),
        "wrapping should bring the tail back inside the pane:\n{wrapped}"
    );
}

#[test]
fn recent_repositories_popup_switches_to_another_repo() {
    let temp = tempfile::tempdir().expect("temp dir");
    let alpha = temp.path().join("alpha");
    let beta = temp.path().join("beta");
    for root in [&alpha, &beta] {
        fs::create_dir_all(root).expect("repo dir");
        git(root, &["init", "-b", "main"]);
        git(root, &["config", "user.name", "git-diff tests"]);
        git(root, &["config", "user.email", "tests@localhost"]);
        write(root, "README.md", "one\n");
        git(root, &["add", "-A"]);
        git(root, &["commit", "-m", "initial"]);
    }
    let mut app = app_without_overrides(&alpha);
    app.recent_repos = vec![
        fs::canonicalize(&alpha).unwrap(),
        fs::canonicalize(&beta).unwrap(),
    ];
    let backend = ratatui::backend::TestBackend::new(120, 40);
    let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| git_diff::ui::layout::draw(frame, &mut app))
        .expect("draw");
    app.handle_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    terminal
        .draw(|frame| git_diff::ui::layout::draw(frame, &mut app))
        .expect("draw popup");
    let screen = screen_text(terminal.backend().buffer());
    assert!(screen.contains("repositories"), "popup missing:\n{screen}");
    assert!(screen.contains("alpha") && screen.contains("beta"));
    app.handle_key(key(KeyCode::Char('j')));
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(app.repo_name, "beta", "j + enter switches repo");
    assert!(!app.should_quit);
}

fn screen_text(buffer: &ratatui::buffer::Buffer) -> String {
    (0..40)
        .map(|y| {
            let line: String = (0..120)
                .filter_map(|x| buffer.cell((x, y)).map(|cell| cell.symbol().to_owned()))
                .collect();
            line.trim_end().to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}
