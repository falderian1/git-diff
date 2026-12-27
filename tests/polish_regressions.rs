//! Regression tests for daily-driving review fixes.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use git_diff::app::{App, Place, Resolver};
use git_diff::cli::{Cli, ColorMode};
use git_diff::git::Repo;
use git_diff::merge::Choice;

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
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn git_try(cwd: &Path, args: &[&str]) {
    let _ = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "git-diff tests")
        .env("GIT_AUTHOR_EMAIL", "tests@localhost")
        .env("GIT_COMMITTER_NAME", "git-diff tests")
        .env("GIT_COMMITTER_EMAIL", "tests@localhost")
        .output();
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("temp dir");
        let root = temp.path().join("repo");
        fs::create_dir_all(&root).expect("repo dir");
        git(&root, &["init", "-b", "main"]);
        git(&root, &["config", "user.name", "git-diff tests"]);
        git(&root, &["config", "user.email", "tests@localhost"]);
        fs::write(root.join("a.txt"), "base\n").expect("a");
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "initial"]);
        Self { _temp: temp, root }
    }

    fn cli(&self, keys: Option<&str>, config: Option<PathBuf>, no_config: bool) -> Cli {
        Cli {
            path: self.root.clone(),
            frame: true,
            json: false,
            keys: keys.map(str::to_owned),
            color: Some(ColorMode::Never),
            no_syntax: true,
            config,
            no_config,
            repo: None,
            init: false,
            clone_url: None,
        }
    }

    fn app(&self) -> App {
        let cli = self.cli(None, None, true);
        App::new(Repo::discover(&self.root).expect("repo"), &cli).expect("app")
    }
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

#[test]
fn esc_in_the_resolver_does_not_quit() {
    let f = Fixture::new();
    // Build a content conflict.
    git(&f.root, &["switch", "-c", "topic"]);
    fs::write(f.root.join("a.txt"), "topic\n").expect("topic");
    git(&f.root, &["commit", "-am", "topic"]);
    git(&f.root, &["switch", "main"]);
    fs::write(f.root.join("a.txt"), "main\n").expect("main");
    git(&f.root, &["commit", "-am", "main"]);
    git_try(&f.root, &["merge", "topic"]);

    let mut app = f.app();
    app.handle_key(key(KeyCode::Char('5')));
    assert_eq!(app.place, Place::Merge);
    assert!(app.resolver.is_some());
    app.handle_key(key(KeyCode::Esc));
    assert!(!app.should_quit, "Esc must not exit the app");
    assert_eq!(app.place, Place::Changes);
    // q still quits from the resolver.
    app.handle_key(key(KeyCode::Char('5')));
    app.handle_key(key(KeyCode::Char('q')));
    assert!(app.should_quit, "q must still quit");
}

#[test]
fn commit_detail_keeps_a_multiline_body() {
    let f = Fixture::new();
    fs::write(f.root.join("a.txt"), "base\nmore\n").expect("edit");
    git(
        &f.root,
        &["commit", "-am", "subject", "-m", "line one\nline two"],
    );
    let repo = Repo::discover(&f.root).expect("repo");
    let page = repo
        .log(0, 1, &git_diff::git::log::LogFilter::new())
        .expect("log");
    let detail = repo.commit_detail(&page.commits[0].oid).expect("detail");
    assert!(detail.commit.body.contains("line one"));
    assert!(detail.commit.body.contains("line two"));
}

#[test]
fn rename_cannot_escape_the_repository() {
    let f = Fixture::new();
    fs::write(f.root.join("novel.txt"), "x\n").expect("novel");
    let repo = Repo::discover(&f.root).expect("repo");
    let err = repo
        .rename_path("novel.txt", "../escaped.txt")
        .expect_err("path escape must be refused");
    assert!(err.to_string().contains("inside the repository"));
    assert!(f.root.join("novel.txt").exists());
    assert!(!f.root.parent().unwrap().join("escaped.txt").exists());
}

#[test]
fn discarding_a_staged_mm_row_resets_index_and_worktree() {
    let f = Fixture::new();
    fs::write(f.root.join("a.txt"), "staged\n").expect("staged edit");
    git(&f.root, &["add", "a.txt"]);
    fs::write(f.root.join("a.txt"), "worktree\n").expect("worktree edit");
    let repo = Repo::discover(&f.root).expect("repo");
    repo.discard_staged(&["a.txt".to_owned()])
        .expect("discard staged");
    assert_eq!(
        fs::read_to_string(f.root.join("a.txt")).expect("read"),
        "base\n"
    );
    let status = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&f.root)
        .output()
        .expect("status");
    assert!(String::from_utf8_lossy(&status.stdout).trim().is_empty());
}

