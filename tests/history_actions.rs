//! Commit-action tests: inspecting a commit, checking out, refs, cherry-pick,
//! revert and reset.
//!
//! Every test builds its own repository under `tempfile::tempdir()` and drives
//! the real `git` binary. The fixtures ignore the host's git config (as
//! `tests/writes.rs` does) so a global `commit.gpgsign`, `core.autocrlf` or
//! `init.defaultBranch` cannot change the result. Nothing here touches a
//! repository the test did not create.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use git_diff::diff::unified::{Change, LineKind};
use git_diff::git::Repo;
use git_diff::git::actions::ResetMode;
use git_diff::git::repo::Operation;
use git_diff::syntax::SyntaxSource;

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
        git(&root, &["config", "user.name", "git-diff tests"]);
        git(&root, &["config", "user.email", "tests@localhost"]);
        Self { _temp: temp, root }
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

    /// Run git in the fixture and return stdout (panics on failure).
    fn git(&self, args: &[&str]) -> String {
        git(&self.root, args)
    }

    /// Run git in the fixture, returning the raw output even on failure.
    fn try_git(&self, args: &[&str]) -> Output {
        try_git(&self.root, args)
    }

    /// `git status --porcelain`, trailing newline trimmed but leading columns
    /// kept (the ` M`/`M ` distinction is the point).
    fn porcelain(&self) -> String {
        self.git(&["status", "--porcelain"]).trim_end().to_owned()
    }

    /// Full oid of `rev`.
    fn full(&self, rev: &str) -> String {
        self.git(&["rev-parse", rev]).trim().to_owned()
    }
}

fn try_git(cwd: &Path, args: &[&str]) -> Output {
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

fn git(cwd: &Path, args: &[&str]) -> String {
    let output = try_git(cwd, args);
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
    fs::write(path, contents).expect("could not write file");
}

/// One commit with a single tracked file.
fn committed_file(name: &str, contents: &str) -> Fixture {
    let fixture = Fixture::new();
    fixture.write(name, contents);
    fixture.git(&["add", name]);
    fixture.git(&["commit", "-m", "initial"]);
    fixture
}

/// Text of every added line across all hunks.
fn added_lines(patch: &git_diff::diff::unified::FilePatch) -> Vec<String> {
    patch
        .hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| line.kind == LineKind::Add)
        .map(|line| line.text.to_string())
        .collect()
}

#[test]
fn full_range_patch_spans_from_the_oldest_parent_to_the_newest() {
    let fixture = Fixture::new();
    fixture.write("old.txt", "old\n");
    fixture.git(&["add", "old.txt"]);
    fixture.git(&["commit", "-m", "first"]);
    let first = fixture.full("HEAD");

    fixture.write("kept.txt", "first\n");
    fixture.git(&["add", "kept.txt"]);
    fixture.git(&["commit", "-m", "second"]);
    let second = fixture.full("HEAD");

    fixture.write("kept.txt", "second\n");
    fixture.git(&["commit", "-am", "third"]);
    let third = fixture.full("HEAD");

    let repo = fixture.repo();
    // A root commit diffs against the empty tree: the range shows the
    // cumulative final state, not the intermediate edits.
    let root = repo
        .full_range_patch(&first, &third)
        .expect("root range patch");
    assert!(root.contains("diff --git a/old.txt b/old.txt"), "{root}");
    assert!(root.contains("+old"), "{root}");
    assert!(root.contains("+second"), "{root}");
    assert!(!root.contains("-first"), "{root}");

    // A mid-history range starts at the parent of its oldest commit, so the
    // first commit stays out of the diff. Intermediate commits collapse into
    // the cumulative final state.
    let middle = repo
        .full_range_patch(&second, &third)
        .expect("middle range patch");
    assert!(!middle.contains("old.txt"), "{middle}");
    assert!(
        middle.contains("diff --git a/kept.txt b/kept.txt"),
        "{middle}"
    );
    assert!(middle.contains("+second"), "{middle}");
    assert!(!middle.contains("-first"), "{middle}");

    // A one-commit range compares against that commit's parent, so the edit
    // itself is visible.
    let single = repo
        .full_range_patch(&third, &third)
        .expect("single-commit range patch");
    assert!(single.contains("-first"), "{single}");
    assert!(single.contains("+second"), "{single}");

    assert!(repo.full_range_patch("not-a-rev", &third).is_err());
}

