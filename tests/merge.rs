//! Conflict-resolution tests: reading the three stages, writing a resolution,
//! and continuing/aborting/quitting the operation that stopped.
//!
//! Every test builds a real repository under `tempfile::tempdir()` and lets the
//! real `git` binary create the conflict, because the thing under test is git's
//! own state machine (`MERGE_HEAD`, unmerged index entries, the rebase
//! directories). The helper commands ignore the host's git config; the methods
//! on `Repo` cannot be handed a per-call environment, so anything that would
//! change a commit's shape (signing, line endings, conflict style) is pinned in
//! the repository's own config instead.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use git_diff::git::Repo;
use git_diff::git::repo::Operation;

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
        // `Repo` runs git through its own environment (no identity or config
        // flags are inherited from the shell), so the fixture carries them.
        git(&root, &["config", "user.name", "git-diff tests"]);
        git(&root, &["config", "user.email", "tests@localhost"]);
        git(&root, &["config", "commit.gpgsign", "false"]);
        git(&root, &["config", "core.autocrlf", "false"]);
        git(&root, &["config", "merge.conflictStyle", "merge"]);
        git(&root, &["config", "rebase.autoStash", "false"]);
        Self { _temp: temp, root }
    }

    /// `base` on `main`, then the same files with the "theirs" text on `side`,
    /// then the "ours" text on `main`. Both branches are left divergent and
    /// `main` is checked out, ready for the test to start its operation.
    fn diverged(files: &[(&str, &str, &str, &str)]) -> Self {
        let fixture = Self::new();
        for (path, base, _, _) in files {
            fixture.write(path, base);
        }
        fixture.git(&["add", "-A"]);
        fixture.git(&["commit", "-m", "base"]);

        fixture.git(&["checkout", "-b", "side"]);
        for (path, _, _, theirs) in files {
            fixture.write(path, theirs);
        }
        fixture.git(&["add", "-A"]);
        fixture.git(&["commit", "-m", "theirs"]);

        fixture.git(&["checkout", "main"]);
        for (path, _, ours, _) in files {
            fixture.write(path, ours);
        }
        fixture.git(&["add", "-A"]);
        fixture.git(&["commit", "-m", "ours"]);
        fixture
    }

    /// [`Self::diverged`] for one file, then `git merge side` and assert that it
    /// stopped on a conflict.
    fn merge_conflict(path: &str, base: &str, ours: &str, theirs: &str) -> Self {
        let fixture = Self::diverged(&[(path, base, ours, theirs)]);
        fixture.failed(&["merge", "side"]);
        fixture
    }

    /// [`Self::diverged`] for one file, then `git rebase side` and assert that it
    /// stopped on a conflict.
    fn rebase_conflict(path: &str, base: &str, ours: &str, theirs: &str) -> Self {
        let fixture = Self::diverged(&[(path, base, ours, theirs)]);
        fixture.failed(&["rebase", "side"]);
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

    fn read_bytes(&self, relative: &str) -> Vec<u8> {
        fs::read(self.root.join(relative)).expect("could not read file")
    }

    /// Run git in the fixture and return stdout (panics on failure).
    fn git(&self, args: &[&str]) -> String {
        git(&self.root, args)
    }

    /// Run git that is expected to fail, and return its output.
    fn failed(&self, args: &[&str]) -> Output {
        let output = git_output(&self.root, args);
        assert!(
            !output.status.success(),
            "`git {}` should have stopped on a conflict",
            args.join(" ")
        );
        output
    }

    fn oid(&self, rev: &str) -> String {
        self.git(&["rev-parse", rev]).trim().to_owned()
    }

    fn operation(&self, repo: &Repo) -> Option<Operation> {
        repo.operation()
    }
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let output = git_output(cwd, args);
    assert!(
        output.status.success(),
        "`git {}` failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn git_output(cwd: &Path, args: &[&str]) -> Output {
    Command::new("git")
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
        .unwrap_or_else(|err| panic!("could not spawn git: {err}"))
}

fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("could not create directory");
    }
    fs::write(path, contents).expect("could not write file");
}