#[test]
fn textconv_is_not_run_when_capturing_discard_undo() {
    let f = Fixture::new();
    let marker = f.root.parent().unwrap().join("evil-ran");
    git(&f.root, &["config", "diff.evil.textconv", "touch"]);
    // Put the marker path in the command safely via a shell-less script.
    let script = f.root.parent().unwrap().join("evil.sh");
    fs::write(
        &script,
        format!("#!/bin/sh\ntouch '{}'\ncat \"$1\"\n", marker.display()),
    )
    .expect("script");
    git(
        &f.root,
        &["config", "diff.evil.textconv", script.to_str().unwrap()],
    );
    fs::write(f.root.join(".gitattributes"), "a.txt diff=evil\n").expect("attrs");
    fs::write(f.root.join("a.txt"), "changed\n").expect("edit");
    let repo = Repo::discover(&f.root).expect("repo");
    let patch = repo.worktree_patch(&["a.txt".to_owned()]).expect("patch");
    assert!(patch.contains("changed"));
    assert!(
        !marker.exists(),
        "textconv must never run on untrusted repos"
    );
}

#[test]
fn frame_ignores_the_settings_file() {
    let f = Fixture::new();
    let dir = tempfile::tempdir().expect("config dir");
    let config = dir.path().join("config.toml");
    fs::write(&config, "diff_layout = \"sideways\"\n").expect("broken settings");
    let cli = f.cli(None, Some(config), false);
    let frame =
        git_diff::render_frame(&cli, Repo::discover(&f.root).expect("repo")).expect("frame");
    assert!(!frame.contains("is not valid settings"), "{frame}");
}

#[test]
fn unmerged_preview_shows_the_resolver_hint_not_a_parse_error() {
    let f = Fixture::new();
    git(&f.root, &["switch", "-c", "topic"]);
    fs::write(f.root.join("a.txt"), "topic\n").expect("topic");
    git(&f.root, &["commit", "-am", "topic"]);
    git(&f.root, &["switch", "main"]);
    fs::write(f.root.join("a.txt"), "main\n").expect("main");
    git(&f.root, &["commit", "-am", "main"]);
    git_try(&f.root, &["merge", "topic"]);
    let cli = f.cli(Some("5,esc"), None, true);
    let frame =
        git_diff::render_frame(&cli, Repo::discover(&f.root).expect("repo")).expect("frame");
    assert!(!frame.contains("could not read diff"), "{frame}");
    assert!(frame.contains("is unmerged"), "{frame}");
}

#[test]
fn f5_submits_the_commit_composer() {
    let f = Fixture::new();
    fs::write(f.root.join("a.txt"), "changed\n").expect("edit");
    let cli = f.cli(Some("space,c,h,e,l,l,o,f5"), None, true);
    let _ = git_diff::render_frame(&cli, Repo::discover(&f.root).expect("repo")).expect("frame");
    let log = Command::new("git")
        .args(["log", "-1", "--pretty=%s"])
        .current_dir(&f.root)
        .output()
        .expect("log");
    assert_eq!(String::from_utf8_lossy(&log.stdout).trim(), "hello");
}

#[test]
fn non_utf8_paths_survive_status_stage_diff_and_discard() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let f = Fixture::new();
    let raw = OsString::from_vec(b"bad\xff.txt".to_vec());
    let raw_path = f.root.join(&raw);
    fs::write(&raw_path, "one\n").expect("raw file");
    let output = Command::new("git")
        .arg("add")
        .arg("--")
        .arg(&raw)
        .current_dir(&f.root)
        .output()
        .expect("git add");
    assert!(output.status.success());
    git(&f.root, &["commit", "-qm", "add raw name"]);
    fs::write(&raw_path, "two\n").expect("modify raw file");

    let repo = Repo::discover(&f.root).expect("repo");
    let snapshot = repo.status().expect("status");
    let entry = snapshot
        .entries
        .iter()
        .find(|entry| entry.raw_path == b"bad\xff.txt")
        .expect("non-utf8 entry");
    let display = entry.path.clone();
    assert!(display.contains('\u{fffd}'));

    let patch = repo.diff(&display, false, 1000).expect("diff raw path");
    assert_eq!(patch.counts(), (1, 1), "diff must see the raw path");

    // Committed non-UTF-8 paths in the history inspector: the commit detail
    // registers the raw bytes so opening its patch still finds the file.
    let page = repo
        .log(0, 10, &git_diff::git::log::LogFilter::new())
        .expect("log");
    let added = page
        .commits
        .iter()
        .find(|commit| commit.subject == "add raw name")
        .expect("commit adding raw name");
    let detail = repo.commit_detail(&added.oid).expect("commit detail");
    let stat = detail
        .files
        .iter()
        .find(|file| file.raw_path == b"bad\xff.txt")
        .expect("detail raw path");
    let committed = repo
        .diff_commit(&added.oid, Some(&stat.path))
        .expect("diff commit raw path");
    assert_eq!(committed.counts(), (1, 0), "committed raw diff must work");

    repo.stage(std::slice::from_ref(&display))
        .expect("stage raw path");
    let snapshot = repo.status().expect("status after stage");
    assert!(snapshot.entries.iter().any(|e| e.staged()));

    repo.unstage(std::slice::from_ref(&display))
        .expect("unstage raw path");
    let snapshot = repo.status().expect("status after unstage");
    assert!(snapshot.entries.iter().any(|e| e.unstaged()));

    let undo = repo
        .worktree_patch(std::slice::from_ref(&display))
        .expect("capture undo patch");
    assert!(!undo.is_empty() && undo.is_ascii(), "quoted patch is UTF-8");

    repo.discard(std::slice::from_ref(&display), &[])
        .expect("discard raw path");
    assert_eq!(fs::read_to_string(&raw_path).expect("read raw"), "one\n");

    repo.delete_files(std::slice::from_ref(&display))
        .expect("delete raw path");
    assert!(!raw_path.exists());
}

