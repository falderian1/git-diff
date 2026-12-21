//! One-cycle-at-a-time regression tests.
//!
//! Each test drives the real `App::handle_key` + `ui::draw` path through a
//! `TestBackend`, exactly one event per cycle, and checks state and screen
//! before the next event. These are the cheap layers (logic + scenario) that
//! back up the live tmux/foot run.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use git_diff::app::{App, Focus, Place};
use git_diff::cli::{Cli, ColorMode, Layout};
use git_diff::git::Repo;
use git_diff::ui;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;

struct Fixture {
    // Held so the temporary directory outlives the repository inside it.
    _temp: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("temporary directory");
        let root = temp.path().join("repo");
        fs::create_dir_all(&root).expect("repo directory");
        git(&root, &["init", "-b", "main"]);
        git(&root, &["config", "user.name", "git-diff tests"]);
        git(&root, &["config", "user.email", "tests@localhost"]);

        write(&root, "alpha.txt", "alpha\none\ntwo\n");
        write(&root, "beta.txt", "beta\n");
        write(&root, "src/gamma.rs", "fn main() {}\n");
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "initial"]);

        // One staged, one unstaged, one untracked: every worktree section has
        // a row, in a known order.
        write(&root, "beta.txt", "beta\nstaged\n");
        git(&root, &["add", "beta.txt"]);
        write(&root, "alpha.txt", "alpha\none\ntwo\nworktree\n");
        write(&root, "notes.txt", "scratch\n");

        Self { _temp: temp, root }
    }

    fn app(&self) -> App {
        let cli = Cli {
            path: self.root.clone(),
            frame: true,
            keys: None,
            layout: Some(Layout::Flat),
            color: Some(ColorMode::Never),
            no_syntax: true,
            config: None,
            no_config: true,
        };
        let repo = Repo::discover(&self.root).expect("repository");
        App::new(repo, &cli).expect("app")
    }

    /// A repository stopped in the middle of a content conflict.
    fn new_conflict() -> Self {
        let temp = tempfile::tempdir().expect("temporary directory");
        let root = temp.path().join("repo");
        fs::create_dir_all(&root).expect("repo directory");
        git(&root, &["init", "-b", "main"]);
        git(&root, &["config", "user.name", "git-diff tests"]);
        git(&root, &["config", "user.email", "tests@localhost"]);

        write(&root, "conflict.txt", "base\n");
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "base"]);

        git(&root, &["switch", "-c", "topic"]);
        write(&root, "conflict.txt", "topic\n");
        git(&root, &["commit", "-am", "topic change"]);

        git(&root, &["switch", "main"]);
        write(&root, "conflict.txt", "main\n");
        git(&root, &["commit", "-am", "main change"]);

        git_try(&root, &["merge", "topic"]);
        Self { _temp: temp, root }
    }

    /// A long file rewritten wholesale, so the inspector patch runs to many
    /// screens. Used by the page-key test.
    fn new_long() -> Self {
        let temp = tempfile::tempdir().expect("temporary directory");
        let root = temp.path().join("repo");
        fs::create_dir_all(&root).expect("repo directory");
        git(&root, &["init", "-b", "main"]);
        git(&root, &["config", "user.name", "git-diff tests"]);
        git(&root, &["config", "user.email", "tests@localhost"]);

        let before: String = (1..=80).map(|n| format!("line {n}\n")).collect();
        write(&root, "long.txt", &before);
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "long base"]);

        let after: String = (1..=80).map(|n| format!("LINE {n}\n")).collect();
        write(&root, "long.txt", &after);
        git(&root, &["commit", "-am", "rewrite every line"]);
        Self { _temp: temp, root }
    }

    /// A conflict with two blocks far enough apart to stay two blocks.
    fn new_conflict_two_blocks() -> Self {
        let temp = tempfile::tempdir().expect("temporary directory");
        let root = temp.path().join("repo");
        fs::create_dir_all(&root).expect("repo directory");
        git(&root, &["init", "-b", "main"]);
        git(&root, &["config", "user.name", "git-diff tests"]);
        git(&root, &["config", "user.email", "tests@localhost"]);

        let base = "top base\nm1\nm2\nm3\nm4\nm5\nm6\nm7\nm8\nbottom base\n";
        write(&root, "conflict.txt", base);
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "base"]);

        git(&root, &["switch", "-c", "topic"]);
        write(
            &root,
            "conflict.txt",
            &base
                .replace("top base", "top topic")
                .replace("bottom base", "bottom topic"),
        );
        git(&root, &["commit", "-am", "topic change"]);

        git(&root, &["switch", "main"]);
        write(
            &root,
            "conflict.txt",
            &base
                .replace("top base", "top main")
                .replace("bottom base", "bottom main"),
        );
        git(&root, &["commit", "-am", "main change"]);

        git_try(&root, &["merge", "topic"]);
        Self { _temp: temp, root }
    }

    /// A repository with one pushed remote (`origin`) and one tag (`v1`).
    fn new_with_remote() -> Self {
        let temp = tempfile::tempdir().expect("temporary directory");
        let root = temp.path().join("repo");
        fs::create_dir_all(&root).expect("repo directory");
        git(&root, &["init", "-b", "main"]);
        git(&root, &["config", "user.name", "git-diff tests"]);
        git(&root, &["config", "user.email", "tests@localhost"]);
        write(&root, "alpha.txt", "alpha\n");
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "initial"]);
        git(&root, &["tag", "v1"]);

        let bare = temp.path().join("bare.git");
        git(
            temp.path(),
            &[
                "init",
                "--bare",
                "-b",
                "main",
                bare.to_str().expect("bare path"),
            ],
        );
        git(
            &root,
            &["remote", "add", "origin", bare.to_str().expect("bare path")],
        );
        git(&root, &["push", "origin", "main"]);
        Self { _temp: temp, root }
    }
}

fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("parent directory");
    }
    fs::write(path, contents).expect("write fixture file");
}

fn git(cwd: &Path, args: &[&str]) {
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
        .output()
        .unwrap_or_else(|err| panic!("could not spawn git: {err}"));
    assert!(
        output.status.success(),
        "`git {}` failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Like [`git`], but a non-zero exit is the expected result (a conflicted
/// merge exits 1 while still doing exactly what the fixture needs).
fn git_try(cwd: &Path, args: &[&str]) {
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
        .output()
        .unwrap_or_else(|err| panic!("could not spawn git: {err}"));
    let _ = output;
}

struct Harness {
    app: App,
    terminal: Terminal<TestBackend>,
    cycle: usize,
}

impl Harness {
    fn new(app: App, width: u16, height: u16) -> Self {
        let terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
        let mut harness = Self {
            app,
            terminal,
            cycle: 0,
        };
        harness.redraw(); // cycle 1: first frame
        harness
    }

    /// One cycle: let timers/background messages land, then draw.
    fn redraw(&mut self) {
        self.cycle += 1;
        self.app.tick();
        self.terminal
            .draw(|frame| ui::draw(frame, &mut self.app))
            .expect("draw");
    }

    fn key(&mut self, code: KeyCode) -> &mut Self {
        self.app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
        self.redraw();
        self
    }

    fn ctrl(&mut self, c: char) -> &mut Self {
        self.app
            .handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
        self.redraw();
        self
    }

    fn mouse(&mut self, kind: MouseEventKind) -> &mut Self {
        self.mouse_at(0, 0, kind)
    }

    fn mouse_at(&mut self, x: u16, y: u16, kind: MouseEventKind) -> &mut Self {
        self.app.handle_mouse(MouseEvent {
            kind,
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        });
        self.redraw();
        self
    }

    /// One key per cycle, as if each character were typed by hand.
    fn text_keys(&mut self, text: &str) -> &mut Self {
        for c in text.chars() {
            self.key(KeyCode::Char(c));
        }
        self
    }

    fn resize(&mut self, width: u16, height: u16) -> &mut Self {
        self.terminal.backend_mut().resize(width, height);
        self.redraw();
        self
    }

    fn screen(&self) -> String {
        buffer_text(self.terminal.backend().buffer())
    }

    fn selected_path(&self) -> Option<&str> {
        self.app.selected_entry().map(|entry| entry.path.as_str())
    }

    fn expect_text(&self, needle: &str) -> &Self {
        assert!(
            self.screen().contains(needle),
            "cycle {}: expected {needle:?} on screen\n{}",
            self.cycle,
            self.screen()
        );
        self
    }

    fn expect_no_text(&self, needle: &str) -> &Self {
        assert!(
            !self.screen().contains(needle),
            "cycle {}: did not expect {needle:?} on screen\n{}",
            self.cycle,
            self.screen()
        );
        self
    }
}

/// Flatten a buffer to text, one line per row, trailing blanks trimmed.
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

#[test]
fn navigation_moves_one_row_per_cycle_and_clamps() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    // VS Code sections: staged changes have their own head, untracked files
    // fold into Changes (no UNTRACKED head), so notes.txt sits under CHANGES.
    h.expect_text("STAGED CHANGES")
        .expect_text("CHANGES")
        .expect_text("notes.txt");
    assert_eq!(h.selected_path(), Some("beta.txt"));

    h.key(KeyCode::Down);
    assert_eq!(h.selected_path(), Some("alpha.txt"));

    h.key(KeyCode::Down);
    assert_eq!(h.selected_path(), Some("notes.txt"));

    // Last row: another Down must not run off the end.
    h.key(KeyCode::Down);
    assert_eq!(h.selected_path(), Some("notes.txt"));

    h.key(KeyCode::Up);
    assert_eq!(h.selected_path(), Some("alpha.txt"));
}

#[test]
fn filter_narrows_then_escape_restores_the_list() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Char('/'));
    assert!(h.app.filtering);

    h.key(KeyCode::Char('a'));
    assert_eq!(h.app.filter, "a");
    h.key(KeyCode::Char('l'));
    h.key(KeyCode::Char('p'));
    assert_eq!(h.app.filter, "alp");
    assert_eq!(h.selected_path(), Some("alpha.txt"));
    h.expect_text("/alp");

    h.key(KeyCode::Enter);
    assert!(!h.app.filtering);
    assert_eq!(h.app.filter, "alp");

    h.key(KeyCode::Esc);
    assert!(!h.app.filtering);
    assert_eq!(h.app.filter, "");
    h.expect_text("beta.txt").expect_text("notes.txt");
}