#[test]
fn diff_commit_shows_the_change_and_honours_a_path() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.git(&["add", "a.txt"]);
    fixture.git(&["commit", "-m", "first"]);

    // The second commit touches two files, so a path argument must narrow the
    // patch instead of returning whatever git printed first.
    fixture.write("a.txt", "one\ntwo\n");
    fixture.write("b.txt", "fresh\n");
    fixture.git(&["add", "-A"]);
    fixture.git(&["commit", "-m", "second"]);
    let oid = fixture.full("HEAD");

    let repo = fixture.repo();
    let whole = repo
        .diff_commit(&oid, None)
        .expect("the whole commit should diff");
    assert_eq!(whole.new_path.as_deref(), Some("a.txt"));
    assert_eq!(whole.change, Some(Change::Modified));

    let a = repo
        .diff_commit(&oid, Some("a.txt"))
        .expect("a.txt should diff");
    assert_eq!(a.new_path.as_deref(), Some("a.txt"));
    assert_eq!(a.change, Some(Change::Modified));
    assert!(
        added_lines(&a).iter().any(|line| line == "two"),
        "the added line is missing from {a:?}"
    );

    let b = repo
        .diff_commit(&oid, Some("b.txt"))
        .expect("b.txt should diff");
    assert_eq!(b.new_path.as_deref(), Some("b.txt"));
    assert_eq!(b.change, Some(Change::Added));
    assert!(
        added_lines(&b).iter().any(|line| line == "fresh"),
        "the new file content is missing from {b:?}"
    );
    assert!(
        !added_lines(&b).iter().any(|line| line == "two"),
        "the path argument must exclude a.txt: {b:?}"
    );
}

#[test]
fn full_context_commit_diff_covers_every_line_for_the_highlighter() {
    // A history patch has three lines of context; syntax needs the whole file.
    // This also proves git accepts the large -U value those fetches use.
    let fixture = Fixture::new();
    let mut content = String::from("/* open\n");
    for number in 0..40 {
        content.push_str(&format!("inside {number}\n"));
    }
    content.push_str("*/\nfn main() {}\n");
    fixture.write("src/main.rs", &content);
    fixture.git(&["add", "src/main.rs"]);
    fixture.git(&["commit", "-m", "first"]);
    fixture.write("src/main.rs", &content.replace("fn main", "fn other"));
    fixture.git(&["add", "src/main.rs"]);
    fixture.git(&["commit", "-m", "second"]);
    let oid = fixture.full("HEAD");

    let repo = fixture.repo();
    let patch = repo
        .diff_commit_full(&oid, "src/main.rs")
        .expect("the full-context fetch should work");
    let source = SyntaxSource::from_patch(&patch);
    assert!(source.is_complete(), "every line of both sides is present");
    assert!(
        patch.hunks[0]
            .lines
            .iter()
            .any(|line| &*line.text == "/* open"),
        "the context above the change must be in the syntax source: {patch:?}"
    );
}

#[test]
fn diff_commit_works_on_a_root_commit() {
    let fixture = committed_file("a.txt", "one\n");
    let oid = fixture.full("HEAD");

    let repo = fixture.repo();
    let patch = repo
        .diff_commit(&oid, None)
        .expect("a root commit must diff against the empty tree");

    assert_eq!(patch.new_path.as_deref(), Some("a.txt"));
    assert_eq!(
        patch.change,
        Some(Change::Added),
        "a root commit creates its files: {patch:?}"
    );
    assert_eq!(patch.mode.as_deref(), Some("100644"));
    assert!(
        added_lines(&patch).iter().any(|line| line == "one"),
        "the new file content is missing from {patch:?}"
    );
}

#[test]
fn diff_commit_worktree_sees_an_uncommitted_edit() {
    let fixture = committed_file("a.txt", "one\n");
    let oid = fixture.full("HEAD");
    fixture.write("a.txt", "one\ntwo\n");

    let repo = fixture.repo();
    let patch = repo
        .diff_commit_worktree(&oid, None)
        .expect("the commit should diff against the worktree");

    assert_eq!(patch.new_path.as_deref(), Some("a.txt"));
    assert_eq!(patch.change, Some(Change::Modified));
    assert!(
        added_lines(&patch).iter().any(|line| line == "two"),
        "the uncommitted line is missing from {patch:?}"
    );
}

#[test]
fn resolve_rev_returns_short_and_full_oids() {
    let fixture = committed_file("a.txt", "one\n");
    let full = fixture.full("HEAD");
    let repo = fixture.repo();

    let short = repo.resolve_rev("HEAD").expect("HEAD should resolve");
    assert_eq!(short.len(), 7, "a short oid is 7 characters: {short:?}");
    assert!(short.chars().all(|c| c.is_ascii_hexdigit()));

    let resolved_full = repo
        .resolve_full_rev("HEAD")
        .expect("HEAD should resolve fully");
    assert_eq!(resolved_full.len(), 40);
    assert_eq!(resolved_full, full);
    assert!(resolved_full.starts_with(&short));

    let unknown = "definitely-not-a-revision";
    let err = repo
        .resolve_rev(unknown)
        .expect_err("an unknown revision must be an error");
    assert!(
        err.to_string().contains(unknown),
        "the error should name the revision: {err}"
    );
    assert!(repo.resolve_full_rev(unknown).is_err());
}