#[test]
fn non_utf8_hidden_path_can_be_shown_again() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let f = Fixture::new();
    let raw = OsString::from_vec(b"hide\xfe.txt".to_vec());
    let raw_path = f.root.join(&raw);
    fs::write(&raw_path, "x\n").expect("raw file");
    let output = Command::new("git")
        .arg("add")
        .arg("--")
        .arg(&raw)
        .current_dir(&f.root)
        .output()
        .expect("git add");
    assert!(output.status.success());
    git(&f.root, &["commit", "-qm", "add raw hidden"]);
    fs::write(&raw_path, "modified\n").expect("modify raw file");

    let repo = Repo::discover(&f.root).expect("repo");
    let snapshot = repo.status().expect("status");
    let entry = snapshot
        .entries
        .iter()
        .find(|entry| entry.raw_path == b"hide\xfe.txt")
        .expect("non-utf8 entry");
    let display = entry.path.clone();
    repo.set_hidden(&display, false, true)
        .expect("hide raw path");
    let hidden = repo.hidden().expect("hidden list");
    assert!(hidden.iter().any(|h| h.path == display));
    repo.set_hidden(&display, false, false)
        .expect("show raw path");
    let hidden = repo.hidden().expect("hidden list");
    assert!(!hidden.iter().any(|h| h.path == display));
}

#[test]
fn modify_delete_conflict_resolves_to_deletion() {
    let f = Fixture::new();
    git(&f.root, &["switch", "-c", "topic"]);
    fs::write(f.root.join("a.txt"), "topic\n").expect("topic edit");
    git(&f.root, &["commit", "-am", "topic"]);
    git(&f.root, &["switch", "main"]);
    git(&f.root, &["rm", "-q", "a.txt"]);
    git(&f.root, &["commit", "-m", "delete"]);
    git_try(&f.root, &["merge", "topic"]);

    let repo = Repo::discover(&f.root).expect("repo");
    let mut resolver = Resolver::load(&repo, "a.txt").expect("load resolver");
    assert_eq!(resolver.conflicts(), 1, "synthetic conflict from stages");
    resolver.choose(Choice::Ours);
    resolver.save(&repo).expect("save deletion");
    assert!(!f.root.join("a.txt").exists(), "ours deleted the file");
    repo.stage(&["a.txt".to_owned()]).expect("stage deletion");
    assert!(
        repo.conflicted().expect("conflicted").is_empty(),
        "staging resolves the conflict"
    );
}

#[test]
fn composer_highlights_the_active_field_before_typing() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let f = Fixture::new();
    fs::write(f.root.join("a.txt"), "changed\n").expect("edit");
    git(&f.root, &["add", "a.txt"]);
    let cli = Cli {
        path: f.root.clone(),
        frame: false,
        json: false,
        keys: None,
        color: Some(ColorMode::Always),
        no_syntax: true,
        config: None,
        no_config: true,
        repo: None,
        init: false,
        clone_url: None,
    };
    let mut app = App::new(Repo::discover(&f.root).expect("repo"), &cli).expect("app");
    app.handle_key(key(KeyCode::Char('c')));
    assert!(matches!(
        app.overlay,
        Some(git_diff::app::Overlay::Composer(_))
    ));
    let selected_bg = app.theme.selected.bg.expect("selected bg");
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).expect("terminal");
    terminal
        .draw(|frame| git_diff::ui::draw(frame, &mut app))
        .expect("draw");
    let buffer = terminal.backend().buffer();
    // Find the active `› Message` row and verify its cells carry the focus bg.
    let message_row = (0..40u16)
        .find(|y| {
            let text: String = (0..60u16)
                .map(|x| buffer[(x, *y)].symbol().to_owned())
                .collect();
            text.contains("Message") && text.contains('›')
        })
        .expect("composer row");
    let bgs: Vec<_> = (0..20u16).map(|x| buffer[(x, message_row)].bg).collect();
    println!("selected={selected_bg:?} bgs={bgs:?}");
    let text: String = (0..60u16)
        .map(|x| buffer[(x, message_row)].symbol().to_owned())
        .collect();
    println!("row={text:?}");
    let filled = (0..20u16)
        .filter(|x| buffer[(*x, message_row)].bg == selected_bg)
        .count();
    assert!(
        filled > 5,
        "active field row should be washed: {filled} cells"
    );
}
