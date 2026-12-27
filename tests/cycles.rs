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
use git_diff::app::{App, Focus, MouseAction, Place};
use git_diff::cli::{Cli, ColorMode};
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
            json: false,
            keys: None,
            color: Some(ColorMode::Never),
            no_syntax: true,
            config: None,
            no_config: true,
            repo: None,
            init: false,
            clone_url: None,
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

    /// Two conflicted files so resolver file cycling has somewhere to go.
    fn new_two_conflicts() -> Self {
        let temp = tempfile::tempdir().expect("temporary directory");
        let root = temp.path().join("repo");
        fs::create_dir_all(&root).expect("repo directory");
        git(&root, &["init", "-b", "main"]);
        git(&root, &["config", "user.name", "git-diff tests"]);
        git(&root, &["config", "user.email", "tests@localhost"]);
        write(&root, "a.txt", "base a\n");
        write(&root, "b.txt", "base b\n");
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "base"]);

        git(&root, &["switch", "-c", "topic"]);
        write(&root, "a.txt", "topic a\n");
        write(&root, "b.txt", "topic b\n");
        git(&root, &["commit", "-am", "topic change"]);

        git(&root, &["switch", "main"]);
        write(&root, "a.txt", "main a\n");
        write(&root, "b.txt", "main b\n");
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

fn git_text(cwd: &Path, args: &[&str]) -> String {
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
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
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
fn history_range_enter_previews_patch_and_p_copies_range() {
    let fixture = Fixture::new_long();
    let mut h = Harness::new(fixture.app(), 120, 30);

    h.key(KeyCode::Char('2'));
    h.expect_text("rewrite every line");
    h.key(KeyCode::Char('V'));
    h.key(KeyCode::Char('j'));
    h.key(KeyCode::Enter);
    h.expect_text("range ");
    h.expect_text("+LINE 1");
    h.expect_text("2 commits");

    h.key(KeyCode::Esc);
    assert!(h.app.overlay.is_none(), "escape closes the range patch");
    h.key(KeyCode::Char('P'));
    assert!(h.app.overlay.is_none());
    assert!(
        h.screen().contains("copied diff --git"),
        "copy should report the range patch:\n{}",
        h.screen()
    );
}

#[test]
fn merge_recipes_save_apply_persist_delete_and_reject_mismatch() {
    use git_diff::merge::Choice;

    let fixture = Fixture::new_conflict();
    let path = fixture.root.join(".git/git-diff-recipes.toml");

    let mut h = Harness::new(fixture.app(), 120, 30);
    h.key(KeyCode::Char('5'));
    h.expect_text("unresolved");
    h.key(KeyCode::Char('t'));
    h.expect_text("0 unresolved");
    h.key(KeyCode::Char('R'));
    h.expect_text("save merge recipe");
    h.text_keys("theirs");
    h.key(KeyCode::Enter);
    h.expect_text("saved merge recipe");
    let saved = fs::read_to_string(&path).expect("recipe file");
    assert!(saved.contains("name = \"theirs\""), "{saved}");
    assert!(saved.contains("theirs"), "{saved}");

    // A fresh app reads the recipe from the repository's git dir and applies
    // it to the still-unresolved conflict.
    let mut h = Harness::new(fixture.app(), 120, 30);
    h.key(KeyCode::Char('5'));
    h.key(KeyCode::Char('A'));
    h.expect_text("merge recipes");
    h.expect_text("theirs");
    h.key(KeyCode::Enter);
    h.expect_text("applied recipe theirs");
    h.expect_text("0 unresolved");
    let resolver = h.app.resolver.as_ref().expect("resolver stays open");
    assert_eq!(resolver.recipe_choices(), vec![Choice::Theirs]);

    h.key(KeyCode::Char('A'));
    h.key(KeyCode::Char('d'));
    h.expect_text("deleted recipe");
    let saved = fs::read_to_string(&path).expect("recipe file after delete");
    assert!(!saved.contains("name = \"theirs\""), "{saved}");
    h.key(KeyCode::Esc);

    // A recipe with a different block count is refused rather than partially
    // applied.
    fs::write(
        &path,
        "[[recipes]]\nname = \"two\"\nchoices = [\"theirs\", \"ours\"]\n",
    )
    .expect("write mismatch recipe");
    let mut h = Harness::new(fixture.app(), 120, 30);
    h.key(KeyCode::Char('5'));
    h.key(KeyCode::Char('A'));
    h.expect_text("two");
    h.key(KeyCode::Enter);
    h.expect_text("could not apply recipe");
    h.expect_text("unresolved");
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
        json: false,
        keys: None,
        color: Some(ColorMode::Never),
        no_syntax: true,
        config: None,
        no_config: true,
        repo: None,
        init: false,
        clone_url: None,
    };
    let repo = Repo::discover(&fixture.root).expect("repository");
    let mut h = Harness::new(App::new(repo, &cli).expect("app"), 100, 30);

    h.key(KeyCode::F(1));
    h.expect_text("diff pane").expect_text("split");
    h.key(KeyCode::Char('l'));
    h.expect_text("inline");
    h.key(KeyCode::Char('h'));
    h.expect_text("split");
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
        ..Default::default()
    };
    fs::write(
        config.with_file_name("session.toml"),
        toml::to_string_pretty(&saved).expect("session serialises"),
    )
    .expect("write session");

    let cli = Cli {
        path: fixture.root.clone(),
        frame: false,
        json: false,
        keys: None,
        color: Some(ColorMode::Never),
        no_syntax: true,
        config: Some(config),
        no_config: false,
        repo: None,
        init: false,
        clone_url: None,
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
    assert_eq!(area.width, 4, "section staging buttons are four cells wide");
    h.mouse_at(
        area.x,
        area.y,
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
    );
    assert_eq!(
        h.app.counts.staged, 2,
        "the section action staged alpha.txt"
    );

    // Put the cursor on the staged alpha row, then click its `+` to unstage it.
    let position = h
        .app
        .rows
        .iter()
        .enumerate()
        .find_map(|(position, row)| match row {
            git_diff::app::Row::Entry { index, .. } => (h.app.snapshot.entries[*index].path
                == "alpha.txt"
                && h.app.group_at(position) == Some(Group::Staged))
            .then_some(position),
            _ => None,
        })
        .expect("alpha.txt in the staged section");
    h.app.selected = position;
    h.redraw();
    let area = h.app.hit_row_stage.expect("a row stage glyph");
    assert_eq!(area.width, 3, "row staging button is three cells wide");
    assert_eq!(
        h.app.hit_row_discard.expect("discard glyph").width,
        3,
        "discard button is three cells wide"
    );
    // Click the far edge of the enlarged button, not just its first cell.
    h.mouse_at(
        area.x + area.width - 1,
        area.y,
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
    );
    assert_eq!(h.app.counts.staged, 1, "the row action unstaged alpha.txt");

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

fn hit_point(h: &Harness, wanted: impl Fn(MouseAction) -> bool) -> (u16, u16) {
    let (area, _) = h
        .app
        .mouse_hits
        .iter()
        .find(|(_, action)| wanted(*action))
        .copied()
        .expect("mouse target should be recorded");
    (area.x + area.width.saturating_sub(1), area.y)
}

#[test]
fn staging_a_change_keeps_the_cursor_in_the_next_unstaged_file() {
    let fixture = Fixture::new();
    write(&fixture.root, "src/gamma.rs", "fn main() { let x = 1; }\n");
    let mut h = Harness::new(fixture.app(), 100, 30);
    h.key(KeyCode::Down);
    assert_eq!(h.selected_path(), Some("alpha.txt"));
    assert_eq!(
        h.app.group_at(h.app.selected),
        Some(git_diff::app::Group::Changes)
    );
    h.key(KeyCode::Char(' '));
    assert_eq!(h.app.counts.staged, 2);
    assert_eq!(
        h.app.group_at(h.app.selected),
        Some(git_diff::app::Group::Changes),
        "the cursor must stay in Changes"
    );
    assert_eq!(h.selected_path(), Some("src/gamma.rs"));
}

#[test]
fn clicking_a_diff_line_moves_the_cursor() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    h.key(KeyCode::Enter);
    let (row, x, y) = h
        .app
        .mouse_hits
        .iter()
        .find_map(|(area, action)| match action {
            MouseAction::DiffRow(row) if *row > 0 => Some((*row, area.x + 1, area.y)),
            _ => None,
        })
        .expect("a visible diff row");
    h.mouse_at(
        x,
        y,
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
    );
    assert_eq!(h.app.focus, Focus::Diff);
    assert_eq!(h.app.diff.as_ref().expect("diff").row, row);
}