#[test]
fn checkout_detached_moves_head_off_the_branch() {
    let fixture = committed_file("a.txt", "one\n");
    let full = fixture.full("HEAD");
    let repo = fixture.repo();
    let short = repo.resolve_rev(&full).expect("the commit should resolve");

    let sentence = repo
        .checkout_detached(&full)
        .expect("detached checkout should succeed");

    assert_eq!(fixture.git(&["rev-parse", "HEAD"]).trim(), full);
    assert!(
        !fixture
            .try_git(&["symbolic-ref", "-q", "HEAD"])
            .status
            .success(),
        "HEAD must be detached, not on a branch"
    );
    assert!(
        sentence.contains(&short),
        "the sentence should mention the short oid: {sentence:?}"
    );
}

#[test]
fn checkout_branch_switches_back_and_rejects_a_leading_dash() {
    let fixture = committed_file("a.txt", "one\n");
    let full = fixture.full("HEAD");
    let repo = fixture.repo();
    repo.checkout_detached(&full)
        .expect("detached checkout should succeed");

    repo.checkout_branch("main")
        .expect("switching back to main should succeed");
    assert_eq!(
        fixture.git(&["symbolic-ref", "-q", "HEAD"]).trim(),
        "refs/heads/main"
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]).trim(), full);

    let before = fixture.full("HEAD");
    let err = repo
        .checkout_branch("-b")
        .expect_err("a name starting with `-` must be refused");
    assert!(
        err.to_string().contains("branch") && err.to_string().contains("-b"),
        "the error should name the branch: {err}"
    );
    assert_eq!(
        fixture.full("HEAD"),
        before,
        "a rejected checkout must not move HEAD"
    );
}

#[test]
fn create_branch_at_an_older_commit_and_rejects_bad_names() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.git(&["add", "a.txt"]);
    fixture.git(&["commit", "-m", "first"]);
    let first = fixture.full("HEAD");

    fixture.write("a.txt", "one\ntwo\n");
    fixture.git(&["add", "a.txt"]);
    fixture.git(&["commit", "-m", "second"]);

    let repo = fixture.repo();
    let sentence = repo
        .create_branch("old", &first)
        .expect("creating a branch at an older commit should succeed");
    assert!(sentence.contains("old"), "{sentence:?}");
    assert_eq!(fixture.full("refs/heads/old"), first);
    // Creating a branch must not switch to it.
    assert_eq!(
        fixture.git(&["symbolic-ref", "-q", "HEAD"]).trim(),
        "refs/heads/main"
    );

    for name in ["bad name", "a..b"] {
        let err = repo
            .create_branch(name, &first)
            .expect_err("an invalid branch name must be refused");
        assert!(
            err.to_string().contains(name),
            "the error should name {name:?}: {err}"
        );
        let reference = format!("refs/heads/{name}");
        assert!(
            !fixture
                .try_git(&["rev-parse", "--verify", &reference])
                .status
                .success(),
            "no branch may be created for {name:?}"
        );
    }
}

#[test]
fn create_tag_lightweight_and_annotated() {
    let fixture = committed_file("a.txt", "one\n");
    let oid = fixture.full("HEAD");
    let repo = fixture.repo();

    repo.create_tag("light", &oid, None)
        .expect("a lightweight tag should be created");
    assert_eq!(fixture.git(&["cat-file", "-t", "light"]).trim(), "commit");

    let message = "release notes here";
    repo.create_tag("annotated", &oid, Some(message))
        .expect("an annotated tag should be created");
    assert_eq!(fixture.git(&["cat-file", "-t", "annotated"]).trim(), "tag");
    assert!(
        fixture
            .git(&["cat-file", "tag", "annotated"])
            .contains(message),
        "the tag object should carry the message"
    );
    assert!(
        fixture.git(&["tag", "-l", "-n"]).contains(message),
        "`git tag -l -n` should show the message"
    );
}