#[test]
fn a_content_conflict_lists_sorted_paths_and_all_three_stages() {
    let fixture = Fixture::diverged(&[
        ("zeta.txt", "base zeta\n", "ours zeta\n", "theirs zeta\n"),
        (
            "alpha.txt",
            "base alpha\n",
            "ours alpha\n",
            "theirs alpha\n",
        ),
    ]);
    fixture.failed(&["merge", "side"]);

    let repo = fixture.repo();
    assert_eq!(
        repo.conflicted().expect("conflict list"),
        vec!["alpha.txt".to_owned(), "zeta.txt".to_owned()],
        "paths must come back sorted"
    );

    // The three sides are distinct text, so a stage read cannot accidentally be
    // another stage's content.
    assert_eq!(
        repo.stage_content("alpha.txt", 1).expect("base stage"),
        Some("base alpha\n".to_owned())
    );
    assert_eq!(
        repo.stage_content("alpha.txt", 2).expect("ours stage"),
        Some("ours alpha\n".to_owned())
    );
    assert_eq!(
        repo.stage_content("alpha.txt", 3).expect("theirs stage"),
        Some("theirs alpha\n".to_owned())
    );

    // Stage 1 is the common ancestor, not either branch's version.
    let ancestor = fixture.git(&["show", "main~1:alpha.txt"]);
    assert_eq!(ancestor, "base alpha\n");
    assert_eq!(
        repo.stage_content("alpha.txt", 1).expect("base stage"),
        Some(ancestor)
    );

    // A path outside the conflict has no stages at all.
    assert_eq!(
        repo.stage_content("absent.txt", 1).expect("absent path"),
        None
    );
}

#[test]
fn only_the_conflict_stages_one_to_three_are_accepted() {
    let fixture = Fixture::merge_conflict("work.txt", "base\n", "ours\n", "theirs\n");
    let repo = fixture.repo();

    for stage in [0, 4, 255] {
        let err = repo
            .stage_content("work.txt", stage)
            .expect_err("a stage outside 1..=3 must be refused");
        assert!(
            err.to_string().contains("stage"),
            "the error should name the stage rule: {err}"
        );
    }
}

#[test]
fn a_modify_delete_conflict_has_no_blob_on_the_deleted_side() {
    // The other branch deleted the file: `:3:` does not exist.
    let fixture = Fixture::new();
    fixture.write("gone.txt", "base\n");
    fixture.git(&["add", "gone.txt"]);
    fixture.git(&["commit", "-m", "base"]);
    fixture.git(&["checkout", "-b", "side"]);
    fixture.git(&["rm", "-q", "gone.txt"]);
    fixture.git(&["commit", "-m", "delete"]);
    fixture.git(&["checkout", "main"]);
    fixture.write("gone.txt", "ours\n");
    fixture.git(&["add", "gone.txt"]);
    fixture.git(&["commit", "-m", "modify"]);
    fixture.failed(&["merge", "side"]);

    let repo = fixture.repo();
    assert_eq!(
        repo.stage_content("gone.txt", 1).expect("base stage"),
        Some("base\n".to_owned())
    );
    assert_eq!(
        repo.stage_content("gone.txt", 2).expect("ours stage"),
        Some("ours\n".to_owned()),
        "the version left in the tree is still stage 2"
    );
    assert_eq!(
        repo.stage_content("gone.txt", 3).expect("theirs stage"),
        None,
        "a deleted side has no blob"
    );

    // Mirror image: our branch deleted it, so `:2:` is the missing side.
    let fixture = Fixture::new();
    fixture.write("gone.txt", "base\n");
    fixture.git(&["add", "gone.txt"]);
    fixture.git(&["commit", "-m", "base"]);
    fixture.git(&["checkout", "-b", "side"]);
    fixture.write("gone.txt", "theirs\n");
    fixture.git(&["add", "gone.txt"]);
    fixture.git(&["commit", "-m", "modify"]);
    fixture.git(&["checkout", "main"]);
    fixture.git(&["rm", "-q", "gone.txt"]);
    fixture.git(&["commit", "-m", "delete"]);
    fixture.failed(&["merge", "side"]);

    let repo = fixture.repo();
    assert_eq!(
        repo.stage_content("gone.txt", 1).expect("base stage"),
        Some("base\n".to_owned())
    );
    assert_eq!(
        repo.stage_content("gone.txt", 2).expect("ours stage"),
        None,
        "the side that deleted the file has no blob"
    );
    assert_eq!(
        repo.stage_content("gone.txt", 3).expect("theirs stage"),
        Some("theirs\n".to_owned())
    );
}