#[test]
fn palette_rows_take_clicks_and_double_click_runs() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    h.key(KeyCode::Char(':'));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Palette { .. })
    ));
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::OverlayRow(1)));
    h.mouse_at(
        x,
        y,
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
    );
    h.mouse_at(
        x,
        y,
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
    );
    assert!(h.app.overlay.is_none());
    assert_eq!(h.app.place, Place::History);
}

#[test]
fn settings_values_take_clicks_and_help_wheel_scrolls() {
    use git_diff::config::Setting;
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    h.key(KeyCode::F(1));
    let index = Setting::ALL
        .iter()
        .position(|setting| *setting == Setting::Theme)
        .expect("theme setting");
    let before = h.app.config.theme;
    let (x, y) = hit_point(
        &h,
        |action| matches!(action, MouseAction::SettingValue(row, true) if row == index),
    );
    h.mouse_at(
        x,
        y,
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
    );
    assert_ne!(h.app.config.theme, before);
    h.key(KeyCode::Esc);

    h.key(KeyCode::F(2));
    let before = match h.app.overlay {
        Some(git_diff::app::Overlay::Help { offset }) => offset,
        _ => panic!("help should be open"),
    };
    h.mouse_at(50, 15, crossterm::event::MouseEventKind::ScrollDown);
    let after = match h.app.overlay {
        Some(git_diff::app::Overlay::Help { offset }) => offset,
        _ => panic!("help should still be open"),
    };
    assert!(
        after > before,
        "wheel should scroll help: {before} -> {after}"
    );
}

#[test]
fn confirm_buttons_and_composer_fields_take_clicks() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    // `x` asks before discarding; the footer No button cancels.
    h.key(KeyCode::Char('x'));
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::ConfirmNo));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.overlay.is_none());
    assert_eq!(h.app.notice.as_deref(), Some("cancelled"));

    // Clicking the Commit button opens the composer; clicking the fields
    // changes which one gets typing, and the button submits the commit.
    h.key(KeyCode::Esc);
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::CommitButton));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Composer(_))
    ));
    let (x, y) = hit_point(&h, |action| {
        matches!(
            action,
            MouseAction::ComposerField(git_diff::ui::commit::Field::Subject)
        )
    });
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    h.text_keys("msg");
    let (x, y) = hit_point(&h, |action| {
        matches!(
            action,
            MouseAction::ComposerField(git_diff::ui::commit::Field::Body)
        )
    });
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    h.text_keys("body");
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::CommitButton));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.overlay.is_none());
    assert_eq!(h.app.counts.staged, 0, "the click submitted the commit");
}

#[test]
fn confirm_yes_button_runs_the_pending_action() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    h.key(KeyCode::Char('x'));
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::ConfirmYes));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.overlay.is_none());
    assert_ne!(h.app.notice.as_deref(), Some("cancelled"));
    assert!(
        h.app
            .jobs
            .log()
            .iter()
            .any(|job| job.label.starts_with("discard")),
        "the yes button must run the pending discard"
    );
}

#[test]
fn modal_overlays_block_clicks_to_the_screen_behind() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);

    // Docked composer: clicking a background file row must not select it.
    h.key(KeyCode::Char('c'));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Composer(_))
    ));
    let before = h.app.selected;
    let (area, line) = h
        .app
        .hit_lists
        .iter()
        .flat_map(|hit| hit.rows.iter().map(move |(line, _)| (hit.area, *line)))
        .find(|(_, line)| *line > 0)
        .expect("a background row");
    h.mouse_at(
        area.x + 1,
        area.y + line,
        MouseEventKind::Down(MouseButton::Left),
    );
    assert_eq!(h.app.selected, before);
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Composer(_))
    ));
    h.key(KeyCode::Esc);

    // Settings: clicking outside the popup closes it instead of acting behind.
    h.key(KeyCode::F(1));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Settings { .. })
    ));
    h.mouse_at(1, 1, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.overlay.is_none());
}

#[test]
fn staging_the_last_changes_file_still_leaves_cursor_on_an_entry() {
    let fixture = Fixture::new();
    fs::remove_file(fixture.root.join("notes.txt")).expect("remove untracked");
    let mut h = Harness::new(fixture.app(), 100, 30);
    h.key(KeyCode::Down);
    assert_eq!(h.selected_path(), Some("alpha.txt"));
    h.key(KeyCode::Char(' '));
    assert_eq!(h.app.counts.staged, 2);
    assert!(
        h.app.selected_entry().is_some(),
        "cursor must land on a file"
    );
    assert_ne!(h.selected_path(), Some("alpha.txt"));
    assert!(
        matches!(
            h.app.selected_entry(),
            Some(entry) if entry.staged()
        ),
        "with Changes empty the cursor remains on the staged neighbours"
    );
}

#[test]
fn sidebar_edge_controls_win_over_the_divider_drag() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    let area = h.app.hit_refresh.expect("refresh glyph");
    h.mouse_at(
        area.x + area.width.saturating_sub(1),
        area.y,
        MouseEventKind::Down(MouseButton::Left),
    );
    assert!(
        !h.app.sidebar_dragging,
        "a click on the refresh glyph must not start a divider drag"
    );
}

#[test]
fn branch_section_tabs_and_history_inspector_files_take_clicks() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new_with_remote();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('3'));
    let (x, y) = hit_point(&h, |action| {
        matches!(
            action,
            MouseAction::BranchSection(git_diff::branches::Section::Remotes)
        )
    });
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert_eq!(h.app.branches.section, git_diff::branches::Section::Remotes);

    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('2')).key(KeyCode::Enter);
    assert!(h.app.history.inspector.is_some());
    let (x, y) = hit_point(&h, |action| {
        matches!(action, MouseAction::InspectorFileRow(1))
    });
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    let inspector = h.app.history.inspector.as_ref().expect("inspector");
    assert_eq!(inspector.selected, 1);
    assert_eq!(h.app.focus, Focus::Worktree);
    let expected = inspector.detail.as_ref().expect("detail").files[1]
        .path
        .clone();
    assert_eq!(
        h.app
            .history
            .inspector
            .as_ref()
            .and_then(|i| i.patch.as_ref())
            .map(|p| p.path.as_str()),
        Some(expected.as_str())
    );
}

#[test]
fn prompt_buttons_and_scope_double_click_work() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('3')).key(KeyCode::Char('n'));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Prompt(_))
    ));
    h.text_keys("topic");
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::ConfirmYes));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.overlay.is_none());
    h.expect_text("topic");

    h.key(KeyCode::Char('n'));
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::ConfirmNo));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.overlay.is_none());

    h.key(KeyCode::Char('4')).key(KeyCode::Char('s'));
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::OverlayRow(0)));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.overlay.is_none());
    assert_eq!(h.app.stash.entries.len(), 1, "double click chose the scope");
}