#[test]
fn enter_focuses_the_diff_and_tab_returns_to_the_list() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Enter);
    assert_eq!(h.app.focus, Focus::Diff);
    assert!(h.app.diff.is_some());
    h.expect_text("beta.txt");

    h.key(KeyCode::Char('|'));
    h.expect_text("inline");

    h.key(KeyCode::Tab);
    assert_eq!(h.app.focus, Focus::Worktree);
}

#[test]
fn help_overlay_opens_and_closes() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::F(2));
    h.expect_text("CHANGES").expect_text("esc closes");

    h.key(KeyCode::Esc);
    h.expect_no_text("esc closes");
}

#[test]
fn history_inspector_opens_and_closes() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 30);

    h.key(KeyCode::Char('2'));
    assert_eq!(h.app.place, Place::History);
    h.expect_text("initial");

    h.key(KeyCode::Enter);
    assert!(h.app.history.inspector.is_some());
    h.expect_text("files").expect_text("initial");

    h.key(KeyCode::Esc);
    assert!(h.app.history.inspector.is_none());
    h.expect_text("1 commit");
}

#[test]
fn resize_keeps_selection_and_renders_at_narrow_and_tiny_sizes() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    let selected = h.selected_path().map(str::to_owned);

    h.resize(40, 10);
    assert_eq!(h.selected_path().map(str::to_owned), selected);
    h.expect_text("SOURCE CONTROL");

    h.resize(10, 3);
    assert_eq!(h.selected_path().map(str::to_owned), selected);

    h.resize(100, 30);
    assert_eq!(h.selected_path().map(str::to_owned), selected);
    h.expect_text("beta.txt");
}

#[test]
fn eighty_by_twenty_four_renders_changes_and_opens_the_diff() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 80, 24);
    h.expect_text("SOURCE CONTROL");
    h.expect_text("CHANGES");
    h.key(KeyCode::Char('l'));
    assert_eq!(
        h.app.focus,
        Focus::Diff,
        "l should open and focus the patch"
    );
    h.expect_text("tab list");
    h.expect_text("q quit");
}

#[test]
fn ctrl_c_quits() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    h.ctrl('c');
    assert!(h.app.should_quit);
}

// ---- lifecycle gaps found by driving the real app ----------------------
//
// Each of these fails against the current code; they are `#[ignore]`d so the
// suite stays green while the behaviour is still broken. Run them with
// `cargo test --test cycles -- --ignored` and read the message.

#[test]
fn staging_and_unstaging_one_row_at_a_time() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    // Cursor starts on the staged beta.txt: space unstages it.
    h.key(KeyCode::Char(' '));
    assert_eq!(h.app.counts.staged, 0);

    // Move to the changes section and stage it back.
    h.key(KeyCode::Down).key(KeyCode::Char(' '));
    assert_eq!(h.app.counts.staged, 1);
}

