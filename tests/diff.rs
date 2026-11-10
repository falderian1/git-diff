//! `git diff` acquisition: the side, the context, and the quoting rules.
//!
//! These run the real git binary against a real temporary repository, because
//! the whole point of `Repo::diff` is that git — not our code — decides what a
//! patch looks like.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use git_diff::git::Repo;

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
        .unwrap_or_else(|err| panic!("could not spawn git: {err}"));
    assert!(
        output.status.success(),
        "`git {}` failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn write(root: &Path, relative: &str, contents: &[u8]) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("could not create directory");
    }
    fs::write(path, contents).expect("could not write fixture file");
}

fn repo() -> Fixture {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("could not create repo dir");
    git(&root, &["init", "-b", "main"]);
    write(
        &root,
        "file.txt",
        b"one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\n",
    );
    git(&root, &["add", "file.txt"]);
    git(&root, &["commit", "-m", "initial"]);
    Fixture { _temp: temp, root }
}

fn open(root: &Path) -> Repo {
    Repo::discover(root).expect("fixture should be a repository")
}

#[test]
fn unstaged_diff_shows_the_worktree_side() {
    let fixture = repo();
    write(
        &fixture.root,
        "file.txt",
        b"one\nTWO\nthree\nfour\nfive\nsix\nseven\neight\n",
    );

    let patch = open(&fixture.root)
        .diff("file.txt", false, 3)
        .expect("diff should work");
    let text: String = patch
        .hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .map(|line| line.text.clone())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("TWO"), "missing new content:\n{text}");
    assert!(!text.contains("-two"), "unexpected removal:\n{text}");
}

#[test]
fn staged_diff_shows_the_index_side() {
    let fixture = repo();
    write(
        &fixture.root,
        "file.txt",
        b"one\nTWO\nthree\nfour\nfive\nsix\nseven\neight\n",
    );
    git(&fixture.root, &["add", "file.txt"]);

    let staged = open(&fixture.root)
        .diff("file.txt", true, 3)
        .expect("diff should work");
    assert_eq!(staged.old_path.as_deref(), Some("file.txt"));
    assert_eq!(staged.display_path(), "file.txt");
    assert_eq!(
        staged.change,
        Some(git_diff::diff::Change::Modified),
        "a modification keeps the file"
    );
}

#[test]
fn aligned_context_brings_the_whole_file() {
    let fixture = repo();
    write(
        &fixture.root,
        "file.txt",
        b"one\nTWO\nthree\nfour\nfive\nsix\nseven\neight\n",
    );
    let repo = open(&fixture.root);

    let narrow = repo.diff("file.txt", false, 3).expect("diff should work");
    let wide = repo
        .diff("file.txt", false, 100_000)
        .expect("diff should work");

    // One line of context above the change, three below: git stops at the file
    // boundary instead of padding.
    assert_eq!(narrow.line_count(), 6, "3 lines of context each side");
    // Seven unchanged lines plus the removed and the added one.
    assert_eq!(wide.line_count(), 9, "the whole file, once");
    assert!(
        wide.hunks[0]
            .lines
            .iter()
            .any(|line| &*line.text == "eight"),
        "aligned view must include the tail of the file"
    );
}

#[test]
fn paths_are_not_c_quoted() {
    let fixture = repo();
    let name = "spaced name ü.txt";
    write(&fixture.root, name, b"a\n");
    git(&fixture.root, &["add", name]);
    git(&fixture.root, &["commit", "-m", "add"]);

    write(&fixture.root, name, b"b\n");
    let patch = open(&fixture.root)
        .diff(name, false, 3)
        .expect("diff should work");
    assert_eq!(
        patch.old_path.as_deref(),
        Some(name),
        "git should not escape the path"
    );
}

#[test]
fn binary_files_are_reported_as_such() {
    let fixture = repo();
    write(&fixture.root, "blob.bin", b"\x00\x01\x02");
    git(&fixture.root, &["add", "blob.bin"]);
    git(&fixture.root, &["commit", "-m", "add binary"]);

    write(&fixture.root, "blob.bin", b"\x00\x01\x03");
    let patch = open(&fixture.root)
        .diff("blob.bin", false, 3)
        .expect("diff should work");
    assert!(patch.binary, "binary change must be flagged: {patch:?}");
}

#[test]
fn an_unchanged_path_yields_an_empty_patch() {
    let fixture = repo();
    let patch = open(&fixture.root)
        .diff("file.txt", false, 3)
        .expect("diff should work");
    assert!(patch.hunks.is_empty());
    assert!(!patch.binary);
}