#[test]
fn reset_menu_commit_menu_and_stash_peek_rows_take_clicks() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('2')).key(KeyCode::Char('x'));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Reset(_))
    ));
    let (x, y) = hit_point(&h, |action| {
        matches!(action, MouseAction::OverlayActivate(0))
    });
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Confirm(_))
    ));
    h.key(KeyCode::Esc);

    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::CommitMenu));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::CommitMenu { .. })
    ));
    let (area, _) = h.app.hit_commit_items[0];
    h.mouse_at(area.x + 1, area.y, MouseEventKind::Down(MouseButton::Left));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Composer(_))
    ));
    h.key(KeyCode::Esc);

    h.key(KeyCode::Char('4'))
        .key(KeyCode::Char('s'))
        .key(KeyCode::Enter)
        .key(KeyCode::Enter);
    assert!(h.app.stash.peek.is_some());
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::PeekFileRow(_)));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(
        h.app
            .stash
            .peek
            .as_ref()
            .and_then(|peek| peek.patch.as_ref())
            .is_some()
    );
    let (x, y, row) = h
        .app
        .mouse_hits
        .iter()
        .find_map(|(area, action)| match action {
            MouseAction::PeekDiffRow(row) if *row > 0 => Some((area.x + 1, area.y, *row)),
            _ => None,
        })
        .expect("a peek diff row");
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert_eq!(
        h.app
            .stash
            .peek
            .as_ref()
            .and_then(|peek| peek.patch.as_ref())
            .expect("patch")
            .row,
        row
    );
}

#[test]
fn merge_blocks_and_settings_wheel_take_input() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new_conflict_two_blocks();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('5'));
    assert!(h.app.resolver.is_some());
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::MergeBlock(1)));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert_eq!(h.app.resolver.as_ref().expect("resolver").selected, 1);
    h.mouse_at(60, 20, MouseEventKind::ScrollUp);
    assert_eq!(h.app.resolver.as_ref().expect("resolver").selected, 0);

    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::F(1));
    let before = match h.app.overlay {
        Some(git_diff::app::Overlay::Settings { selected }) => selected,
        _ => panic!("settings open"),
    };
    h.mouse_at(60, 20, MouseEventKind::ScrollDown);
    let after = match h.app.overlay {
        Some(git_diff::app::Overlay::Settings { selected }) => selected,
        _ => panic!("settings open"),
    };
    assert_ne!(after, before, "wheel moves the settings selection");
}

#[test]
fn sidebar_drag_still_resizes_from_the_divider() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    let editor = h.app.hit_diff.expect("editor pane");
    let width = editor.x;
    let y = editor.y + 1;
    h.mouse_at(
        width.saturating_sub(1),
        y,
        MouseEventKind::Down(MouseButton::Left),
    );
    assert!(h.app.sidebar_dragging, "divider press starts a drag");
    h.mouse_at(width + 6, y, MouseEventKind::Drag(MouseButton::Left));
    assert!(
        h.app
            .config
            .sidebar_width
            .is_some_and(|configured| configured > width),
        "drag widened the sidebar"
    );
    h.mouse_at(width + 6, y, MouseEventKind::Up(MouseButton::Left));
    assert!(!h.app.sidebar_dragging, "release ends the drag");
}

#[test]
fn typed_confirm_buttons_and_escape_paths_work_on_narrow_screens() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new();
    write(&fixture.root, "extra.txt", "extra\n");
    let mut h = Harness::new(fixture.app(), 12, 10);
    h.app.marked = vec![
        git_diff::app::Mark {
            path: "notes.txt".to_owned(),
            group: git_diff::app::Group::Untracked,
        },
        git_diff::app::Mark {
            path: "extra.txt".to_owned(),
            group: git_diff::app::Group::Untracked,
        },
    ];
    h.key(KeyCode::Char('D'));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Confirm(
            git_diff::app::Confirm::Typed { .. }
        ))
    ));
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::ConfirmYes));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Confirm(
            git_diff::app::Confirm::Typed { .. }
        ))
    ));
    assert!(
        h.app
            .notice
            .as_deref()
            .is_some_and(|notice| notice.contains("type delete exactly")),
        "wrong typed input must explain the refusal"
    );
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::ConfirmNo));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.overlay.is_none());
}

#[test]
fn hidden_rows_jump_and_repos_accept_clicks() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    h.key(KeyCode::Down).key(KeyCode::Char('W'));
    h.key(KeyCode::F(4));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Hidden { .. })
    ));
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::OverlayRow(0)));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(
        h.app
            .hidden
            .as_ref()
            .is_some_and(|list| list.entries.is_empty()),
        "double click restores the hidden path"
    );
    h.key(KeyCode::Esc);

    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    h.ctrl('p');
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Jump { .. })
    ));
    let target = git_diff::ui::jump::filtered(&h.app, "")
        .first()
        .and_then(|entry| match &entry.target {
            git_diff::ui::jump::Target::File(path) => Some(path.clone()),
            _ => None,
        })
        .expect("a file target");
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::OverlayRow(0)));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.overlay.is_none());
    assert_eq!(h.selected_path(), Some(target.as_str()));

    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    h.app.recent_repos = vec![fixture.root.clone()];
    h.ctrl('o');
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Repos { .. })
    ));
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::OverlayRow(0)));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.overlay.is_none());
}

#[test]
fn wrapped_diff_rows_take_clicks() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Enter).key(KeyCode::Char('T'));
    assert!(h.app.diff.as_ref().expect("diff").wrap_lines);
    let (x, y, row) = h
        .app
        .mouse_hits
        .iter()
        .find_map(|(area, action)| match action {
            MouseAction::DiffRow(row) if *row > 0 => Some((area.x + 1, area.y, *row)),
            _ => None,
        })
        .expect("a visible wrapped diff row");
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert_eq!(h.app.diff.as_ref().expect("diff").row, row);
}

#[test]
fn fullscreen_composer_footer_controls_take_clicks() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('c'));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Composer(_))
    ));
    // Move away from Changes to paint the full-screen composer variant.
    h.app.place = Place::History;
    h.redraw();
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::ComposerSignoff));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Composer(ref composer)) if composer.signoff
    ));
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::ComposerCancel));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.overlay.is_none());
}

#[test]
fn tiny_terminal_renders_overlays_without_panicking() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 12, 4);
    for key in [
        KeyCode::F(1),
        KeyCode::Esc,
        KeyCode::F(2),
        KeyCode::Esc,
        KeyCode::Char(':'),
        KeyCode::Esc,
        KeyCode::F(3),
        KeyCode::Esc,
        KeyCode::F(4),
        KeyCode::Esc,
        KeyCode::Char('3'),
        KeyCode::Char('n'),
        KeyCode::Esc,
        KeyCode::Char('4'),
        KeyCode::Char('s'),
        KeyCode::Esc,
        KeyCode::Char('5'),
    ] {
        h.key(key);
    }
}

#[test]
fn clicking_a_section_header_does_not_select_it() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    let before = h.app.selected;
    let mut found = None;
    for hit in &h.app.hit_lists {
        for (line, index) in &hit.rows {
            if matches!(h.app.rows[*index], git_diff::app::Row::Header { .. }) {
                found = Some((hit.area, *line));
                break;
            }
        }
        if found.is_some() {
            break;
        }
    }
    let (area, line) = found.expect("a header row hit");
    h.mouse_at(
        area.x + 1,
        area.y + line,
        MouseEventKind::Down(MouseButton::Left),
    );
    assert_eq!(
        h.app.selected, before,
        "header click must not select header"
    );
    assert!(h.app.selected_entry().is_some());
}

#[test]
fn clicking_a_file_queues_its_diff_preview() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    let (area, line) = h
        .app
        .hit_lists
        .iter()
        .flat_map(|hit| {
            hit.rows
                .iter()
                .map(move |(line, index)| (hit.area, *line, *index))
        })
        .find(|(_, _, index)| {
            matches!(
                &h.app.snapshot.entries[match h.app.rows[*index] {
                    git_diff::app::Row::Entry { index, .. } => index,
                    _ => return false,
                }]
                .path,
                p if p == "alpha.txt"
            )
        })
        .map(|(area, line, _)| (area, line))
        .expect("alpha row");
    h.mouse_at(
        area.x + 2,
        area.y + line,
        MouseEventKind::Down(MouseButton::Left),
    );
    assert_eq!(h.selected_path(), Some("alpha.txt"));
    assert_eq!(
        h.app.diff.as_ref().map(|diff| diff.path.as_str()),
        Some("alpha.txt"),
        "clicking a file must preview its diff"
    );
}