#[test]
fn stash_scope_menu_and_peek_render() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Char('4'));
    h.expect_text("stash");
    h.key(KeyCode::Char('s'));
    h.expect_text("tracked changes, staged or not")
        .expect_text("untracked too");
    h.key(KeyCode::Esc);

    h.key(KeyCode::Char('s')).key(KeyCode::Enter);
    assert_eq!(h.app.stash.entries.len(), 1);
    h.key(KeyCode::Enter);
    h.expect_text("stash@{0}");
}

#[test]
fn merge_resolver_takes_both_sides_and_undoes() {
    let fixture = Fixture::new_conflict();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Char('5'));
    h.expect_text("unresolved");
    h.key(KeyCode::Char('b'));
    h.expect_text("0 unresolved");
    h.key(KeyCode::Char('u'));
    h.expect_text("unresolved");
    h.key(KeyCode::Char('t'));
    h.expect_text("0 unresolved");
    // Nothing was written yet: the file still carries the markers.
    let text = fs::read_to_string(fixture.root.join("conflict.txt")).expect("conflict file");
    assert!(text.contains("<<<<<<<"), "save/stage must be explicit");
    h.key(KeyCode::Char('m'));
    assert!(
        !fs::read_to_string(fixture.root.join("conflict.txt"))
            .expect("conflict file")
            .contains("<<<<<<<")
    );
}

#[test]
fn settings_open_from_every_place() {
    for place_key in ['2', '3', '4'] {
        let fixture = Fixture::new();
        let mut h = Harness::new(fixture.app(), 100, 30);
        h.key(KeyCode::Char(place_key));
        h.key(KeyCode::F(1));
        h.expect_text("settings");
    }
}

#[test]
fn history_reload_keeps_the_newest_commit_on_screen() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Char('2'));
    h.key(KeyCode::Char('j')); // anchor on the older commit
    assert_eq!(h.app.history.selected, 0);

    // A commit made elsewhere lands while the older one is selected.
    write(&fixture.root, "fresh.txt", "new\n");
    git(&fixture.root, &["add", "fresh.txt"]);
    git(&fixture.root, &["commit", "-m", "very new commit"]);
    h.app.history.reload(&h.app.repo);
    h.redraw();

    h.expect_text("very new commit");
}

#[test]
fn the_resolver_can_hand_the_file_to_the_editor() {
    let fixture = Fixture::new_conflict();
    let mut h = Harness::new(fixture.app(), 100, 30);
    h.key(KeyCode::Char('5'));
    h.key(KeyCode::Char('e'));
    // A frame replay never spawns a process; it says what it would do.
    h.expect_text("would open conflict.txt");
}

#[test]
fn help_opens_while_a_filter_is_being_typed() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    h.key(KeyCode::Char('/'));
    h.key(KeyCode::Char('a'));
    h.key(KeyCode::F(2));
    h.expect_text("esc closes");
}

#[test]
fn q_quits_when_no_write_is_running() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    h.key(KeyCode::Char('q'));
    assert!(h.app.should_quit);
}

#[test]
fn ctrl_z_asks_before_undoing_a_commit_and_n_cancels() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    h.ctrl('z');
    h.expect_text("undo the last commit");
    h.key(KeyCode::Char('n'));
    assert!(matches!(
        h.app.snapshot.head,
        git_diff::git::status::Head::Branch(_)
    ));
}

#[test]
fn diff_n_and_p_walk_the_change_blocks() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    // Two changes far apart, so the patch has two blocks: line 1 and line 11.
    write(
        &fixture.root,
        "alpha.txt",
        "ALPHA\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\nadded\n",
    );
    h.app.refresh().expect("refresh");

    h.key(KeyCode::Down).key(KeyCode::Enter);
    let start = h.app.diff.as_ref().map(|diff| diff.row);
    h.key(KeyCode::Char('n'));
    let after_next = h.app.diff.as_ref().map(|diff| diff.row);
    h.key(KeyCode::Char('p'));
    let after_prev = h.app.diff.as_ref().map(|diff| diff.row);

    assert!(start.is_some());
    assert_ne!(start, after_next, "n goes to the next change block");
    assert_eq!(start, after_prev, "p comes back to the first block");
}

#[test]
fn shift_j_extends_the_marks_and_space_stages_them() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Down); // alpha, the first unstaged row
    h.key(KeyCode::Char('m'));
    h.key(KeyCode::Char('J')); // extend to notes.txt
    assert_eq!(h.app.selection().len(), 2);
    h.key(KeyCode::Char(' '));
    assert_eq!(
        h.app.counts.untracked, 0,
        "the marked untracked file was staged"
    );
}

