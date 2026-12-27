//! Stash tests: taking changes aside, reading the stack back, and putting the
//! work back with its index state intact.
//!
//! Every test builds a real repository under `tempfile::tempdir()` and drives
//! the real `git` binary. The fixture scripts ignore the host's git config (as
//! `tests/writes.rs` does) so a global `commit.gpgsign`, `core.autocrlf` or
//! `init.defaultBranch` cannot change the result; stash itself is created by
//! `Repo`, so the identity it needs lives in the repository's own config.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use git_diff::diff::unified::parse;
use git_diff::git::Repo;
use git_diff::git::stash::Scope;

struct Fixture {
    // Held so the temporary directory outlives the repository inside it.
    _temp: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("could not create temp dir");
        let root = temp.path().join("repo");
        fs::create_dir_all(&root).expect("could not create repo dir");
        git(&root, &["init", "-b", "main"]);
        // `Repo`'s git calls run through its own environment, which inherits
        // none of the shell's identity settings: the repository carries them.
        git(&root, &["config", "user.name", "git-diff tests"]);
        git(&root, &["config", "user.email", "tests@localhost"]);
        // A host-level default would make every stash commit fail to sign.
        git(&root, &["config", "commit.gpgsign", "false"]);
        // A stash commit's timestamp is only meaningful with a fixed clock.
        git(&root, &["config", "core.autocrlf", "false"]);

        let fixture = Self { _temp: temp, root };
        fixture.write("file.txt", "one\ntwo\nthree\n");
        fixture.git(&["add", "file.txt"]);
        fixture.git(&["commit", "-m", "initial"]);
        fixture
    }

    fn repo(&self) -> Repo {
        Repo::discover(&self.root).expect("fixture should be a repository")
    }

    fn write(&self, relative: &str, contents: &str) {
        write(&self.root, relative, contents);
    }

    fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.root.join(relative)).expect("could not read file")
    }

    fn exists(&self, relative: &str) -> bool {
        self.root.join(relative).exists()
    }

    /// Run git in the fixture and return stdout (panics on failure).
    fn git(&self, args: &[&str]) -> String {
        git(&self.root, args)
    }

    /// `git status --porcelain=v1`, newline-separated, for index/worktree
    /// column assertions.
    fn status(&self) -> String {
        self.git(&["status", "--porcelain=v1"])
    }
}

fn git(cwd: &Path, args: &[&str]) -> String {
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
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("could not create parent dir");
    }
    fs::write(path, contents).expect("could not write file");
}

#[test]
fn push_lists_one_entry_on_the_current_branch() {
    let fixture = Fixture::new();
    fixture.write("file.txt", "one\nTWO\nthree\n");
    let repo = fixture.repo();

    let report = repo
        .stash_push(Scope::Tracked, None)
        .expect("push should stash the tracked change");
    assert!(
        report.contains("Saved working directory"),
        "unexpected report: {report:?}"
    );

    let entries = repo.stash_list().expect("list should succeed");
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.reference, "stash@{0}");
    assert_eq!(entry.index, 0);
    assert_eq!(entry.oid.len(), 40, "full oid, not abbreviated");
    assert_eq!(entry.branch.as_deref(), Some("main"));
    assert!(
        entry.subject.starts_with("WIP on main:"),
        "subject: {:?}",
        entry.subject
    );
    assert!(entry.time.is_some(), "unix date should parse");
    assert_eq!(entry.stats, None, "list() must not ask for stats");

    // The change left the working tree and went into the stash.
    assert_eq!(fixture.read("file.txt"), "one\ntwo\nthree\n");
    assert_eq!(fixture.status(), "");
}

#[test]
fn push_with_message_records_it_and_keeps_the_branch() {
    let fixture = Fixture::new();
    fixture.write("file.txt", "one\nTWO\nthree\n");
    let repo = fixture.repo();

    repo.stash_push(Scope::Tracked, Some("wip: login form"))
        .expect("push with a message");

    let entries = repo.stash_list().expect("list should succeed");
    assert_eq!(entries.len(), 1);
    assert!(
        entries[0].subject.contains("wip: login form"),
        "subject: {:?}",
        entries[0].subject
    );
    // `-m` switches git's wording from `WIP on main: <oid> …` to
    // `On main: <message>`; the branch is parsed out of either.
    assert!(
        entries[0].subject.starts_with("On main:"),
        "subject: {:?}",
        entries[0].subject
    );
    assert_eq!(entries[0].branch.as_deref(), Some("main"));
}