#[test]
fn docked_composer_cancel_signoff_and_diff_footer_clicks_work() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 180, 40);
    h.key(KeyCode::Char('c'));
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::ComposerSignoff));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Composer(ref composer)) if composer.signoff
    ));
    assert!(
        !h.app
            .mouse_hits
            .iter()
            .any(|(_, action)| matches!(action, MouseAction::CommitMenu)),
        "the chevron is intentionally gone while composing"
    );
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::ComposerCancel));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.overlay.is_none());

    // Diff footer controls: fold, wrap, search, and line selection by drag.
    h.key(KeyCode::Down).key(KeyCode::Enter);
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::DiffFold));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(!h.app.diff.as_ref().expect("diff").context_folded);
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::DiffWrap));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.diff.as_ref().expect("diff").wrap_lines);
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::StartSearch));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.diff.as_ref().expect("diff").searching);
    h.key(KeyCode::Esc);

    let rows: Vec<(u16, u16, usize)> = h
        .app
        .mouse_hits
        .iter()
        .filter_map(|(area, action)| match action {
            MouseAction::DiffRow(row) => Some((area.x + 1, area.y, *row)),
            _ => None,
        })
        .take(3)
        .collect();
    assert!(rows.len() >= 2, "need at least two diff rows");
    let (x0, y0, row0) = rows[0];
    let (x1, y1, row1) = rows[rows.len() - 1];
    h.mouse_at(x0, y0, MouseEventKind::Down(MouseButton::Left));
    h.mouse_at(x1, y1, MouseEventKind::Drag(MouseButton::Left));
    h.mouse_at(x1, y1, MouseEventKind::Up(MouseButton::Left));
    assert_eq!(
        h.app.diff.as_ref().expect("diff").visual,
        Some(row0.min(row1))
    );
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::DiffStage));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(
        h.app.counts.changes == 0 || h.app.notice.is_some(),
        "clicking stage must invoke the hunk/line stage path"
    );
}

#[test]
fn marked_rows_do_not_steal_row_icon_clicks_and_edge_click_is_not_drag() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    // Mark alpha (Changes), then click beta's selected-row stage glyph in Staged.
    h.key(KeyCode::Down)
        .key(KeyCode::Char('m'))
        .key(KeyCode::Up);
    assert_eq!(h.app.marked.len(), 1);
    let area = h.app.hit_row_stage.expect("stage glyph");
    h.mouse_at(
        area.x + area.width - 1,
        area.y,
        MouseEventKind::Down(MouseButton::Left),
    );
    assert_eq!(h.app.counts.staged, 0, "clicking beta must unstage beta");
    assert!(
        h.app
            .snapshot
            .entries
            .iter()
            .any(|entry| entry.path == "alpha.txt" && !entry.staged() && entry.unstaged()),
        "the unrelated marked alpha row must stay unstaged"
    );

    // Clicking the last cell of a file row near the divider selects the row, not drag.
    let (list_area, line) = h
        .app
        .hit_lists
        .iter()
        .flat_map(|hit| {
            hit.rows
                .iter()
                .map(|(line, index)| (hit.area, *line, *index))
        })
        .find(|(_, _, index)| {
            matches!(
                h.app.rows.get(*index),
                Some(git_diff::app::Row::Entry { .. })
            )
        })
        .map(|(area, line, _)| (area, line))
        .expect("a file row");
    h.mouse_at(
        list_area.x + list_area.width - 1,
        list_area.y + line,
        MouseEventKind::Down(MouseButton::Left),
    );
    assert!(
        !h.app.sidebar_dragging,
        "row edge must win over divider drag"
    );
}

#[test]
fn place_footer_actions_and_search_inputs_take_clicks() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    // Changes filter footer.
    let (x, y) = hit_point(&h, |action| matches!(action, MouseAction::StartFilter));
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.filtering);
    h.key(KeyCode::Esc);

    // Branches new-branch footer action opens the prompt.
    h.key(KeyCode::Char('3'));
    let (x, y) = hit_point(&h, |action| {
        matches!(
            action,
            MouseAction::PlaceAction(git_diff::app::PlaceAction::BranchNew)
        )
    });
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Prompt(_))
    ));
    h.key(KeyCode::Esc);

    // Stash footer action opens the stash scope menu.
    h.key(KeyCode::Char('4'));
    let (x, y) = hit_point(&h, |action| {
        matches!(
            action,
            MouseAction::PlaceAction(git_diff::app::PlaceAction::StashNew)
        )
    });
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Scope(_))
    ));
    h.key(KeyCode::Esc);

    // History message filter action opens the prompt.
    h.key(KeyCode::Char('2'));
    let (x, y) = hit_point(&h, |action| {
        matches!(
            action,
            MouseAction::PlaceAction(git_diff::app::PlaceAction::HistoryMessage)
        )
    });
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Prompt(_))
    ));
    h.key(KeyCode::Esc);

    // Settings and Help search footers.
    h.key(KeyCode::F(1));
    let (x, y) = hit_point(&h, |action| {
        matches!(action, MouseAction::StartOverlaySearch)
    });
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.settings_searching);
    h.key(KeyCode::Esc).key(KeyCode::Esc);
    h.key(KeyCode::F(2));
    let (x, y) = hit_point(&h, |action| {
        matches!(action, MouseAction::StartOverlaySearch)
    });
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.help_searching);
}

#[test]
fn hidden_overlay_scrolls_and_frames_popups_inside_short_terminals() {
    use git_diff::git::write::Hidden;
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 100, 30);
    h.resize(100, 10);
    h.key(KeyCode::F(4));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Hidden { .. })
    ));
    h.app.hidden = Some(git_diff::app::HiddenList {
        entries: (0..12)
            .map(|index| Hidden {
                path: format!("hidden-{index}.txt"),
                skip: false,
            })
            .collect(),
        selected: 0,
    });
    h.redraw();
    for _ in 0..10 {
        h.key(KeyCode::Char('j'));
    }
    let screen = h.screen();
    assert!(
        screen.contains("hidden-10.txt"),
        "selected row visible:\n{screen}"
    );
    assert!(!screen.contains("hidden-0.txt"), "list scrolled:\n{screen}");

    // Tiny terminal: settings and repos popups stay within the frame.
    h.key(KeyCode::Esc);
    h.resize(12, 4);
    h.key(KeyCode::F(1));
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Settings { .. })
    ));
    h.key(KeyCode::Esc);
    h.app.recent_repos = vec![fixture.root.clone()];
    h.ctrl('o');
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Repos { .. })
    ));
}

#[test]
fn merge_controls_take_clicks() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let fixture = Fixture::new_conflict();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('5'));
    let target = git_diff::merge::Choice::Theirs;
    let (x, y) = hit_point(
        &h,
        |action| matches!(action, MouseAction::MergeChoice(choice) if choice == target),
    );
    h.mouse_at(x, y, MouseEventKind::Down(MouseButton::Left));
    let resolver = h.app.resolver.as_ref().expect("resolver");
    let chosen = resolver
        .blocks()
        .iter()
        .find_map(|block| match block {
            git_diff::merge::Block::Conflict(conflict) => Some(conflict.choice),
            _ => None,
        })
        .expect("a conflict");
    assert_eq!(chosen, target);
}