#[test]
fn w_hides_a_file_as_skip_worktree() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Down); // alpha.txt
    h.key(KeyCode::Char('W'));
    let listed = Command::new("git")
        .args(["ls-files", "-v", "alpha.txt"])
        .current_dir(&fixture.root)
        .output()
        .expect("git ls-files");
    let text = String::from_utf8_lossy(&listed.stdout);
    assert!(
        text.starts_with('S'),
        "expected skip-worktree, got {text:?}"
    );
    assert!(!h.screen().contains("alpha.txt"));
}

#[test]
fn history_author_and_path_filters_narrow_the_list() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Char('2'));
    h.key(KeyCode::Char('a')).text_keys("git-diff");
    h.key(KeyCode::Enter);
    h.expect_text("author:git-diff");
    h.key(KeyCode::Esc);

    h.key(KeyCode::Char('p')).text_keys("alpha.txt");
    h.key(KeyCode::Enter);
    h.expect_text("path:alpha.txt");
}

#[test]
fn palette_escape_closes_and_enter_runs() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Char(':'));
    h.expect_text("go to history");
    h.key(KeyCode::Esc);
    h.expect_no_text("go to history");

    h.key(KeyCode::Char(':')).text_keys("history");
    h.key(KeyCode::Enter);
    assert_eq!(h.app.place, Place::History);
}

#[test]
fn blame_opens_and_b_closes_it() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Char('B'));
    h.expect_text("blame beta.txt");
    h.key(KeyCode::Char('B'));
    h.expect_no_text("blame beta.txt");
}

#[test]
fn inspector_opens_in_the_configured_layout_and_pipe_toggles() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Char('2')).key(KeyCode::Enter);
    h.expect_text("split");
    h.expect_no_text("inline");

    h.key(KeyCode::Char('|'));
    h.expect_text("inline");
}

#[test]
fn inspector_search_swallows_place_digits() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Char('2')).key(KeyCode::Enter);
    h.key(KeyCode::Char('/'));
    h.key(KeyCode::Char('1'));

    assert_eq!(
        h.app.place,
        Place::History,
        "a digit typed in the query is text"
    );
}

#[test]
fn job_log_opens_from_every_place() {
    for place_key in ['2', '3', '4'] {
        let fixture = Fixture::new();
        let mut h = Harness::new(fixture.app(), 100, 30);
        h.key(KeyCode::Char(place_key));
        h.key(KeyCode::F(3));
        h.expect_text("Job log");
    }
}

#[test]
fn a_line_discard_can_be_undone() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Down); // alpha.txt, the unstaged change
    assert_eq!(h.selected_path(), Some("alpha.txt"));
    h.key(KeyCode::Enter).key(KeyCode::Char('G'));
    h.key(KeyCode::Char('v')).key(KeyCode::Char('d'));
    h.key(KeyCode::Char('y'));

    let after = fs::read_to_string(fixture.root.join("alpha.txt")).expect("alpha");
    assert!(!after.contains("worktree"), "the line was discarded");

    h.key(KeyCode::Tab).key(KeyCode::Char('u'));
    let restored = fs::read_to_string(fixture.root.join("alpha.txt")).expect("alpha");
    assert!(restored.contains("worktree"), "u must put the line back");
}

#[test]
fn inspector_page_keys_move_through_a_long_patch() {
    let fixture = Fixture::new_long();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Char('2')).key(KeyCode::Enter);
    let patch_row = |h: &Harness| {
        h.app
            .history
            .inspector
            .as_ref()
            .and_then(|inspector| inspector.patch.as_ref())
            .map(|patch| patch.row)
    };
    let start = patch_row(&h).expect("inspector patch");

    h.key(KeyCode::PageDown);
    let down = patch_row(&h).expect("inspector patch");
    assert!(down > start, "PageDown must page the patch down");

    h.key(KeyCode::PageUp);
    assert_eq!(patch_row(&h), Some(start), "PageUp must page back");
}

#[test]
fn merge_gg_ge_and_g_walk_the_conflict_blocks() {
    let fixture = Fixture::new_conflict_two_blocks();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Char('5'));
    let selected = |h: &Harness| h.app.resolver.as_ref().map(|resolver| resolver.selected);
    assert_eq!(
        h.app.resolver.as_ref().map(|resolver| resolver.conflicts()),
        Some(2)
    );
    assert_eq!(selected(&h), Some(0));

    h.key(KeyCode::Char('G'));
    assert_eq!(selected(&h), Some(1), "G must land on the last block");

    // `gg` is the global prefix spelling of the same motion.
    h.key(KeyCode::Char('g')).key(KeyCode::Char('g'));
    assert_eq!(selected(&h), Some(0), "gg must land on the first block");

    h.key(KeyCode::Char('g')).key(KeyCode::Char('e'));
    assert_eq!(selected(&h), Some(1), "ge must land on the last block");
}

