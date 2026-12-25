//! Regression tests for the new diff copy actions used by the desktop shell.

use std::fs;
use std::path::Path;
use std::process::Command;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use git_diff::app::App;
use git_diff::cli::{Cli, ColorMode};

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

fn app_with_change() -> (tempfile::TempDir, App) {
    let temp = tempfile::tempdir().expect("temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    fs::write(root.join("a.txt"), "one\n").expect("file");
    git(&root, &["add", "a.txt"]);
    git(&root, &["commit", "-m", "initial"]);
    fs::write(root.join("a.txt"), "one\ntwo\n").expect("changed file");

    let cli = Cli {
        path: root.clone(),
        frame: true,
        keys: None,
        color: Some(ColorMode::Never),
        no_syntax: true,
        config: None,
        no_config: true,
        size: None,
        plain_diff: false,
    };
    let repo = git_diff::git::Repo::discover(&root).expect("repo");
    let mut app = App::new(repo, &cli).expect("app");
    app.select_first_entry();
    let _ = app.tick();
    if app.diff.is_none() {
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    }
    assert!(app.diff.is_some(), "the changed file should open a diff");
    (temp, app)
}

#[test]
fn plain_diff_text_is_an_accessible_unified_patch() {
    let (_temp, app) = app_with_change();
    let text = app.plain_diff_text().expect("plain diff text");
    assert!(text.starts_with("--- a/a.txt\n+++ b/a.txt\n"), "{text}");
    assert!(text.contains("@@ "), "{text}");
    assert!(text.contains("\n one\n"), "{text}");
    assert!(text.contains("\n+two\n"), "{text}");
}

#[test]
fn copy_diff_line_copies_the_cursor_line() {
    let (_temp, mut app) = app_with_change();
    let row = {
        let diff = app.diff.as_mut().expect("diff");
        let row = diff
            .model
            .rows
            .iter()
            .position(|row| row.side().is_some_and(|side| side.text.contains("two")))
            .expect("added line should be in the model");
        diff.row = row;
        row
    };
    assert!(row < app.diff.as_ref().expect("diff").model.len());
    app.copy_diff_line();
    assert_eq!(app.notice.as_deref(), Some("copied two"));
}

#[test]
fn copy_diff_patch_copies_unified_patch_text() {
    let (_temp, mut app) = app_with_change();
    app.copy_diff_patch();
    let notice = app.notice.as_deref().expect("copy result is a notice");
    assert!(notice.starts_with("copied @@ "), "hunk header: {notice}");
    assert!(notice.contains("\n one\n"), "context line: {notice:?}");
    assert!(notice.contains("\n+two\n"), "added line: {notice:?}");
}

#[test]
fn copy_diff_line_without_a_patch_explains_itself() {
    let temp = tempfile::tempdir().expect("temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    fs::write(root.join("a.txt"), "one\n").expect("file");
    git(&root, &["add", "a.txt"]);
    git(&root, &["commit", "-m", "initial"]);
    let cli = Cli {
        path: root.clone(),
        frame: true,
        keys: None,
        color: Some(ColorMode::Never),
        no_syntax: true,
        config: None,
        no_config: true,
        size: None,
        plain_diff: false,
    };
    let repo = git_diff::git::Repo::discover(&root).expect("repo");
    let mut app = App::new(repo, &cli).expect("app");
    app.copy_diff_line();
    assert_eq!(
        app.notice.as_deref(),
        Some("no patch line under the cursor")
    );
    app.copy_diff_patch();
    assert_eq!(app.notice.as_deref(), Some("no patch in the pane"));
}