#[test]
fn graph_hover_highlights_lane_and_workspace_tabs_cycle_and_close() {
    let fixture = Fixture::new();
    let second_temp = tempfile::tempdir().expect("second temp");
    let second = second_temp.path().join("second");
    fs::create_dir_all(&second).expect("second repo dir");
    git(&second, &["init", "-b", "main"]);
    git(&second, &["config", "user.name", "git-diff tests"]);
    git(&second, &["config", "user.email", "tests@localhost"]);
    write(&second, "second.txt", "second\n");
    git(&second, &["add", "."]);
    git(&second, &["commit", "-m", "second repo commit"]);
    let root = fs::canonicalize(&fixture.root).expect("root canonical");
    let second = fs::canonicalize(&second).expect("second canonical");

    let mut h = Harness::new(fixture.app(), 120, 40);
    h.app.workspace_tabs = vec![root.clone(), second.clone()];
    h.key(KeyCode::Char('6'));
    h.redraw();
    let (rect, lane) = h
        .app
        .hit_graph_lanes
        .iter()
        .find(|(_, lane)| *lane == 0)
        .copied()
        .expect("graph lane hit rect");
    assert!(h.app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Moved,
        column: rect.x,
        row: rect.y,
        modifiers: KeyModifiers::NONE,
    }));
    h.redraw();
    assert_eq!(h.app.hover_lane, Some(0));
    assert!(
        h.screen().contains("workspace"),
        "sidebar missing:\n{}",
        h.screen()
    );

    h.app
        .handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::CONTROL));
    h.redraw();
    assert_eq!(h.app.repo_name, "second");
    assert_eq!(h.app.workspace_tabs.len(), 2);

    h.app
        .handle_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::CONTROL));
    h.redraw();
    assert_eq!(h.app.repo_name, "repo");
    assert_eq!(h.app.workspace_tabs.len(), 2);

    h.app
        .handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL));
    h.redraw();
    assert_eq!(h.app.repo_name, "second");
    assert_eq!(h.app.workspace_tabs.len(), 1);

    h.app
        .handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL));
    h.redraw();
    assert!(
        h.screen().contains("cannot close the last workspace tab"),
        "last tab refusal missing:\n{}",
        h.screen()
    );
    let _ = lane;
}

#[test]
fn fine_merge_picks_and_orders_individual_lines() {
    let fixture = Fixture::new_conflict();
    let mut h = Harness::new(fixture.app(), 120, 40);

    h.key(KeyCode::Char('5')).key(KeyCode::Char('f'));
    let screen = h.screen();
    assert!(
        screen.contains("fine merge"),
        "fine title missing:\n{screen}"
    );
    assert!(screen.contains("ours") && screen.contains("base") && screen.contains("theirs"));
    assert!(screen.contains("main") && screen.contains("topic"));

    // Esc cancels the picker without touching the block.
    h.key(KeyCode::Esc);
    assert!(h.app.resolver.as_ref().expect("resolver").fine.is_none());
    assert!(h.screen().contains("main"));

    h.key(KeyCode::Char('f'));
    // Clear, then pick ours, move to theirs and pick it, then move theirs up.
    h.key(KeyCode::Char('x'));
    h.key(KeyCode::Char(' '));
    h.key(KeyCode::Char('j')).key(KeyCode::Char('j'));
    h.key(KeyCode::Char(' '));
    h.key(KeyCode::Char('K'));
    assert!(
        h.screen().contains("[1]"),
        "order marker missing:\n{}",
        h.screen()
    );
    h.key(KeyCode::Enter);

    let resolver = h.app.resolver.as_ref().expect("resolver");
    assert_eq!(resolver.unresolved(), 0);
    assert_eq!(resolver.render(), "topic\nmain\n");
    assert!(resolver.fine.is_none());

    h.key(KeyCode::Char('s'));
    let saved = fs::read_to_string(fixture.root.join("conflict.txt")).expect("saved conflict");
    assert_eq!(saved, "topic\nmain\n");
}

#[test]
fn result_editor_edits_applies_cancels_and_saves() {
    let fixture = Fixture::new_conflict();
    let mut h = Harness::new(fixture.app(), 120, 40);

    h.key(KeyCode::Char('5'));
    // Refused while any conflict is unresolved.
    h.key(KeyCode::Char('E'));
    assert!(h.app.resolver.as_ref().expect("resolver").editor.is_none());
    assert!(h.screen().contains("still unresolved"));

    h.key(KeyCode::Char('t'));
    h.key(KeyCode::Char('E'));
    assert!(h.app.resolver.as_ref().expect("resolver").editor.is_some());
    assert!(
        h.screen().contains("editing result"),
        "editor title missing:\n{}",
        h.screen()
    );

    h.key(KeyCode::End).key(KeyCode::Enter);
    h.text_keys("edit");
    h.key(KeyCode::F(5));

    let resolver = h.app.resolver.as_ref().expect("resolver");
    assert!(resolver.editor.is_none());
    assert_eq!(resolver.render(), "topic\nedit\n");
    assert!(!resolver.saved);
    assert!(
        h.screen().contains("edited"),
        "edited marker missing:\n{}",
        h.screen()
    );

    // Esc cancels a second edit without changing the applied result.
    h.key(KeyCode::Char('E')).text_keys("zzz").key(KeyCode::Esc);
    assert_eq!(
        h.app.resolver.as_ref().expect("resolver").render(),
        "topic\nedit\n"
    );
    // Ctrl+C also cancels the editor mode instead of quitting the app.
    h.key(KeyCode::Char('E')).text_keys("qq").ctrl('c');
    assert!(h.app.resolver.as_ref().expect("resolver").editor.is_none());
    assert!(!h.app.should_quit);
    assert_eq!(
        h.app.resolver.as_ref().expect("resolver").render(),
        "topic\nedit\n"
    );

    h.key(KeyCode::Char('s'));
    let saved = fs::read_to_string(fixture.root.join("conflict.txt")).expect("saved conflict");
    assert_eq!(saved, "topic\nedit\n");

    // A block choice invalidates the manual override.
    h.key(KeyCode::Char('o'));
    let resolver = h.app.resolver.as_ref().expect("resolver");
    assert!(resolver.result_override.is_none());
    assert_eq!(resolver.render(), "main\n");
}

#[test]
fn file_history_filters_history_to_selected_path() {
    let fixture = Fixture::new();
    // Unstage the fixture's staged beta, then commit only a new path so the
    // path filter has a commit it must hide.
    git(&fixture.root, &["reset", "--quiet"]);
    write(&fixture.root, "delta.txt", "delta\n");
    git(&fixture.root, &["add", "delta.txt"]);
    git(&fixture.root, &["commit", "-m", "delta only"]);

    let mut h = Harness::new(fixture.app(), 120, 40);
    let mut selected = 0;
    while h.selected_path() != Some("alpha.txt") && selected < 6 {
        h.key(KeyCode::Char('j'));
        selected += 1;
    }
    assert_eq!(h.selected_path(), Some("alpha.txt"));
    h.key(KeyCode::Char('L'));
    assert_eq!(h.app.place, Place::History);
    h.expect_text("initial")
        .expect_text("path:alpha.txt")
        .expect_no_text("delta only");
}

#[test]
fn compare_selected_ref_shows_changes_against_head() {
    let fixture = Fixture::new();
    git(&fixture.root, &["stash", "push", "-u", "-m", "work"]);
    git(&fixture.root, &["switch", "-c", "topic"]);
    write(&fixture.root, "topic.txt", "topic\n");
    git(&fixture.root, &["add", "topic.txt"]);
    git(&fixture.root, &["commit", "-m", "topic commit"]);
    git(&fixture.root, &["switch", "main"]);

    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('3'));
    h.key(KeyCode::Char('j'));
    assert_eq!(h.app.branches.selected_name(), Some("topic"));
    h.key(KeyCode::Char('C'));
    h.expect_text("compare topic")
        .expect_text("topic.txt")
        .expect_text("+topic");
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::RangePatch { .. })
    ));
    h.key(KeyCode::Esc);
    assert!(h.app.overlay.is_none());
}

#[test]
fn stash_branch_creates_branch_and_restores_changes() {
    let fixture = Fixture::new();
    git(
        &fixture.root,
        &["stash", "push", "-u", "-m", "stash for branch"],
    );
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('4'));
    h.expect_text("stash for branch");
    h.key(KeyCode::Char('b'));
    h.expect_text("branch from stash");
    h.text_keys("from-stash");
    h.key(KeyCode::Enter);
    assert_eq!(
        git_text(&fixture.root, &["branch", "--show-current"]),
        "from-stash"
    );
    assert_eq!(git_text(&fixture.root, &["stash", "list"]), "");
    assert!(
        fs::read_to_string(fixture.root.join("alpha.txt"))
            .expect("alpha restored")
            .contains("worktree")
    );
    assert!(fixture.root.join("notes.txt").exists());
}