#[test]
fn a_remote_can_be_renamed_and_removed_from_the_remotes_section() {
    let fixture = Fixture::new_with_remote();
    let mut h = Harness::new(fixture.app(), 100, 30);
    let config = fixture.root.join(".git/config");
    let read_config = |fixture: &Fixture| {
        fs::read_to_string(fixture.root.join(".git/config")).expect("git config")
    };
    let _ = &config;

    h.key(KeyCode::Char('3')).key(KeyCode::Tab); // remotes, on origin/main
    h.expect_text("origin/main");

    h.key(KeyCode::Char('R'));
    h.expect_text("rename remote");
    h.ctrl('u').text_keys("upstream");
    h.key(KeyCode::Enter);
    assert!(
        read_config(&fixture).contains("[remote \"upstream\"]"),
        "the remote must be renamed: {}",
        read_config(&fixture)
    );

    h.key(KeyCode::Char('d'));
    h.expect_text("remove the remote upstream");
    h.text_keys("upstream");
    h.key(KeyCode::Enter);
    assert!(
        !read_config(&fixture).contains("[remote \"upstream\"]"),
        "the remote must be gone: {}",
        read_config(&fixture)
    );
}

#[test]
fn renaming_a_tag_is_refused_with_a_sentence() {
    let fixture = Fixture::new_with_remote();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Char('3'))
        .key(KeyCode::Tab)
        .key(KeyCode::Tab); // tags
    h.expect_text("v1");
    h.key(KeyCode::Char('R'));
    h.expect_text("cannot be renamed");
}

#[test]
fn stash_apply_keeps_the_entry_and_pop_removes_it() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Char('4'))
        .key(KeyCode::Char('s'))
        .key(KeyCode::Enter);
    assert_eq!(h.app.stash.entries.len(), 1);
    assert!(
        !fs::read_to_string(fixture.root.join("alpha.txt"))
            .expect("alpha")
            .contains("worktree"),
        "the stash took the change with it"
    );

    h.key(KeyCode::Char('a'));
    assert_eq!(h.app.stash.entries.len(), 1, "apply keeps the entry");
    assert!(
        fs::read_to_string(fixture.root.join("alpha.txt"))
            .expect("alpha")
            .contains("worktree"),
        "apply put the change back"
    );

    // Pop on a fresh entry: applying twice would conflict and keep the stash,
    // which is git's doing, not the key's.
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    h.key(KeyCode::Char('4'))
        .key(KeyCode::Char('s'))
        .key(KeyCode::Enter);
    assert_eq!(h.app.stash.entries.len(), 1);

    h.key(KeyCode::Char('p'));
    assert_eq!(h.app.stash.entries.len(), 0, "pop removes the entry");
    assert!(
        fs::read_to_string(fixture.root.join("alpha.txt"))
            .expect("alpha")
            .contains("worktree"),
        "pop put the change back"
    );
}

#[test]
fn history_pickaxe_filters_and_a_cancelled_checkout_leaves_head_alone() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Char('2'));
    h.key(KeyCode::Char('s')).text_keys("one");
    h.key(KeyCode::Enter);
    h.expect_text("code:one");
    h.key(KeyCode::Esc);

    h.key(KeyCode::Char('o'));
    h.expect_text("y yes");
    h.key(KeyCode::Char('n'));
    assert!(h.app.overlay.is_none(), "the confirmation is gone");
    assert!(
        matches!(h.app.snapshot.head, git_diff::git::status::Head::Branch(_)),
        "a cancelled checkout must not detach HEAD"
    );
}

#[test]
fn diff_search_then_escape_levels_and_visual_escape() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Down).key(KeyCode::Enter);
    assert_eq!(h.app.focus, Focus::Diff);

    h.key(KeyCode::Char('/')).text_keys("two");
    h.key(KeyCode::Enter);
    assert!(
        !h.app.diff.as_ref().is_some_and(|diff| diff.searching),
        "enter closes the search box"
    );

    // One Esc leaves the pane; the query stays stored but harmless.
    h.key(KeyCode::Esc);
    assert_eq!(h.app.focus, Focus::Worktree);

    // Visual mode is one level of its own: the first Esc only cancels it.
    h.key(KeyCode::Enter).key(KeyCode::Char('v'));
    assert!(
        h.app
            .diff
            .as_ref()
            .is_some_and(|diff| diff.visual.is_some()),
        "v starts a line selection"
    );
    h.key(KeyCode::Esc);
    assert_eq!(h.app.focus, Focus::Diff, "Esc first cancels the selection");
    assert!(
        h.app
            .diff
            .as_ref()
            .is_some_and(|diff| diff.visual.is_none()),
        "the selection is cleared"
    );
    h.key(KeyCode::Esc);
    assert_eq!(h.app.focus, Focus::Worktree, "the next Esc leaves the pane");
}