#[test]
fn staged_scope_takes_only_the_index_and_leaves_the_worktree() {
    let fixture = Fixture::new();
    fixture.write("file.txt", "one\nTWO\nthree\n");
    fixture.git(&["add", "file.txt"]);
    // A second edit on top of the staged one: this part is unstaged.
    fixture.write("file.txt", "one\nTWO\nthree\nfour\n");
    let repo = fixture.repo();

    assert_eq!(Scope::Staged.label(), "staged");
    repo.stash_push(Scope::Staged, None)
        .expect("push should stash the staged change");

    let entries = repo.stash_list().expect("list should succeed");
    assert_eq!(entries.len(), 1);

    // The unstaged line survived, the staged one did not.
    assert_eq!(fixture.read("file.txt"), "one\ntwo\nthree\nfour\n");
    assert_eq!(
        fixture.status(),
        " M file.txt\n",
        "only the unstaged change should remain"
    );
}

#[test]
fn untracked_scope_takes_a_new_file_and_plain_tracked_refuses_it() {
    let fixture = Fixture::new();
    fixture.write("fresh.txt", "brand new\n");
    let repo = fixture.repo();

    assert_eq!(Scope::Tracked.label(), "tracked");
    let err = repo
        .stash_push(Scope::Tracked, None)
        .expect_err("an untracked file is not a default stash");
    assert!(
        err.to_string().contains("nothing to stash"),
        "unexpected error: {err}"
    );

    assert_eq!(Scope::Untracked.label(), "untracked too");
    repo.stash_push(Scope::Untracked, None)
        .expect("--include-untracked should take the new file");
    assert!(!fixture.exists("fresh.txt"), "the file should be gone");

    // The untracked file lives in the stash's third parent, which plain
    // `git stash show -p` does not diff. `stash_diff` passes
    // `--include-untracked` so the peek view shows what the stash really holds.
    let patch = repo.stash_diff("stash@{0}").expect("diff should succeed");
    assert!(
        patch.contains("fresh.txt"),
        "the peek should show the untracked file the stash holds: {patch:?}"
    );
}

#[test]
fn nothing_to_stash_is_an_error_for_every_scope() {
    let fixture = Fixture::new();
    let repo = fixture.repo();

    for scope in [Scope::Staged, Scope::Tracked, Scope::Untracked] {
        let err = repo
            .stash_push(scope, None)
            .expect_err("a clean tree has nothing to stash");
        assert!(
            err.to_string().contains("nothing to stash"),
            "{scope:?}: unexpected error: {err}"
        );
    }
    assert!(repo.stash_list().expect("list should succeed").is_empty());
}

#[test]
fn apply_keeps_the_entry_and_pop_removes_it() {
    let fixture = Fixture::new();
    fixture.write("file.txt", "one\nTWO\nthree\n");
    let repo = fixture.repo();
    repo.stash_push(Scope::Tracked, None).expect("push");

    let report = repo.stash_apply(None).expect("apply the newest stash");
    assert!(!report.is_empty(), "apply should report something");
    assert_eq!(repo.stash_list().expect("list").len(), 1, "apply keeps it");
    assert_eq!(fixture.read("file.txt"), "one\nTWO\nthree\n");

    // Back to a clean tree before popping the same entry again.
    fixture.git(&["checkout", "--", "file.txt"]);
    fixture.git(&["reset", "--hard", "HEAD"]);
    assert_eq!(fixture.status(), "");

    repo.stash_pop(None).expect("pop the newest stash");
    assert!(repo.stash_list().expect("list").is_empty(), "pop drops it");
    assert_eq!(fixture.read("file.txt"), "one\nTWO\nthree\n");
    // The change was never staged, so `--index` has nothing staged to
    // reinstate: the stash's index was identical to HEAD.
    assert_eq!(fixture.status(), " M file.txt\n");
}