#[test]
fn stash_with_message_and_copy_patch_from_list_and_peek() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('4'));
    h.key(KeyCode::Char('m'));
    h.expect_text("stash message");
    h.text_keys("custom stash");
    h.key(KeyCode::Enter);
    assert_eq!(h.app.stash.entries.len(), 1);
    assert!(
        h.app.stash.entries[0].subject.contains("custom stash"),
        "{}",
        h.app.stash.entries[0].subject
    );
    h.key(KeyCode::Char('P'));
    h.expect_text("copied diff --git");
    h.key(KeyCode::Enter);
    assert!(h.app.stash.peek.is_some());
    h.key(KeyCode::Char('y'));
    h.expect_text("copied diff --git");
}

#[test]
fn submodule_update_and_sync_from_workspace_picker() {
    let temp = tempfile::tempdir().expect("temp");
    let sub = temp.path().join("sub");
    fs::create_dir_all(&sub).expect("sub dir");
    git(&sub, &["init", "-b", "main"]);
    git(&sub, &["config", "user.name", "git-diff tests"]);
    git(&sub, &["config", "user.email", "tests@localhost"]);
    write(&sub, "inside.txt", "inside\n");
    git(&sub, &["add", "."]);
    git(&sub, &["commit", "-m", "sub init"]);

    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    git(&root, &["config", "protocol.file.allow", "always"]);
    write(&root, "root.txt", "root\n");
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "root init"]);
    git(
        &root,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            sub.to_str().expect("sub path"),
            "mods/sub",
        ],
    );
    git(&root, &["commit", "-m", "add submodule"]);
    git(&root, &["submodule", "deinit", "-f", "--", "mods/sub"]);
    let sub_path = root.join("mods/sub");
    if sub_path.exists() {
        fs::remove_dir_all(&sub_path).expect("remove submodule worktree");
    }
    assert!(
        git_text(&root, &["submodule", "status"]).starts_with('-'),
        "submodule should start uninitialised: {}",
        git_text(&root, &["submodule", "status"])
    );

    let cli = Cli {
        path: root.clone(),
        frame: true,
        json: false,
        keys: None,
        color: Some(ColorMode::Never),
        no_syntax: true,
        config: None,
        no_config: true,
        repo: None,
        init: false,
        clone_url: None,
    };
    let repo = Repo::discover(&root).expect("repository");
    let app = App::new(repo, &cli).expect("app");
    let mut h = Harness::new(app, 120, 40);
    assert_eq!(h.app.submodules.len(), 1);
    h.ctrl('o');
    h.expect_text("mods/sub");
    let repo_count = h.app.recent_repos.len();
    for _ in 0..repo_count {
        h.key(KeyCode::Char('j'));
    }
    h.key(KeyCode::Char('u'));
    assert!(
        root.join("mods/sub/inside.txt").exists(),
        "submodule update must restore the worktree"
    );
    h.key(KeyCode::Char('s'));
    assert_eq!(
        h.app.notice.as_deref(),
        Some("synchronised submodule mods/sub")
    );
    h.expect_text("synchronised submodule mods/sub");
}

#[test]
fn reflog_can_create_branch_and_checkout_commit() {
    let fixture = Fixture::new();
    git(&fixture.root, &["commit", "-m", "second commit"]);
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('2'));
    h.key(KeyCode::Char('L'));
    h.expect_text("reflog").expect_text("second commit");
    h.key(KeyCode::Char('b'));
    h.expect_text("new branch");
    h.text_keys("from-reflog");
    h.key(KeyCode::Enter);
    assert_eq!(
        git_text(&fixture.root, &["branch", "--list", "from-reflog"]),
        "from-reflog"
    );

    h.key(KeyCode::Char('L'));
    h.key(KeyCode::Char('o'));
    h.expect_text("check out");
    h.key(KeyCode::Char('y'));
    assert_eq!(
        git_text(&fixture.root, &["branch", "--show-current"]),
        "",
        "checkout from reflog should detach HEAD"
    );
}

#[test]
fn resolver_can_take_all_ours_or_all_theirs() {
    let fixture = Fixture::new_conflict_two_blocks();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('5'));
    assert_eq!(h.app.resolver.as_ref().expect("resolver").unresolved(), 2);
    h.key(KeyCode::Char('O'));
    let resolver = h.app.resolver.as_ref().expect("resolver");
    assert_eq!(resolver.unresolved(), 0);
    assert!(
        resolver
            .conflicts_iter()
            .all(|(_, conflict)| conflict.choice == git_diff::merge::Choice::Ours)
    );
    h.key(KeyCode::Char('T'));
    let resolver = h.app.resolver.as_ref().expect("resolver");
    assert!(
        resolver
            .conflicts_iter()
            .all(|(_, conflict)| conflict.choice == git_diff::merge::Choice::Theirs)
    );
    h.expect_text("0 unresolved");
}

#[test]
fn composer_recent_messages_picker_reuses_subject_and_body() {
    let fixture = Fixture::new();
    git(
        &fixture.root,
        &["commit", "-m", "subject line", "-m", "body text"],
    );
    write(&fixture.root, "staged.txt", "staged\n");
    git(&fixture.root, &["add", "staged.txt"]);
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('c'));
    h.text_keys("draft");
    h.ctrl('r');
    h.expect_text("recent commit messages")
        .expect_text("subject line");
    h.key(KeyCode::Esc);
    match &h.app.overlay {
        Some(git_diff::app::Overlay::Composer(composer)) => {
            assert_eq!(composer.subject, "draft");
        }
        _ => panic!("cancel should return to the composer"),
    }
    h.ctrl('r');
    h.key(KeyCode::Enter);
    match &h.app.overlay {
        Some(git_diff::app::Overlay::Composer(composer)) => {
            assert_eq!(composer.subject, "subject line");
            assert_eq!(composer.body, "body text");
        }
        _ => panic!("enter should return to the composer with the message"),
    }
}

#[test]
fn history_creates_an_annotated_tag_with_message() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('2'));
    h.key(KeyCode::Char('T'));
    h.expect_text("new annotated tag");
    h.text_keys("v2");
    h.key(KeyCode::Enter);
    h.expect_text("tag message");
    h.text_keys("release two");
    h.key(KeyCode::Enter);
    assert_eq!(git_text(&fixture.root, &["cat-file", "-t", "v2"]), "tag");
    assert_eq!(
        git_text(
            &fixture.root,
            &[
                "for-each-ref",
                "refs/tags/v2",
                "--format=%(contents:subject)"
            ]
        ),
        "release two"
    );
}

#[test]
fn blame_copies_line_commit_and_jumps_to_inspector() {
    let fixture = Fixture::new();
    let head = git_text(&fixture.root, &["rev-parse", "HEAD"]);
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('j'));
    while h.selected_path() != Some("alpha.txt") {
        h.key(KeyCode::Char('j'));
    }
    h.key(KeyCode::Char('B'));
    h.expect_text("blame alpha.txt");
    h.key(KeyCode::Char('y'));
    assert_eq!(
        h.app.notice.as_deref(),
        Some(format!("copied {head}").as_str())
    );
    assert!(h.app.overlay.is_none());

    h.key(KeyCode::Char('B'));
    h.key(KeyCode::Char('j'));
    h.key(KeyCode::Enter);
    assert_eq!(h.app.place, Place::History);
    assert_eq!(h.app.focus, Focus::Inspector);
    let inspector = h.app.history.inspector.as_ref().expect("inspector");
    assert_eq!(inspector.oid, head);
    assert!(
        h.app
            .notice
            .as_deref()
            .is_some_and(|notice| notice.contains("from blame line 2")),
        "notice was {:?}",
        h.app.notice
    );
}

#[test]
fn file_filter_excludes_bang_terms() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('/'));
    h.text_keys("!alpha");
    assert_eq!(h.app.filter, "!alpha");
    h.key(KeyCode::Enter);
    h.expect_no_text("alpha.txt")
        .expect_text("beta.txt")
        .expect_text("notes.txt");
    // A lone `!` is a no-op instead of narrowing everything away.
    h.key(KeyCode::Esc).key(KeyCode::Char('/')).text_keys("!");
    h.key(KeyCode::Enter);
    h.expect_text("alpha.txt").expect_text("beta.txt");
}