#[test]
fn conflict_markers_disappear_once_the_file_is_resolved_and_staged() {
    let fixture = Fixture::merge_conflict("work.txt", "base\n", "ours\n", "theirs\n");
    let repo = fixture.repo();

    assert!(
        repo.has_conflict_markers("work.txt").expect("marker probe"),
        "git writes markers into the worktree file"
    );
    assert!(fixture.read("work.txt").contains("<<<<<<< "));
    // A file that is not there has nothing to show, and that is not an error.
    assert!(
        !repo
            .has_conflict_markers("not-there.txt")
            .expect("marker probe on a missing file")
    );

    repo.write_worktree("work.txt", "resolved\n")
        .expect("write the resolution");
    assert!(
        !repo
            .has_conflict_markers("work.txt")
            .expect("marker probe after resolving")
    );

    fixture.git(&["add", "work.txt"]);
    assert!(repo.conflicted().expect("conflict list").is_empty());
    assert!(
        !repo
            .has_conflict_markers("work.txt")
            .expect("marker probe after staging")
    );
}

#[test]
fn write_worktree_is_byte_exact_and_stays_inside_the_repository() {
    let fixture = Fixture::new();
    let repo = fixture.repo();

    // CRLF line endings and no trailing newline: exactly the bytes given, in a
    // directory that does not exist yet.
    let crlf = "one\r\ntwo\r\nthree";
    repo.write_worktree("nested/dir/crlf.txt", crlf)
        .expect("write a nested file");
    assert_eq!(fixture.read_bytes("nested/dir/crlf.txt"), crlf.as_bytes());
    assert_eq!(
        fixture.read_bytes("nested/dir/crlf.txt").last(),
        Some(&b'e'),
        "no newline may be appended"
    );

    for path in ["../escape.txt", "nested/../../escape.txt", "/etc/passwd"] {
        let err = repo
            .write_worktree(path, "x")
            .expect_err("a path outside the repository must be refused");
        assert!(
            err.to_string().contains("inside the repository"),
            "the error should say why {path:?} was refused: {err}"
        );
    }
}

#[test]
fn continuing_a_merge_refuses_until_the_index_is_clean_then_commits() {
    let fixture = Fixture::merge_conflict("work.txt", "base\n", "ours\n", "theirs\n");
    let repo = fixture.repo();
    let before = fixture.oid("HEAD");

    let err = repo
        .continue_operation()
        .expect_err("an unresolved merge cannot be committed");
    let text = err.to_string();
    assert!(
        text.contains("unresolved"),
        "the sentence must say files are still unresolved: {text}"
    );
    assert!(
        text.contains("work.txt"),
        "the sentence should name the unmerged path: {text}"
    );
    assert_eq!(fixture.oid("HEAD"), before, "nothing may be committed");
    assert!(fixture.root.join(".git/MERGE_HEAD").exists());

    repo.write_worktree("work.txt", "resolved\n")
        .expect("write the resolution");
    fixture.git(&["add", "work.txt"]);
    assert_eq!(
        repo.continue_operation().expect("continue the merge"),
        "merged"
    );

    let parents = fixture.git(&["rev-list", "--parents", "-n", "1", "HEAD"]);
    assert_eq!(
        parents.split_whitespace().count(),
        3,
        "HEAD must be a merge commit with two parents: {parents}"
    );
    assert!(!fixture.root.join(".git/MERGE_HEAD").exists());
    assert!(repo.conflicted().expect("conflict list").is_empty());
    assert_eq!(fixture.read("work.txt"), "resolved\n");
}

#[test]
fn aborting_a_merge_restores_the_pre_merge_tip() {
    let fixture = Fixture::merge_conflict("work.txt", "base\n", "ours\n", "theirs\n");
    let repo = fixture.repo();
    let before = fixture.oid("HEAD");

    assert_eq!(
        repo.abort_operation().expect("abort the merge"),
        "merge aborted"
    );

    assert_eq!(fixture.oid("HEAD"), before, "the branch tip is back");
    assert!(!fixture.root.join(".git/MERGE_HEAD").exists());
    assert!(repo.conflicted().expect("conflict list").is_empty());
    assert_eq!(fixture.read("work.txt"), "ours\n");
    assert_eq!(fixture.operation(&repo), None);
}