#[test]
fn cherry_pick_and_revert_apply_and_undo_a_change() {
    let fixture = committed_file("a.txt", "one\n");
    fixture.git(&["switch", "-c", "side"]);
    fixture.write("a.txt", "one\nside\n");
    fixture.git(&["add", "a.txt"]);
    fixture.git(&["commit", "-m", "side change"]);
    let side = fixture.full("HEAD");
    fixture.git(&["switch", "main"]);

    let repo = fixture.repo();
    let picked = repo.cherry_pick(&side).expect("a clean pick should apply");
    assert!(picked.starts_with("cherry-picked "), "{picked:?}");
    assert_eq!(fixture.read("a.txt"), "one\nside\n");

    let picked_commit = fixture.full("HEAD");
    let reverted = repo.revert(&picked_commit).expect("revert should apply");
    assert!(reverted.starts_with("reverted "), "{reverted:?}");
    assert_eq!(fixture.read("a.txt"), "one\n");
    assert!(
        fixture
            .git(&["log", "-1", "--pretty=%s"])
            .starts_with("Revert"),
        "the revert should be a commit of its own"
    );
}

#[test]
fn conflicting_cherry_pick_leaves_the_repository_mid_operation() {
    let fixture = committed_file("a.txt", "one\n");
    fixture.git(&["switch", "-c", "side"]);
    fixture.write("a.txt", "side\n");
    fixture.git(&["add", "a.txt"]);
    fixture.git(&["commit", "-m", "side change"]);
    let side = fixture.full("HEAD");
    fixture.git(&["switch", "main"]);
    fixture.write("a.txt", "main\n");
    fixture.git(&["add", "a.txt"]);
    fixture.git(&["commit", "-m", "main change"]);

    let repo = fixture.repo();
    repo.cherry_pick(&side)
        .expect_err("the two changes conflict, so the pick must fail");
    assert_eq!(
        repo.operation(),
        Some(Operation::CherryPick),
        "a failed pick leaves CHERRY_PICK_HEAD behind"
    );

    fixture.git(&["cherry-pick", "--abort"]);
    assert_eq!(repo.operation(), None, "abort should clear the state");
}

#[test]
fn reset_modes_move_the_index_and_worktree() {
    let fixture = committed_file("a.txt", "one\n");
    fixture.write("a.txt", "one\ntwo\n");
    fixture.git(&["add", "a.txt"]);
    fixture.git(&["commit", "-m", "second"]);
    let repo = fixture.repo();

    repo.reset(ResetMode::Soft, "HEAD^")
        .expect("a soft reset should succeed");
    let soft = fixture.porcelain();
    assert!(
        soft.starts_with("M "),
        "a soft reset keeps the change staged: {soft:?}"
    );
    assert_eq!(fixture.read("a.txt"), "one\ntwo\n");

    repo.reset(ResetMode::Mixed, "HEAD")
        .expect("a mixed reset should succeed");
    let mixed = fixture.porcelain();
    assert!(
        mixed.starts_with(" M"),
        "a mixed reset leaves the change unstaged: {mixed:?}"
    );
    assert_eq!(fixture.read("a.txt"), "one\ntwo\n");

    repo.reset(ResetMode::Hard, "HEAD")
        .expect("a hard reset should succeed");
    assert_eq!(
        fixture.porcelain(),
        "",
        "a hard reset discards the change entirely"
    );
    assert_eq!(fixture.read("a.txt"), "one\n");

    assert_eq!(ResetMode::default(), ResetMode::Mixed);
    assert_eq!(ResetMode::Soft.as_str(), "soft");
    assert_eq!(ResetMode::Hard.as_str(), "hard");
}

#[test]
fn branches_at_lists_only_tips_of_the_commit() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.git(&["add", "a.txt"]);
    fixture.git(&["commit", "-m", "first"]);
    let first = fixture.full("HEAD");

    fixture.write("a.txt", "one\ntwo\n");
    fixture.git(&["add", "a.txt"]);
    fixture.git(&["commit", "-m", "second"]);
    let second = fixture.full("HEAD");

    fixture.write("b.txt", "fresh\n");
    fixture.git(&["add", "b.txt"]);
    fixture.git(&["commit", "-m", "third"]);
    let third = fixture.full("HEAD");

    fixture.git(&["branch", "twin", &first]);
    fixture.git(&["branch", "copy", &first]);

    let repo = fixture.repo();
    let branches = repo
        .branches_at(&first)
        .expect("branches at the first commit should list");
    assert_eq!(branches, vec!["copy".to_owned(), "twin".to_owned()]);

    assert!(
        repo.branches_at(&second)
            .expect("branches at the second commit should list")
            .is_empty(),
        "no branch points at the second commit"
    );
    assert_eq!(
        repo.branches_at(&third)
            .expect("branches at HEAD should list"),
        vec!["main".to_owned()]
    );
}