#[test]
fn apply_restores_the_index_state() {
    let fixture = Fixture::new();
    fixture.write("file.txt", "one\nTWO\nthree\n");
    fixture.git(&["add", "file.txt"]);
    let repo = fixture.repo();
    repo.stash_push(Scope::Tracked, None).expect("push");
    assert_eq!(fixture.status(), "");

    repo.stash_apply(Some("stash@{0}")).expect("apply --index");

    // `--index` is what turns this back into a staged change: a plain
    // `git stash apply` would leave ` M`.
    let status = fixture.status();
    assert_eq!(
        status, "M  file.txt\n",
        "expected a staged change: {status:?}"
    );
}

#[test]
fn a_second_stash_is_listed_first() {
    let fixture = Fixture::new();
    let repo = fixture.repo();

    fixture.write("file.txt", "one\nTWO\nthree\n");
    repo.stash_push(Scope::Tracked, Some("first"))
        .expect("first push");
    fixture.write("file.txt", "one\nTHREE\nthree\n");
    repo.stash_push(Scope::Tracked, Some("second"))
        .expect("second push");

    let entries = repo.stash_list().expect("list should succeed");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].reference, "stash@{0}");
    assert_eq!(entries[0].index, 0);
    assert!(
        entries[0].subject.contains("second"),
        "{:?}",
        entries[0].subject
    );
    assert_eq!(entries[1].reference, "stash@{1}");
    assert_eq!(entries[1].index, 1);
    assert!(
        entries[1].subject.contains("first"),
        "{:?}",
        entries[1].subject
    );
    assert_ne!(entries[0].oid, entries[1].oid);
}

#[test]
fn drop_removes_the_entry_and_a_missing_one_is_a_clear_error() {
    let fixture = Fixture::new();
    fixture.write("file.txt", "one\nTWO\nthree\n");
    let repo = fixture.repo();
    repo.stash_push(Scope::Tracked, None).expect("push");

    let report = repo.stash_drop("stash@{0}").expect("drop the entry");
    assert!(
        report.contains("Dropped"),
        "drop reports on stderr: {report:?}"
    );
    assert!(repo.stash_list().expect("list").is_empty());
    // Dropping never touches the working tree.
    assert_eq!(fixture.read("file.txt"), "one\ntwo\nthree\n");

    let err = repo.stash_drop("stash@{0}").expect_err("the entry is gone");
    assert!(
        err.to_string().contains("there is no stash@{0}"),
        "unexpected error: {err}"
    );
}

#[test]
fn references_that_are_not_stash_entries_are_rejected() {
    let fixture = Fixture::new();
    fixture.write("file.txt", "one\nTWO\nthree\n");
    let repo = fixture.repo();
    repo.stash_push(Scope::Tracked, None).expect("push");

    for bad in [
        "HEAD",
        "stash@{0}^2",
        "stash@{x}",
        "stash@{0}..stash@{1}",
        "--all",
    ] {
        for err in [
            repo.stash_apply(Some(bad)).expect_err("bad apply ref"),
            repo.stash_pop(Some(bad)).expect_err("bad pop ref"),
            repo.stash_diff(bad).expect_err("bad diff ref"),
            repo.stash_stats(bad).expect_err("bad stats ref"),
            repo.stash_files(bad).expect_err("bad files ref"),
            repo.stash_drop(bad).expect_err("bad drop ref"),
        ] {
            assert!(
                err.to_string().contains("not a stash reference"),
                "{bad:?}: unexpected error: {err}"
            );
        }
    }
}