#[test]
fn tag_checkout_and_copy_ref_name() {
    let fixture = Fixture::new_with_remote();
    let tag_target = git_text(&fixture.root, &["rev-parse", "v1^{}"]);
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('3'));
    h.key(KeyCode::Tab).key(KeyCode::Tab);
    assert_eq!(h.app.branches.selected_name(), Some("v1"));
    h.key(KeyCode::Char('y'));
    assert_eq!(h.app.notice.as_deref(), Some("copied v1"));
    h.key(KeyCode::Enter);
    h.expect_text("check out");
    h.key(KeyCode::Char('y'));
    assert_eq!(git_text(&fixture.root, &["branch", "--show-current"]), "");
    assert_eq!(git_text(&fixture.root, &["rev-parse", "HEAD"]), tag_target);
}

#[test]
fn file_history_opens_from_blame_and_inspector_files() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    while h.selected_path() != Some("alpha.txt") {
        h.key(KeyCode::Char('j'));
    }
    h.key(KeyCode::Char('B'));
    h.key(KeyCode::Char('L'));
    assert_eq!(h.app.place, Place::History);
    assert_eq!(h.app.history.filter.path.as_deref(), Some("alpha.txt"));
    h.expect_text("path:alpha.txt").expect_text("initial");

    h.key(KeyCode::Esc);
    assert_eq!(h.app.place, Place::History);
    h.key(KeyCode::Enter);
    assert!(h.app.history.inspector.is_some());
    h.key(KeyCode::Tab);
    assert_eq!(h.app.focus, Focus::Worktree);
    let path = h
        .app
        .history
        .inspector
        .as_ref()
        .and_then(|inspector| {
            inspector.detail.as_ref().and_then(|detail| {
                detail
                    .files
                    .get(inspector.selected)
                    .map(|file| file.path.clone())
            })
        })
        .expect("inspector file");
    h.key(KeyCode::Char('L'));
    assert_eq!(h.app.place, Place::History);
    assert_eq!(h.app.history.filter.path.as_deref(), Some(path.as_str()));
    assert!(h.app.history.inspector.is_none());
}

#[test]
fn resolver_cycles_previous_and_next_conflicted_file() {
    let fixture = Fixture::new_two_conflicts();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('5'));
    assert_eq!(h.app.resolver.as_ref().expect("resolver").path, "a.txt");
    h.key(KeyCode::Char('n'));
    assert_eq!(h.app.resolver.as_ref().expect("resolver").path, "b.txt");
    h.key(KeyCode::Char('n'));
    assert_eq!(h.app.resolver.as_ref().expect("resolver").path, "a.txt");
    h.key(KeyCode::Char('N'));
    assert_eq!(h.app.resolver.as_ref().expect("resolver").path, "b.txt");
    h.key(KeyCode::Char('N'));
    assert_eq!(h.app.resolver.as_ref().expect("resolver").path, "a.txt");
}

#[test]
fn resolver_reversed_both_keeps_theirs_then_ours_order() {
    let fixture = Fixture::new_conflict();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('5'));
    h.key(KeyCode::Char('B'));
    let resolver = h.app.resolver.as_ref().expect("resolver");
    assert_eq!(resolver.unresolved(), 0);
    assert_eq!(resolver.render(), "topic\nmain\n");
    h.key(KeyCode::Char('u'));
    assert_eq!(h.app.resolver.as_ref().expect("resolver").unresolved(), 1);
}

#[test]
fn ctrl_y_redoes_an_undo_and_refuses_after_index_changes() {
    let fixture = Fixture::new();
    git(&fixture.root, &["commit", "-m", "second commit"]);
    let before = git_text(&fixture.root, &["rev-parse", "HEAD"]);
    let mut h = Harness::new(fixture.app(), 120, 40);

    h.ctrl('z');
    h.key(KeyCode::Char('y'));
    assert_ne!(git_text(&fixture.root, &["rev-parse", "HEAD"]), before);
    h.ctrl('y');
    assert_eq!(git_text(&fixture.root, &["rev-parse", "HEAD"]), before);
    h.expect_text("redid commit");

    // A second undo followed by an index change makes redo refuse safely.
    h.ctrl('z');
    h.key(KeyCode::Char('y'));
    let undone = git_text(&fixture.root, &["rev-parse", "HEAD"]);
    git(
        &fixture.root,
        &["reset", "--quiet", "HEAD", "--", "beta.txt"],
    );
    h.ctrl('y');
    assert_eq!(git_text(&fixture.root, &["rev-parse", "HEAD"]), undone);
    h.expect_text("index changed since that undo");
}

#[test]
fn ctrl_y_redoes_an_undone_root_commit_with_staged_work_present() {
    let fixture = Fixture::new();
    let before = git_text(&fixture.root, &["rev-parse", "HEAD"]);
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.ctrl('z');
    h.key(KeyCode::Char('y'));
    assert!(!h.app.repo.head_exists().expect("head check"));
    h.ctrl('y');
    assert_eq!(git_text(&fixture.root, &["rev-parse", "HEAD"]), before);
    h.expect_text("redid commit");
}

#[test]
fn bracket_t_cycles_open_editor_tabs() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Enter);
    assert_eq!(
        h.app.diff.as_ref().map(|diff| diff.path.as_str()),
        Some("beta.txt")
    );
    h.key(KeyCode::Tab);
    h.key(KeyCode::Char('j'));
    h.key(KeyCode::Enter);
    assert_eq!(
        h.app.diff.as_ref().map(|diff| diff.path.as_str()),
        Some("alpha.txt")
    );
    assert_eq!(h.app.open_tabs.len(), 2);

    h.key(KeyCode::Char(']')).key(KeyCode::Char('t'));
    assert_eq!(
        h.app.diff.as_ref().map(|diff| diff.path.as_str()),
        Some("beta.txt")
    );
    h.key(KeyCode::Char(']')).key(KeyCode::Char('t'));
    assert_eq!(
        h.app.diff.as_ref().map(|diff| diff.path.as_str()),
        Some("alpha.txt")
    );
    h.key(KeyCode::Char('[')).key(KeyCode::Char('t'));
    assert_eq!(
        h.app.diff.as_ref().map(|diff| diff.path.as_str()),
        Some("beta.txt")
    );
}

#[test]
fn scope_menu_message_key_creates_named_stash_with_chosen_scope() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('4'));
    h.key(KeyCode::Char('s'));
    h.key(KeyCode::Char('u'));
    h.key(KeyCode::Char('m'));
    h.expect_text("stash message");
    h.text_keys("scope message");
    h.key(KeyCode::Enter);
    assert_eq!(h.app.stash.entries.len(), 1);
    assert!(
        h.app.stash.entries[0].subject.contains("scope message"),
        "{}",
        h.app.stash.entries[0].subject
    );
    assert!(
        !fixture.root.join("notes.txt").exists(),
        "the untracked scope should take the new file too"
    );
}

#[test]
fn list_copies_staged_and_untracked_file_patches() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    assert_eq!(h.selected_path(), Some("beta.txt"));
    h.key(KeyCode::Char('Y'));
    let notice = h.app.notice.clone().expect("copy notice");
    assert!(notice.contains("copied diff --git"), "{notice}");
    assert!(notice.contains("beta.txt"), "{notice}");

    h.key(KeyCode::Char('j')).key(KeyCode::Char('j'));
    assert_eq!(h.selected_path(), Some("notes.txt"));
    h.key(KeyCode::Char('Y'));
    let notice = h.app.notice.clone().expect("copy notice");
    assert!(notice.contains("notes.txt"), "{notice}");
}

#[test]
fn history_quick_filters_by_selected_commit_author() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('2'));
    h.key(KeyCode::Char('A'));
    assert_eq!(
        h.app.history.filter.author.as_deref(),
        Some("git-diff tests")
    );
    h.expect_text("author:git-diff tests");
    h.key(KeyCode::Esc);
    assert!(h.app.history.filter.author.is_none());
}