#[test]
fn palette_no_match_keeps_the_box_open_and_ctrl_u_clears_it() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    use git_diff::app::Overlay;

    h.key(KeyCode::Char(':')).text_keys("zzzz");
    h.key(KeyCode::Enter);
    // The notice sits under the palette box, so assert the field, not the pixels.
    assert_eq!(
        h.app.notice.as_deref(),
        Some("no command matches"),
        "an unmatched query must say so"
    );
    assert!(
        matches!(&h.app.overlay, Some(Overlay::Palette { query, .. }) if query == "zzzz"),
        "the box stays open after a miss so the query can be fixed in place"
    );

    h.ctrl('u');
    assert!(
        matches!(&h.app.overlay, Some(Overlay::Palette { query, .. }) if query.is_empty()),
        "ctrl-u must clear the query, overlay is {:?}",
        h.app.overlay.as_ref().map(|_| "palette")
    );
    h.key(KeyCode::Esc);
    assert!(h.app.overlay.is_none());
}

#[test]
fn help_scrolls_with_j_and_g_and_q_closes_it() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    use git_diff::app::Overlay;

    let help_offset = |h: &Harness| match &h.app.overlay {
        Some(Overlay::Help { offset }) => Some(*offset),
        _ => None,
    };

    h.key(KeyCode::F(2));
    assert_eq!(help_offset(&h), Some(0));
    h.key(KeyCode::Char('j'));
    assert_eq!(help_offset(&h), Some(1));
    h.key(KeyCode::Char('G'));
    assert!(help_offset(&h).is_some_and(|offset| offset > 1));
    h.key(KeyCode::Char('q'));
    assert!(h.app.overlay.is_none(), "q closes the reference");
}

#[test]
fn settings_cycle_forward_and_back() {
    let fixture = Fixture::new();
    // No CLI overrides: a flag beats the settings file by design, so cycling
    // would (correctly) have no visible effect under Fixture::app.
    let cli = Cli {
        path: fixture.root.clone(),
        frame: true,
        keys: None,
        layout: None,
        color: Some(ColorMode::Never),
        no_syntax: true,
        config: None,
        no_config: true,
    };
    let repo = Repo::discover(&fixture.root).expect("repository");
    let mut h = Harness::new(App::new(repo, &cli).expect("app"), 100, 30);

    h.key(KeyCode::F(1));
    h.expect_text("file list").expect_text("flat");
    h.key(KeyCode::Char('l'));
    h.expect_text("tree");
    h.key(KeyCode::Char('h'));
    h.expect_text("flat");
    h.key(KeyCode::Esc);
    assert!(h.app.overlay.is_none());
}

#[test]
fn the_job_log_closes_with_q_and_f3() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::F(3));
    h.expect_text("Job log");
    h.key(KeyCode::Char('q'));
    assert!(h.app.overlay.is_none(), "q closes the job log");

    h.key(KeyCode::F(3));
    h.expect_text("Job log");
    h.key(KeyCode::F(3));
    assert!(h.app.overlay.is_none(), "F3 toggles the job log closed");
}

#[test]
fn wheel_moves_the_file_selection_by_three() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    assert_eq!(h.selected_path(), Some("beta.txt"));

    h.mouse(MouseEventKind::ScrollDown);
    assert_eq!(h.selected_path(), Some("notes.txt"));

    h.mouse(MouseEventKind::ScrollUp);
    assert_eq!(h.selected_path(), Some("beta.txt"));
}