#[test]
fn rebase_continue_finishes_the_rebase() {
    let fixture = Fixture::rebase_conflict("work.txt", "base\n", "ours\n", "theirs\n");
    let repo = fixture.repo();
    assert_eq!(fixture.operation(&repo), Some(Operation::Rebase));
    assert_eq!(
        repo.conflicted().expect("conflict list"),
        vec!["work.txt".to_owned()]
    );

    repo.write_worktree("work.txt", "resolved\n")
        .expect("write the resolution");
    fixture.git(&["add", "work.txt"]);
    assert_eq!(
        repo.continue_operation().expect("continue the rebase"),
        "rebase continued"
    );

    assert_eq!(fixture.operation(&repo), None);
    assert_eq!(
        fixture.git(&["symbolic-ref", "--short", "HEAD"]).trim(),
        "main",
        "the branch is checked out again"
    );
    assert_eq!(
        fixture.oid("main~1"),
        fixture.oid("side"),
        "the rebased commit sits directly on the upstream tip"
    );
    assert!(repo.conflicted().expect("conflict list").is_empty());
}

#[test]
fn aborting_a_rebase_returns_to_the_original_tip() {
    let fixture = Fixture::rebase_conflict("work.txt", "base\n", "ours\n", "theirs\n");
    let repo = fixture.repo();
    let before = fixture.oid("main");

    assert_eq!(
        repo.abort_operation().expect("abort the rebase"),
        "rebase aborted"
    );

    assert_eq!(fixture.oid("main"), before, "the branch tip is back");
    assert_eq!(fixture.operation(&repo), None);
    assert_eq!(
        fixture.git(&["symbolic-ref", "--short", "HEAD"]).trim(),
        "main"
    );
    assert_eq!(fixture.read("work.txt"), "ours\n");
}

#[test]
fn quitting_a_rebase_keeps_the_branch_tip_and_drops_the_state() {
    let fixture = Fixture::rebase_conflict("work.txt", "base\n", "ours\n", "theirs\n");
    let repo = fixture.repo();
    let before = fixture.oid("main");

    assert_eq!(
        repo.quit_operation().expect("quit the rebase"),
        "rebase quit"
    );

    assert_eq!(fixture.oid("main"), before, "quit must not move the branch");
    assert_eq!(fixture.operation(&repo), None);
    assert!(!fixture.root.join(".git/rebase-merge").exists());
    // git's own `--quit` leaves HEAD detached at the last applied commit and the
    // index still unmerged: the caller has to keep showing the conflict.
    assert!(
        !git_output(&fixture.root, &["symbolic-ref", "-q", "HEAD"])
            .status
            .success(),
        "quit detaches HEAD"
    );
    assert!(
        repo.conflicted()
            .expect("conflict list")
            .contains(&"work.txt".to_owned())
    );
}

#[test]
fn aborting_a_cherry_pick_restores_the_original_head() {
    let fixture = Fixture::diverged(&[("work.txt", "base\n", "ours\n", "theirs\n")]);
    let picked = fixture.oid("side");
    fixture.failed(&["cherry-pick", &picked]);

    let repo = fixture.repo();
    let before = fixture.oid("HEAD");
    assert_eq!(fixture.operation(&repo), Some(Operation::CherryPick));
    assert_eq!(
        repo.conflicted().expect("conflict list"),
        vec!["work.txt".to_owned()]
    );

    assert_eq!(
        repo.abort_operation().expect("abort the cherry-pick"),
        "cherry-pick aborted"
    );
    assert_eq!(fixture.oid("HEAD"), before);
    assert_eq!(fixture.operation(&repo), None);
    assert_eq!(fixture.read("work.txt"), "ours\n");
}