#[test]
fn settings_reset_to_defaults_with_capital_r() {
    use git_diff::config::{Config, Setting};
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::F(1));
    let index = Setting::ALL
        .iter()
        .position(|setting| *setting == Setting::DiffLayout)
        .expect("diff layout setting");
    assert_eq!(index, 0, "the first settings row is diff layout");
    h.key(KeyCode::Char(' '));
    assert_ne!(h.app.config.diff_layout, Config::default().diff_layout);
    h.key(KeyCode::Char('R'));
    assert_eq!(h.app.config.diff_layout, Config::default().diff_layout);
    assert_eq!(h.app.notice.as_deref(), Some("settings reset to defaults"));
}

#[test]
fn capital_n_walks_search_matches_backwards() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    while h.selected_path() != Some("alpha.txt") {
        h.key(KeyCode::Char('j'));
    }
    h.key(KeyCode::Enter);
    h.key(KeyCode::Char('/'));
    h.text_keys("o");
    h.key(KeyCode::Enter);
    let first = h.app.diff.as_ref().expect("diff").row;
    h.key(KeyCode::Char('N'));
    let wrapped = h.app.diff.as_ref().expect("diff").row;
    assert_ne!(wrapped, first, "N should move to another match");
    h.key(KeyCode::Char('N'));
    let previous = h.app.diff.as_ref().expect("diff").row;
    assert_ne!(previous, wrapped, "a second N should keep walking back");
}

#[test]
fn copy_current_hunk_patch_under_cursor() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    while h.selected_path() != Some("alpha.txt") {
        h.key(KeyCode::Char('j'));
    }
    h.key(KeyCode::Enter);
    h.key(KeyCode::Char('G'));
    h.key(KeyCode::Char('U'));
    let notice = h.app.notice.clone().expect("copy notice");
    assert!(notice.contains("copied diff --git"), "{notice}");
    assert!(notice.contains("@@"), "{notice}");
    assert!(notice.contains("+worktree"), "{notice}");
}

#[test]
fn bracket_f_steps_inspector_and_stash_peek_files() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('2')).key(KeyCode::Enter);
    let first = h
        .app
        .history
        .inspector
        .as_ref()
        .expect("inspector")
        .selected;
    h.key(KeyCode::Char(']')).key(KeyCode::Char('f'));
    let second = h
        .app
        .history
        .inspector
        .as_ref()
        .expect("inspector")
        .selected;
    assert_ne!(first, second, "inspector file stepping should move");
    h.key(KeyCode::Char('[')).key(KeyCode::Char('f'));
    assert_eq!(
        h.app
            .history
            .inspector
            .as_ref()
            .expect("inspector")
            .selected,
        first
    );

    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('4'))
        .key(KeyCode::Char('s'))
        .key(KeyCode::Enter)
        .key(KeyCode::Enter);
    assert!(
        h.app
            .stash
            .peek
            .as_ref()
            .is_some_and(|peek| peek.files.len() >= 2)
    );
    h.key(KeyCode::Char(']')).key(KeyCode::Char('f'));
    assert_eq!(h.app.stash.peek.as_ref().expect("peek").selected, 1);
    h.key(KeyCode::Char('[')).key(KeyCode::Char('f'));
    assert_eq!(h.app.stash.peek.as_ref().expect("peek").selected, 0);
}

#[test]
fn undo_restores_a_deleted_annotated_tag() {
    let fixture = Fixture::new();
    git(&fixture.root, &["tag", "-a", "v1", "-m", "release one"]);
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('3'));
    h.key(KeyCode::Tab).key(KeyCode::Tab);
    assert_eq!(h.app.branches.selected_name(), Some("v1"));
    h.key(KeyCode::Char('d'));
    h.text_keys("v1");
    h.key(KeyCode::Enter);
    assert_eq!(git_text(&fixture.root, &["tag", "--list", "v1"]), "");
    h.key(KeyCode::Char('u'));
    assert_eq!(git_text(&fixture.root, &["cat-file", "-t", "v1"]), "tag");
    assert_eq!(
        git_text(
            &fixture.root,
            &[
                "for-each-ref",
                "refs/tags/v1",
                "--format=%(contents:subject)"
            ]
        ),
        "release one"
    );
}

#[test]
fn workspace_picker_removes_other_recent_repositories() {
    let fixture = Fixture::new();
    let other = fixture.root.parent().expect("temp root").join("elsewhere");
    let mut h = Harness::new(fixture.app(), 120, 40);
    let current = h.app.current_repo.clone();
    h.app.recent_repos = vec![current, other.clone()];
    h.ctrl('o');
    assert!(matches!(
        h.app.overlay,
        Some(git_diff::app::Overlay::Repos { .. })
    ));
    h.key(KeyCode::Char('d'));
    assert_eq!(h.app.recent_repos.len(), 2);
    assert!(
        h.app
            .notice
            .as_deref()
            .is_some_and(|notice| notice.contains("cannot remove the open"))
    );
    h.key(KeyCode::Char('j'));
    h.key(KeyCode::Char('d'));
    assert_eq!(h.app.recent_repos.len(), 1);
    assert!(
        h.app
            .notice
            .as_deref()
            .is_some_and(|notice| notice.contains("removed"))
    );
}

#[test]
fn stash_copies_reference_and_peek_path() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('4'))
        .key(KeyCode::Char('s'))
        .key(KeyCode::Enter);
    h.key(KeyCode::Char('y'));
    assert_eq!(h.app.notice.as_deref(), Some("copied stash@{0}"));
    h.key(KeyCode::Enter);
    let path = h
        .app
        .stash
        .peek
        .as_ref()
        .and_then(|peek| peek.files.get(peek.selected))
        .map(|file| file.path.clone())
        .expect("peek file");
    h.key(KeyCode::Char('Y'));
    assert_eq!(
        h.app.notice.as_deref(),
        Some(format!("copied {path}").as_str())
    );
}

#[test]
fn remote_section_push_uses_the_selected_remote() {
    let fixture = Fixture::new_with_remote();
    let backup = fixture.root.parent().expect("temp root").join("backup.git");
    git(
        fixture.root.parent().expect("temp root"),
        &[
            "init",
            "--bare",
            "-b",
            "main",
            backup.to_str().expect("backup path"),
        ],
    );
    git(
        &fixture.root,
        &[
            "remote",
            "add",
            "backup",
            backup.to_str().expect("backup path"),
        ],
    );
    git(&fixture.root, &["push", "backup", "main"]);
    write(&fixture.root, "fresh.txt", "fresh\n");
    git(&fixture.root, &["add", "fresh.txt"]);
    git(&fixture.root, &["commit", "-m", "fresh commit"]);
    let head = git_text(&fixture.root, &["rev-parse", "HEAD"]);

    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('3'));
    h.key(KeyCode::Tab);
    let mut guard = 0;
    while h.app.branches.selected_name() != Some("backup/main") && guard < 10 {
        h.key(KeyCode::Char('j'));
        guard += 1;
    }
    assert_eq!(h.app.branches.selected_name(), Some("backup/main"));
    h.key(KeyCode::Char('p'));
    assert_eq!(
        git_text(
            &fixture.root,
            &[
                "--git-dir",
                backup.to_str().expect("backup path"),
                "rev-parse",
                "main"
            ]
        ),
        head,
        "push should target the selected remote"
    );
}

#[test]
fn composer_ctrl_u_and_ctrl_w_edit_the_active_field() {
    let fixture = Fixture::new();
    let mut h = Harness::new(fixture.app(), 120, 40);
    h.key(KeyCode::Char('c'));
    h.text_keys("hello world");
    h.ctrl('w');
    match &h.app.overlay {
        Some(git_diff::app::Overlay::Composer(composer)) => {
            assert_eq!(composer.subject, "hello ");
        }
        _ => panic!("composer should stay open"),
    }
    h.ctrl('u');
    match &h.app.overlay {
        Some(git_diff::app::Overlay::Composer(composer)) => {
            assert!(composer.subject.is_empty());
        }
        _ => panic!("composer should stay open"),
    }
}