#[test]
fn diff_is_a_patch_the_unified_parser_accepts() {
    let fixture = Fixture::new();
    fixture.write("file.txt", "one\nTWO\nthree\nfour\n");
    fixture.git(&["add", "file.txt"]);
    fixture.write("file.txt", "one\nTWO\nthree\nfour\nfive\n");
    let repo = fixture.repo();
    repo.stash_push(Scope::Tracked, None).expect("push");

    let patch = repo.stash_diff("stash@{0}").expect("diff should succeed");
    assert!(patch.contains("diff --git"), "not a patch: {patch:?}");

    let files = parse(&patch).expect("the stash patch must parse");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].display_path(), "file.txt");
    assert_eq!(files[0].hunks.len(), 1, "one contiguous hunk");
    let hunk = &files[0].hunks[0];
    assert_eq!(hunk.old_start, 1);
    assert!(
        hunk.lines
            .iter()
            .any(|line| line.text.as_ref() == "TWO" && line.new_no.is_some()),
        "TWO should come back as an added line"
    );
    assert!(
        hunk.lines
            .iter()
            .any(|line| line.text.as_ref() == "five" && line.new_no.is_some()),
        "five should come back as an added line"
    );
}

#[test]
fn stats_match_the_changes_in_the_stash() {
    // one -> one/TWO/three/four/five: three added lines, one removed line.
    let fixture = Fixture::new();
    fixture.write("file.txt", "one\nTWO\nthree\nfour\nfive\n");
    let repo = fixture.repo();
    repo.stash_push(Scope::Tracked, None).expect("push");

    let stats = repo.stash_stats("stash@{0}").expect("stats should succeed");
    assert_eq!(stats, (1, 3, 1));
}

#[test]
fn files_report_the_new_path_of_a_rename() {
    let fixture = Fixture::new();
    fixture.git(&["mv", "file.txt", "renamed.txt"]);
    let repo = fixture.repo();
    repo.stash_push(Scope::Staged, None)
        .expect("push the rename");

    let files = repo.stash_files("stash@{0}").expect("files should succeed");
    assert_eq!(
        files.len(),
        1,
        "rename detection should yield one entry: {files:?}"
    );
    let (path, insertions, deletions, binary) = &files[0];
    assert_eq!(path, "renamed.txt", "the new path is reported");
    assert_eq!((*insertions, *deletions), (0, 0), "a rename moves no lines");
    assert!(!binary);
}

#[test]
fn files_report_binary_entries_as_dashes() {
    let fixture = Fixture::new();
    write(&fixture.root, "blob.bin", "\0\0\0binary");
    fixture.git(&["add", "blob.bin"]);
    let repo = fixture.repo();
    // This checks numstat parsing for a binary entry; `git stash push --staged`
    // rejects binary patches on older git (2.39), so use the normal stash.
    repo.stash_push(Scope::Tracked, None)
        .expect("push the binary");

    let files = repo.stash_files("stash@{0}").expect("files should succeed");
    assert_eq!(files.len(), 1, "one binary file: {files:?}");
    let (path, insertions, deletions, binary) = &files[0];
    assert_eq!(path, "blob.bin");
    assert_eq!((*insertions, *deletions), (0, 0));
    assert!(*binary, "a binary file must be flagged");
}

#[test]
fn a_conflicting_pop_keeps_the_stash_and_names_the_conflicts() {
    let fixture = Fixture::new();
    let repo = fixture.repo();

    // A staged change, stashed away, then a conflicting commit on top.
    fixture.write("file.txt", "stashed side\n");
    fixture.git(&["add", "file.txt"]);
    repo.stash_push(Scope::Tracked, None).expect("push");
    fixture.write("file.txt", "committed side\n");
    fixture.git(&["commit", "-am", "conflicting"]);

    let err = repo
        .stash_pop(None)
        .expect_err("the two sides touch the same line");
    let message = err.to_string();
    assert!(message.contains("was kept"), "unexpected error: {message}");
    // `--index` aborts the whole apply instead of stopping on conflict markers,
    // so no file is unmerged and the worktree is exactly as it was.
    assert!(
        message.contains("no file is unmerged"),
        "unexpected error: {message}"
    );
    assert_eq!(
        fixture.status(),
        "",
        "a refused apply must not touch the worktree"
    );
    assert_eq!(fixture.read("file.txt"), "committed side\n");
    assert_eq!(
        repo.stash_list().expect("list").len(),
        1,
        "a failed pop must not drop the entry"
    );
}
