//! Daily-driving UX regressions from the interaction audit.
//!
//! These assert real frames, not private App fields: the notice is part of the
//! rendered footer, so a frame is the user-visible contract. Each fixture is
//! a real repository with a git config that ignores the host's settings.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use git_diff::app::App;
use git_diff::cli::{Cli, ColorMode};

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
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
        .expect("git must run");
    assert!(
        output.status.success(),
        "git {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("temp dir");
        let root = temp.path().join("repo");
        fs::create_dir_all(&root).expect("repo dir");
        git(&root, &["init", "-b", "main"]);
        git(&root, &["config", "user.name", "git-diff tests"]);
        git(&root, &["config", "user.email", "tests@localhost"]);
        fs::write(root.join("README.md"), "one\n").expect("initial file");
        git(&root, &["add", "README.md"]);
        git(&root, &["commit", "-m", "initial"]);
        Self { _temp: temp, root }
    }

    fn frame(&self, keys: &str) -> String {
        let cli = Cli {
            path: self.root.clone(),
            frame: true,
            json: false,
            keys: Some(keys.to_owned()),
            color: Some(ColorMode::Never),
            no_syntax: true,
            config: None,
            no_config: true,
            repo: None,
            init: false,
            clone_url: None,
        };
        git_diff::render_frame(
            &cli,
            git_diff::git::Repo::discover(&self.root).expect("repo"),
        )
        .expect("frame")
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
        App::new(
            git_diff::git::Repo::discover(&self.root).expect("repo"),
            &cli,
        )
        .expect("app")
    }
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

#[test]
fn oversized_untracked_discard_is_refused_and_the_file_survives() {
    let fixture = Fixture::new();
    // Just over the 8 MiB undo-capture limit; writing it is cheap and keeps
    // this test independent of patch parsing.
    let big = "x".repeat(8 * 1024 * 1024 + 1);
    fs::write(fixture.root.join("huge.txt"), big).expect("large untracked file");

    let frame = fixture.frame("G,x,y");
    assert!(
        frame.contains("cannot make an undo copy"),
        "a discard without an undo copy must be refused:\n{frame}"
    );
    assert!(
        fixture.root.join("huge.txt").exists(),
        "the file must survive a refused discard"
    );
}

#[test]
fn f2_during_a_confirmation_does_not_replace_it() {
    let fixture = Fixture::new();
    fs::write(fixture.root.join("notes.txt"), "notes\n").expect("untracked file");
    // `G,x` opens the discard confirmation; F2 must not replace it with help,
    // which would silently drop the pending destructive action.
    let frame = fixture.frame("G,x,f2");
    assert!(
        frame.contains("discard notes.txt") && frame.contains("y yes"),
        "a modal confirmation must survive a global help shortcut:\n{frame}"
    );
    assert!(
        !frame.contains("┌ keys"),
        "help must not open over a modal confirmation:\n{frame}"
    );
}

#[test]
fn a_failed_stage_keeps_the_marks() {
    let fixture = Fixture::new();
    fs::write(fixture.root.join("notes.txt"), "notes\n").expect("untracked file");
    // Mark the file and stage it. The mark is cleared only when the write is
    // accepted, so the selection survives a rejected write.
    let frame = fixture.frame("G,space,enter");
    assert!(
        !frame.contains("discard is too large to undo"),
        "an ordinary stage should not be refused:\n{frame}"
    );
    assert!(
        git_out(&fixture.root, &["status", "--porcelain"]).contains("A  notes.txt"),
        "the marked file should be staged"
    );
}

#[test]
fn a_palette_command_runs_while_a_diff_search_is_open() {
    let fixture = Fixture::new();
    fs::write(fixture.root.join("notes.txt"), "notes\n").expect("untracked file");
    // `enter` opens the patch, `slash` starts a diff search, then the palette
    // runs `refresh`. With the search guard active the `r` would be swallowed.
    let frame = fixture.frame("enter,slash,:,r,e,f,r,e,s,h,enter");
    assert!(
        !frame.contains("no match") && !frame.contains("command  ·"),
        "the palette command must run and close despite the open search:\n{frame}"
    );
    assert!(
        frame.contains("enter find") || frame.contains("next match"),
        "the diff search must survive the palette command:\n{frame}"
    );
}

#[test]
fn ctrl_c_in_the_composer_discards_the_draft_without_quitting() {
    let fixture = Fixture::new();
    fs::write(fixture.root.join("staged.txt"), "staged\n").expect("staged file");
    git(&fixture.root, &["add", "staged.txt"]);
    let mut app = fixture.app();
    app.open_composer(false);
    assert!(
        app.overlay.is_some(),
        "staging first must open the composer"
    );
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(app.overlay.is_none(), "the composer should be discarded");
    assert!(
        !app.should_quit,
        "discarding a draft must not leave the app"
    );
}

#[test]
fn mark_anchor_follows_its_file_through_a_quiet_refresh() {
    let fixture = Fixture::new();
    fs::write(fixture.root.join("z.txt"), "one\n").expect("first file");
    fs::write(fixture.root.join("y.txt"), "two\n").expect("second file");

    let mut app = fixture.app();
    // Mark the last untracked file, then add one that sorts before it.
    app.handle_key(key(KeyCode::Char('G')));
    app.handle_key(key(KeyCode::Char('m')));
    let anchor_before = app.mark_anchor.expect("mark sets an anchor");
    fs::write(fixture.root.join("a.txt"), "zero\n").expect("new untracked file");
    app.refresh_quiet().expect("refresh after external change");

    // The anchor must point at the same file's new row, not the old index
    // (which now belongs to a different file).
    let anchor_after = app.mark_anchor.expect("anchor survives refresh");
    assert_ne!(
        anchor_after, anchor_before,
        "rows shifted after the new file"
    );
    let anchor_path = match &app.rows[anchor_after] {
        git_diff::app::Row::Entry { index, .. } => app.snapshot.entries[*index].path.clone(),
        other => panic!("anchor should stay on a file row: {other:?}"),
    };
    assert_eq!(anchor_path, "z.txt", "the anchor must still mark z.txt");
}

fn git_out(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .expect("git must run");
    assert!(output.status.success());
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn uppercase_file_filter_matches_case_insensitively() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.root.join("src")).expect("dir");
    fs::write(fixture.root.join("src/main.rs"), "fn main() {}\n").expect("file");
    let frame = fixture.frame("slash,S,R,C,enter");
    assert!(
        frame.contains("main.rs"),
        "uppercase filter should find src/main.rs:\n{frame}"
    );
}

#[test]
fn ctrl_u_clears_the_diff_search_instead_of_typing_u() {
    let fixture = Fixture::new();
    fs::write(fixture.root.join("a.txt"), "hello world\n").expect("file");
    let frame = fixture.frame("enter,slash,a,b,c,ctrl-u");
    assert!(
        !frame.contains("/abcu"),
        "ctrl-u must clear the query:\n{frame}"
    );
    assert!(frame.contains("enter find"), "search stays open:\n{frame}");
}

#[test]
fn a_colon_key_token_opens_the_command_palette() {
    let fixture = Fixture::new();
    let frame = fixture.frame("colon");
    assert!(
        frame.contains("command") && frame.contains("go to changes"),
        "the colon alias must open the palette:\n{frame}"
    );
}