#[test]
fn a_saved_session_restores_selection_filter_and_open_diff() {
    use git_diff::app::Group;

    let fixture = Fixture::new();
    let config_dir = tempfile::tempdir().expect("config directory");
    let config = config_dir.path().join("config.toml");
    let saved = git_diff::session::Session {
        repo: fixture.root.to_string_lossy().into_owned(),
        place: Some(Place::Changes),
        selected_path: Some("alpha.txt".to_owned()),
        selected_group: Some(Group::Changes),
        filter: "alp".to_owned(),
        open_diff: Some("alpha.txt".to_owned()),
        staged: false,
        diff_row: 2,
    };
    fs::write(
        config.with_file_name("session.toml"),
        toml::to_string_pretty(&saved).expect("session serialises"),
    )
    .expect("write session");

    let cli = Cli {
        path: fixture.root.clone(),
        frame: false,
        keys: None,
        layout: Some(Layout::Flat),
        color: Some(ColorMode::Never),
        no_syntax: true,
        config: Some(config),
        no_config: false,
    };
    let repo = Repo::discover(&fixture.root).expect("repository");
    let app = App::new(repo, &cli).expect("app");

    assert_eq!(
        app.selected_entry().map(|entry| entry.path.as_str()),
        Some("alpha.txt"),
        "the cursor must come back on the same file"
    );
    assert_eq!(app.filter, "alp", "the filter must come back applied");
    let diff = app.diff.as_ref().expect("the open diff must be restored");
    assert_eq!(diff.path, "alpha.txt");
    assert_eq!(diff.row, 2, "the patch cursor must come back where it was");
}

#[test]
fn editor_tabs_preview_pin_replace_and_close() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    let tabs = |h: &Harness| {
        h.app
            .open_tabs
            .iter()
            .map(|tab| (tab.path.clone(), tab.preview))
            .collect::<Vec<_>>()
    };

    // Walking the list previews: one preview tab, replaced in place.
    h.key(KeyCode::Down);
    assert_eq!(tabs(&h), vec![("alpha.txt".to_owned(), true)]);

    // Enter pins it.
    h.key(KeyCode::Enter);
    assert_eq!(tabs(&h), vec![("alpha.txt".to_owned(), false)]);

    // Back to the list, down to the untracked file: a second, preview tab.
    h.key(KeyCode::Tab).key(KeyCode::Down);
    assert_eq!(
        tabs(&h),
        vec![
            ("alpha.txt".to_owned(), false),
            ("notes.txt".to_owned(), true)
        ]
    );

    // Back up onto the pinned file: the preview is consumed, not stacked.
    h.key(KeyCode::Up);
    assert_eq!(tabs(&h), vec![("alpha.txt".to_owned(), false)]);

    // Closing the only tab's glyph empties the editor.
    let (area, _) = h.app.hit_tab_close[0];
    h.mouse_at(
        area.x,
        area.y,
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
    );
    assert!(h.app.open_tabs.is_empty());
    assert!(h.app.diff.is_none(), "the editor empties with its last tab");
    assert_eq!(h.app.focus, Focus::Worktree);
}

#[test]
fn commit_menu_runs_amend_and_commit() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    h.key(KeyCode::Char('C'));
    h.expect_text("Commit and Push");
    h.key(KeyCode::Char('j'));
    h.key(KeyCode::Enter);
    // Amend opens the composer prefilled with the last message.
    h.expect_text("initial");
    h.key(KeyCode::Esc);
    assert!(h.app.overlay.is_none());

    // First item runs the plain composer; Esc cancels back out.
    h.key(KeyCode::Char('C')).key(KeyCode::Enter);
    h.key(KeyCode::Char('x'));
    h.expect_text("› x");
    h.key(KeyCode::Esc);
    assert!(h.app.overlay.is_none());
    assert!(!h.app.push_after_commit);
}

#[test]
fn section_and_row_actions_take_clicks() {
    use git_diff::app::Group;

    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    assert_eq!(h.app.counts.staged, 1);

    // The Changes section head's `+` stages the section (alpha.txt).
    let (area, _) = h
        .app
        .hit_section_actions
        .iter()
        .find(|(_, group)| *group == Group::Changes)
        .copied()
        .expect("a Changes section action");
    h.mouse_at(
        area.x,
        area.y,
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
    );
    assert_eq!(
        h.app.counts.staged, 2,
        "the section action staged alpha.txt"
    );

    // The selected row's `+` toggles it back out of the index.
    let area = h.app.hit_row_stage.expect("a row stage glyph");
    h.mouse_at(
        area.x,
        area.y,
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
    );
    assert_eq!(h.app.counts.staged, 1, "the row action unstaged the row");

    // The `×` asks first, like the `x` key.
    let area = h.app.hit_row_discard.expect("a row discard glyph");
    h.mouse_at(
        area.x,
        area.y,
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
    );
    h.expect_text("y yes");
    h.key(KeyCode::Char('n'));
    assert!(h.app.overlay.is_none(), "cancelled discard keeps the file");
}