#[test]
fn am_continue_applies_the_patch_after_resolution() {
    let fixture = Fixture::new();
    fixture.write("work.txt", "base\n");
    fixture.git(&["add", "work.txt"]);
    fixture.git(&["commit", "-m", "base"]);

    // A mailbox patch that touches the same line the branch changes, so `am`
    // stops with a conflict instead of applying cleanly.
    fixture.git(&["checkout", "-b", "patch"]);
    fixture.write("work.txt", "patched\n");
    fixture.git(&["add", "work.txt"]);
    fixture.git(&["commit", "-m", "the patch"]);
    let mailbox = fixture.git(&["format-patch", "-1", "--stdout"]);
    fixture.write("0001-the-patch.patch", &mailbox);

    fixture.git(&["checkout", "main"]);
    fixture.write("work.txt", "ours\n");
    fixture.git(&["add", "work.txt"]);
    fixture.git(&["commit", "-m", "ours"]);
    let patch_file = fixture.root.join("0001-the-patch.patch");
    fixture.failed(&["am", "-3", patch_file.to_str().expect("utf-8 path")]);

    let repo = fixture.repo();
    assert_eq!(fixture.operation(&repo), Some(Operation::ApplyMailbox));
    assert_eq!(
        repo.conflicted().expect("conflict list"),
        vec!["work.txt".to_owned()]
    );

    repo.write_worktree("work.txt", "resolved\n")
        .expect("write the resolution");
    fixture.git(&["add", "work.txt"]);
    assert_eq!(
        repo.continue_operation().expect("continue the am session"),
        "am continued"
    );

    assert_eq!(fixture.operation(&repo), None);
    assert_eq!(
        fixture.git(&["log", "-1", "--pretty=%s"]).trim(),
        "the patch"
    );
    assert_eq!(fixture.read("work.txt"), "resolved\n");
}

#[test]
fn aborting_a_revert_restores_the_original_head() {
    let fixture = Fixture::new();
    fixture.write("work.txt", "one\n");
    fixture.git(&["add", "work.txt"]);
    fixture.git(&["commit", "-m", "one"]);
    fixture.write("work.txt", "two\n");
    fixture.git(&["add", "work.txt"]);
    fixture.git(&["commit", "-m", "two"]);
    fixture.write("work.txt", "three\n");
    fixture.git(&["add", "work.txt"]);
    fixture.git(&["commit", "-m", "three"]);

    // Reverting "two" wants "one" back, but the line now says "three".
    let two = fixture.oid("HEAD~1");
    fixture.failed(&["revert", "--no-edit", &two]);

    let repo = fixture.repo();
    let before = fixture.oid("HEAD");
    assert_eq!(fixture.operation(&repo), Some(Operation::Revert));
    assert_eq!(
        repo.abort_operation().expect("abort the revert"),
        "revert aborted"
    );
    assert_eq!(fixture.oid("HEAD"), before);
    assert_eq!(fixture.operation(&repo), None);
    assert_eq!(fixture.read("work.txt"), "three\n");
}

#[test]
fn operation_verbs_without_an_operation_return_a_sentence() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.git(&["add", "a.txt"]);
    fixture.git(&["commit", "-m", "only"]);

    let repo = fixture.repo();
    let before = fixture.oid("HEAD");
    for (what, result) in [
        ("continue", repo.continue_operation()),
        ("abort", repo.abort_operation()),
        ("quit", repo.quit_operation()),
    ] {
        let text = result
            .expect_err(&format!("{what} without an operation must be an error"))
            .to_string();
        assert!(
            text.contains("no operation is in progress"),
            "{what}: the error must be the clear sentence, not a git failure: {text}"
        );
    }
    assert_eq!(fixture.oid("HEAD"), before);
}

#[test]
fn bisect_reports_that_there_is_no_step_to_continue() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.git(&["add", "a.txt"]);
    fixture.git(&["commit", "-m", "one"]);
    fixture.write("a.txt", "two\n");
    fixture.git(&["add", "a.txt"]);
    fixture.git(&["commit", "-m", "two"]);
    fixture.git(&["bisect", "start", "HEAD", "HEAD~1"]);

    let repo = fixture.repo();
    assert_eq!(fixture.operation(&repo), Some(Operation::Bisect));
    let text = repo
        .continue_operation()
        .expect_err("bisect has no continue")
        .to_string();
    assert!(
        text.contains("git bisect reset"),
        "the sentence should say how to leave bisect mode: {text}"
    );
}
