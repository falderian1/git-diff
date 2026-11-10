//! Refs and branch/tag/remote action tests: what `Repo::refs` reports and what
//! the branches pane does to the repository.
//!
//! Every test builds its own repository under `tempfile::tempdir()` and drives
//! the real `git` binary, as `tests/history_actions.rs` does. The fixtures
//! ignore the host's git config (`GIT_CONFIG_GLOBAL`/`GIT_CONFIG_SYSTEM` are
//! `/dev/null`) and set an explicit identity, so a global `commit.gpgsign`,
//! `init.defaultBranch` or `core.autocrlf` cannot change the result. Nothing
//! here touches a repository the test did not create.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use git_diff::git::Repo;
use git_diff::git::refs::{Branch, ParseError, Refs, parse_refs};
use git_diff::git::repo::Operation;

struct Fixture {
    // Held so the temporary directory outlives the repositories inside it.
    _temp: tempfile::TempDir,
    root: PathBuf,
    /// `origin` of a fixture built with [`Fixture::with_remote`].
    bare: Option<PathBuf>,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("could not create temp dir");
        let root = temp.path().join("repo");
        fs::create_dir_all(&root).expect("could not create repo dir");
        git(&root, &["init", "-b", "main"]);
        git(&root, &["config", "user.name", "git-diff tests"]);
        git(&root, &["config", "user.email", "tests@localhost"]);
        // A stray host setting must not change what a fixture commit does.
        git(&root, &["config", "commit.gpgsign", "false"]);
        git(&root, &["config", "tag.gpgsign", "false"]);
        Self {
            _temp: temp,
            root,
            bare: None,
        }
    }

    /// A repository with one pushed commit and `origin` pointing at a local bare
    /// repository, so tracking, ahead/behind and pushes are all real.
    fn with_remote() -> Self {
        let mut fixture = Self::new();
        let bare = fixture._temp.path().join("remote.git");
        fs::create_dir_all(&bare).expect("could not create bare dir");
        git(&bare, &["init", "--bare", "-b", "main"]);
        let url = format!("file://{}", bare.display());
        git(&fixture.root, &["remote", "add", "origin", &url]);

        fixture.write("a.txt", "one\n");
        fixture.git(&["add", "a.txt"]);
        fixture.git(&["commit", "-m", "first"]);
        fixture.git(&["push", "-u", "origin", "main"]);

        fixture.bare = Some(bare);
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

    /// Run git in the fixture and return stdout (panics on failure).
    fn git(&self, args: &[&str]) -> String {
        git(&self.root, args)
    }

    /// Run git in the fixture, returning the raw output even on failure.
    fn try_git(&self, args: &[&str]) -> Output {
        try_git(&self.root, args)
    }

    fn full(&self, rev: &str) -> String {
        self.git(&["rev-parse", rev]).trim().to_owned()
    }

    fn git_dir(&self) -> PathBuf {
        self.root.join(".git")
    }

    /// Run git inside the bare repository (used to see what a push landed).
    fn bare_git(&self, args: &[&str]) -> String {
        let bare = self.bare.as_ref().expect("fixture has no bare remote");
        git(bare, args)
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

/// The branch called `name`, panic when it is missing.
fn branch_named<'a>(refs: &'a Refs, name: &str) -> &'a Branch {
    refs.branches
        .iter()
        .find(|branch| branch.name == name)
        .unwrap_or_else(|| {
            let names: Vec<&str> = refs.branches.iter().map(|b| b.name.as_str()).collect();
            panic!("no branch {name:?}; refs has {names:?}");
        })
}

fn branch_exists(fixture: &Fixture, name: &str) -> bool {
    let reference = format!("refs/heads/{name}");
    fixture
        .try_git(&["rev-parse", "--verify", "--quiet", &reference])
        .status
        .success()
}

// ---------------------------------------------------------------- refs() ---

#[test]
fn refs_lists_head_ahead_and_gone_branches() {
    let fixture = Fixture::with_remote();

    // One unpushed commit: main is ahead of origin/main.
    fixture.write("a.txt", "one\ntwo\n");
    fixture.git(&["commit", "-am", "second"]);

    fixture.git(&["switch", "-c", "feature"]);
    fixture.write("b.txt", "b\n");
    fixture.git(&["add", "b.txt"]);
    fixture.git(&["commit", "-m", "feature work"]);
    fixture.git(&["push", "-u", "origin", "feature"]);

    fixture.git(&["switch", "main"]);
    // A second branch tracking the same upstream: both lose it below.
    fixture.git(&["branch", "stale", "feature"]);
    fixture.git(&["branch", "--set-upstream-to=origin/feature", "stale"]);

    fixture.git(&["push", "origin", "--delete", "feature"]);
    fixture.git(&["fetch", "--prune", "origin"]);

    let repo = fixture.repo();
    let refs = repo.refs().expect("refs should load");

    let head = refs.head().expect("the checked-out branch is listed");
    assert_eq!(head.name, "main");
    assert_eq!(
        refs.branches[0].name, "main",
        "the head leads the list; git's date order follows"
    );
    assert_eq!(head.upstream.as_deref(), Some("origin/main"));
    assert_eq!(
        (head.ahead, head.behind, head.gone),
        (1, 0, false),
        "an unpushed commit is ahead of the upstream"
    );
    assert_eq!(head.oid, fixture.full("main"));

    let feature = branch_named(&refs, "feature");
    assert_eq!(feature.upstream.as_deref(), Some("origin/feature"));
    assert!(feature.gone, "the upstream ref was deleted: {feature:?}");
    assert_eq!(
        (feature.ahead, feature.behind),
        (0, 0),
        "a gone upstream reports no distance"
    );
    assert!(!feature.head);

    let stale = branch_named(&refs, "stale");
    assert!(stale.gone, "{stale:?}");
    assert_eq!(stale.upstream.as_deref(), Some("origin/feature"));

    assert!(!refs.tags.iter().any(|tag| tag.name.is_empty()));
    assert_eq!(
        refs.branches.iter().filter(|branch| branch.head).count(),
        1,
        "exactly one branch is the head"
    );
}

#[test]
fn refs_on_an_unborn_repository_is_empty_and_is_not_an_error() {
    let fixture = Fixture::new();
    let repo = fixture.repo();

    let refs = repo.refs().expect("an unborn repository is not an error");
    assert!(refs.branches.is_empty());
    assert!(refs.remotes.is_empty());
    assert!(refs.tags.is_empty());
    assert!(refs.remote_names.is_empty());
    assert!(refs.head().is_none());
    assert!(!refs.has_any());
    assert_eq!(
        repo.current_branch().expect("current_branch should answer"),
        None,
        "git keeps HEAD on refs/heads/main before the first commit"
    );
}

#[test]
fn detached_head_has_no_current_branch() {
    let fixture = Fixture::with_remote();
    fixture.git(&["checkout", "--detach", "HEAD"]);

    let repo = fixture.repo();
    assert_eq!(repo.current_branch().expect("should answer"), None);

    let refs = repo.refs().expect("refs should load");
    assert!(refs.head().is_none(), "no branch is checked out");
    let main = branch_named(&refs, "main");
    assert!(!main.head, "main still exists but is not the head");
    assert_eq!(main.oid, fixture.full("main"));
}

#[test]
fn annotated_tags_carry_a_message_and_lightweight_tags_do_not() {
    let fixture = Fixture::with_remote();
    fixture.git(&["tag", "light"]);
    fixture.git(&["tag", "-a", "annotated", "-m", "release notes here"]);

    let refs = fixture.repo().refs().expect("refs should load");

    let light = refs
        .tags
        .iter()
        .find(|tag| tag.name == "light")
        .expect("the lightweight tag is listed");
    assert_eq!(light.message, None);

    let annotated = refs
        .tags
        .iter()
        .find(|tag| tag.name == "annotated")
        .expect("the annotated tag is listed");
    let message = annotated
        .message
        .as_deref()
        .expect("an annotated tag has a message");
    assert!(
        message.contains("release notes here"),
        "the tagger message is missing: {message:?}"
    );
    assert_eq!(
        annotated.oid,
        fixture.full("annotated"),
        "an annotated tag's oid names the tag object, not the commit"
    );
    assert_eq!(light.oid, fixture.full("light"));
}

#[test]
fn remote_branches_report_tracking_and_the_default_head() {
    let fixture = Fixture::with_remote();
    fixture.git(&["switch", "-c", "feature"]);
    fixture.write("b.txt", "b\n");
    fixture.git(&["add", "b.txt"]);
    fixture.git(&["commit", "-m", "feature work"]);
    fixture.git(&["push", "-u", "origin", "feature"]);
    fixture.git(&["remote", "set-head", "origin", "-a"]);

    let refs = fixture.repo().refs().expect("refs should load");
    assert_eq!(refs.remote_names, vec!["origin".to_owned()]);
    assert!(
        refs.remotes.iter().all(|remote| remote.branch != "HEAD"),
        "refs/remotes/origin/HEAD is not a branch row: {:?}",
        refs.remotes
    );

    let main = refs
        .remotes
        .iter()
        .find(|remote| remote.name == "origin/main")
        .expect("origin/main is listed");
    assert_eq!(main.remote, "origin");
    assert_eq!(main.branch, "main");
    assert_eq!(main.oid, fixture.full("origin/main"));
    assert!(main.tracked, "local main tracks origin/main: {main:?}");
    assert!(main.is_head, "origin/HEAD points at origin/main: {main:?}");

    let feature = refs
        .remotes
        .iter()
        .find(|remote| remote.name == "origin/feature")
        .expect("origin/feature is listed");
    assert!(feature.tracked);
    assert!(!feature.is_head);
}

#[test]
fn refs_orders_branches_by_committer_date_behind_the_head() {
    let fixture = Fixture::with_remote();
    let repo = fixture.repo();

    // `old` is created first, then `new`: git's -committerdate order is
    // new-then-old, and the head is lifted above both.
    fixture.git(&["branch", "old"]);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    fixture.write("a.txt", "one\ntwo\n");
    fixture.git(&["commit", "-am", "second"]);
    fixture.git(&["branch", "new"]);

    let refs = repo.refs().expect("refs should load");
    let names: Vec<&str> = refs.branches.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, vec!["main", "new", "old"], "{refs:?}");
}

// ------------------------------------------------------- branch actions ---

#[test]
fn create_rename_and_delete_branches() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.git(&["add", "a.txt"]);
    fixture.git(&["commit", "-m", "first"]);
    let first = fixture.full("HEAD");
    fixture.write("a.txt", "one\ntwo\n");
    fixture.git(&["commit", "-am", "second"]);

    let repo = fixture.repo();

    let sentence = repo
        .create_branch_at("old", &first)
        .expect("creating a branch at an older commit should succeed");
    assert!(sentence.contains("old"), "{sentence:?}");
    assert_eq!(fixture.full("refs/heads/old"), first);
    assert_eq!(
        fixture.git(&["symbolic-ref", "-q", "HEAD"]).trim(),
        "refs/heads/main",
        "creating a branch must not switch to it"
    );

    repo.rename_branch("old", "older")
        .expect("renaming a non-current branch should succeed");
    assert!(branch_exists(&fixture, "older"));
    assert!(!branch_exists(&fixture, "old"));

    // Renaming the checked-out branch is the ordinary `git branch -m` case.
    repo.rename_branch("main", "trunk")
        .expect("renaming the current branch should succeed");
    assert_eq!(
        fixture.git(&["symbolic-ref", "-q", "HEAD"]).trim(),
        "refs/heads/trunk"
    );
    repo.rename_branch("trunk", "main")
        .expect("renaming back should succeed");

    repo.delete_branch("older", false)
        .expect("a merged branch deletes without force");
    assert!(!branch_exists(&fixture, "older"));

    // An unmerged branch needs `-D`; `-d` must refuse and leave it alone.
    fixture.git(&["switch", "-c", "unmerged"]);
    fixture.write("u.txt", "u\n");
    fixture.git(&["add", "u.txt"]);
    fixture.git(&["commit", "-m", "unmerged work"]);
    fixture.git(&["switch", "main"]);

    let err = repo
        .delete_branch("unmerged", false)
        .expect_err("an unmerged branch must not delete without force");
    assert!(
        err.to_string().contains("unmerged"),
        "the error should name the branch: {err}"
    );
    assert!(branch_exists(&fixture, "unmerged"));
    repo.delete_branch("unmerged", true)
        .expect("a forced delete should succeed");
    assert!(!branch_exists(&fixture, "unmerged"));

    let err = repo
        .rename_branch("definitely-not-a-branch", "anything")
        .expect_err("renaming a missing branch must fail");
    assert!(
        err.to_string().contains("no branch named"),
        "the error should say the branch does not exist: {err}"
    );
}

#[test]
fn checkout_switches_branch_and_refuses_an_option_shaped_name() {
    let fixture = Fixture::with_remote();
    let repo = fixture.repo();
    repo.create_branch_at("feature", "HEAD")
        .expect("creating feature should succeed");

    let sentence = repo.checkout("feature").expect("checkout should succeed");
    assert_eq!(sentence, "switched to feature");
    assert_eq!(
        fixture.git(&["symbolic-ref", "-q", "HEAD"]).trim(),
        "refs/heads/feature"
    );
    assert_eq!(
        repo.current_branch().expect("should answer"),
        Some("feature".to_owned())
    );

    let err = repo
        .checkout("-b")
        .expect_err("a leading `-` must be refused");
    assert!(
        err.to_string().contains("not a branch name"),
        "the error should say it is not a branch name: {err}"
    );
    assert_eq!(
        fixture.git(&["symbolic-ref", "-q", "HEAD"]).trim(),
        "refs/heads/feature",
        "a rejected checkout must not move HEAD"
    );
}

#[test]
fn upstream_round_trip_is_visible_in_refs() {
    let fixture = Fixture::with_remote();
    fixture.git(&["switch", "-c", "feature"]);
    fixture.write("b.txt", "b\n");
    fixture.git(&["add", "b.txt"]);
    fixture.git(&["commit", "-m", "feature work"]);
    fixture.git(&["push", "-u", "origin", "feature"]);

    let repo = fixture.repo();
    let refs = repo.refs().expect("refs should load");
    let feature = branch_named(&refs, "feature");
    assert_eq!(feature.upstream.as_deref(), Some("origin/feature"));
    assert_eq!((feature.ahead, feature.behind, feature.gone), (0, 0, false));

    fixture.write("b.txt", "b2\n");
    fixture.git(&["commit", "-am", "more feature work"]);
    let refs = repo.refs().expect("refs should load");
    assert_eq!(branch_named(&refs, "feature").ahead, 1);

    repo.unset_upstream("feature")
        .expect("unsetting the upstream should succeed");
    let refs = repo.refs().expect("refs should load");
    let feature = branch_named(&refs, "feature");
    assert_eq!(feature.upstream, None);
    assert_eq!((feature.ahead, feature.behind, feature.gone), (0, 0, false));

    repo.set_upstream("feature", "origin/main")
        .expect("setting the upstream should succeed");
    let refs = repo.refs().expect("refs should load");
    let feature = branch_named(&refs, "feature");
    assert_eq!(feature.upstream.as_deref(), Some("origin/main"));
    assert_eq!(
        feature.ahead, 2,
        "origin/main has the first commit only: {feature:?}"
    );
    assert!(!feature.gone);
}

#[test]
fn blockers_for_checkout_lists_dirty_paths_only() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.write("b.txt", "one\n");
    fixture.git(&["add", "-A"]);
    fixture.git(&["commit", "-m", "first"]);

    let repo = fixture.repo();
    assert!(
        repo.blockers_for_checkout("main")
            .expect("a clean tree should answer")
            .is_empty()
    );

    fixture.write("a.txt", "changed\n");
    fixture.write("b.txt", "staged\n");
    fixture.git(&["add", "b.txt"]);
    // Untracked files do not block a checkout and must not be listed.
    fixture.write("c.txt", "untracked\n");

    let blockers = repo
        .blockers_for_checkout("main")
        .expect("a dirty tree should answer");
    assert_eq!(blockers, vec!["a.txt".to_owned(), "b.txt".to_owned()]);
}

#[test]
fn blockers_for_checkout_on_an_unborn_branch_lists_staged_paths() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.git(&["add", "a.txt"]);

    // `git diff --cached` on an unborn HEAD compares against the empty tree, so
    // this is a list of blockers, not an error.
    let blockers = fixture
        .repo()
        .blockers_for_checkout("main")
        .expect("an unborn repository should answer");
    assert_eq!(blockers, vec!["a.txt".to_owned()]);
}

// ------------------------------------------------------- merge / rebase ---

#[test]
fn merge_succeeds_without_stopping_for_an_editor() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.git(&["add", "a.txt"]);
    fixture.git(&["commit", "-m", "first"]);

    fixture.git(&["switch", "-c", "side"]);
    fixture.write("side.txt", "side\n");
    fixture.git(&["add", "side.txt"]);
    fixture.git(&["commit", "-m", "side work"]);

    fixture.git(&["switch", "main"]);
    fixture.write("main.txt", "main\n");
    fixture.git(&["add", "main.txt"]);
    fixture.git(&["commit", "-m", "main work"]);

    let repo = fixture.repo();
    let sentence = repo.merge("side").expect("a clean merge should succeed");
    assert!(sentence.starts_with("merged "), "{sentence:?}");
    assert_eq!(fixture.read("side.txt"), "side\n");
    assert!(
        fixture
            .git(&["log", "-1", "--pretty=%s"])
            .starts_with("Merge"),
        "a merge commit was written"
    );
    assert!(
        !fixture.git_dir().join("MERGE_HEAD").exists(),
        "a finished merge leaves no marker"
    );
    assert_eq!(repo.operation(), None);
}

#[test]
fn a_conflicting_merge_reports_the_count_and_leaves_the_marker() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.write("b.txt", "one\n");
    fixture.git(&["add", "-A"]);
    fixture.git(&["commit", "-m", "first"]);

    fixture.git(&["switch", "-c", "side"]);
    fixture.write("a.txt", "side\n");
    fixture.write("b.txt", "side\n");
    fixture.git(&["add", "-A"]);
    fixture.git(&["commit", "-m", "side work"]);

    fixture.git(&["switch", "main"]);
    fixture.write("a.txt", "main\n");
    fixture.write("b.txt", "main\n");
    fixture.git(&["add", "-A"]);
    fixture.git(&["commit", "-m", "main work"]);

    let repo = fixture.repo();
    let err = repo
        .merge("side")
        .expect_err("the two changes conflict, so the merge must fail");
    let text = err.to_string();
    assert!(
        text.contains("merge stopped with 2 conflicting files"),
        "the error should count the conflicting files: {text}"
    );
    assert!(
        fixture.git_dir().join("MERGE_HEAD").exists(),
        "a stopped merge leaves MERGE_HEAD behind"
    );
    assert_eq!(repo.operation(), Some(Operation::Merge));

    fixture.git(&["merge", "--abort"]);
    assert_eq!(repo.operation(), None, "abort should clear the state");
}

#[test]
fn rebase_replays_the_current_branch_onto_the_given_ref() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.git(&["add", "a.txt"]);
    fixture.git(&["commit", "-m", "first"]);

    fixture.git(&["switch", "-c", "feature"]);
    fixture.write("f.txt", "f\n");
    fixture.git(&["add", "f.txt"]);
    fixture.git(&["commit", "-m", "feature work"]);

    fixture.git(&["switch", "main"]);
    fixture.write("m.txt", "m\n");
    fixture.git(&["add", "m.txt"]);
    fixture.git(&["commit", "-m", "main work"]);

    fixture.git(&["switch", "feature"]);
    let repo = fixture.repo();
    let sentence = repo.rebase("main").expect("a clean rebase should succeed");
    assert!(sentence.starts_with("rebased "), "{sentence:?}");
    assert!(
        fixture
            .try_git(&["merge-base", "--is-ancestor", "main", "feature"])
            .status
            .success(),
        "feature must now contain main"
    );
    assert_eq!(
        fixture.git(&["log", "-1", "--pretty=%s"]).trim(),
        "feature work",
        "the replayed commit stays on top"
    );
    assert!(
        !fixture.git_dir().join("rebase-merge").exists(),
        "a finished rebase leaves no state"
    );
}

// ---------------------------------------------------------- tag actions ---

#[test]
fn delete_tag_and_push_tag_against_a_bare_remote() {
    let fixture = Fixture::with_remote();
    fixture.git(&["tag", "v1"]);
    let repo = fixture.repo();

    repo.push_tag("origin", "v1")
        .expect("pushing a tag should succeed");
    assert!(
        fixture.bare_git(&["tag", "-l"]).contains("v1"),
        "the tag reached the remote"
    );

    repo.delete_tag("v1")
        .expect("deleting a tag should succeed");
    assert!(
        repo.refs().expect("refs should load").tags.is_empty(),
        "the local tag is gone"
    );
    assert!(
        fixture.bare_git(&["tag", "-l"]).contains("v1"),
        "deleting locally must not delete the pushed tag"
    );
}

// ------------------------------------------------------- remote actions ---

#[test]
fn remotes_add_rename_set_url_and_remove() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    assert!(
        repo.remotes()
            .expect("no remotes is not an error")
            .is_empty()
    );

    repo.add_remote("up", "https://example.com/one.git")
        .expect("adding a remote should succeed");
    let remotes = repo.remotes().expect("remotes should load");
    assert_eq!(remotes.len(), 1);
    assert_eq!(remotes[0].name, "up");
    assert_eq!(remotes[0].url, "https://example.com/one.git");
    assert_eq!(
        remotes[0].push_url, None,
        "a fetch-only remote has no second URL"
    );

    repo.set_remote_url("up", "ssh://example.com/two.git", true)
        .expect("setting a push URL should succeed");
    let remotes = repo.remotes().expect("remotes should load");
    assert_eq!(remotes[0].url, "https://example.com/one.git");
    assert_eq!(
        remotes[0].push_url.as_deref(),
        Some("ssh://example.com/two.git")
    );

    repo.set_remote_url("up", "ssh://example.com/two.git", false)
        .expect("setting the fetch URL should succeed");
    let remotes = repo.remotes().expect("remotes should load");
    assert_eq!(remotes[0].url, "ssh://example.com/two.git");
    assert_eq!(
        remotes[0].push_url, None,
        "fetch and push URLs equal is normalised to one"
    );

    repo.rename_remote("up", "origin")
        .expect("renaming a remote should succeed");
    let refs = repo.refs().expect("refs should load");
    assert_eq!(refs.remote_names, vec!["origin".to_owned()]);
    assert_eq!(
        repo.remotes().expect("remotes should load")[0].name,
        "origin"
    );

    repo.remove_remote("origin")
        .expect("removing a remote should succeed");
    assert!(repo.remotes().expect("remotes should load").is_empty());
    assert!(
        repo.refs()
            .expect("refs should load")
            .remote_names
            .is_empty()
    );
}

// ------------------------------------------------------------ name guard ---

#[test]
fn the_name_guard_rejects_options_empties_whitespace_and_ranges() {
    let fixture = Fixture::with_remote();
    let repo = fixture.repo();
    let before = fixture.git(&["branch", "--list"]);
    let remotes_before = repo.remotes().expect("remotes should load");

    for name in ["-x", "", "a b", "a..b"] {
        let err = repo
            .create_branch_at(name, "HEAD")
            .expect_err("an unsafe branch name must be refused");
        assert!(
            err.to_string().contains("not a branch name"),
            "{name:?} was not refused as a branch name: {err}"
        );

        let err = repo
            .checkout(name)
            .expect_err("an unsafe checkout target must be refused");
        assert!(
            err.to_string().contains("not a branch name"),
            "{name:?} was not refused as a branch name: {err}"
        );

        let err = repo
            .delete_tag(name)
            .expect_err("an unsafe tag name must be refused");
        assert!(
            err.to_string().contains("not a tag name"),
            "{name:?} was not refused as a tag name: {err}"
        );

        let err = repo
            .add_remote(name, "file:///nowhere.git")
            .expect_err("an unsafe remote name must be refused");
        assert!(
            err.to_string().contains("not a remote name"),
            "{name:?} was not refused as a remote name: {err}"
        );
    }

    let err = repo
        .add_remote("ok", "a b")
        .expect_err("an unsafe URL must be refused");
    assert!(err.to_string().contains("not a remote URL"), "{err}");
    assert_eq!(
        repo.remotes().expect("remotes should load"),
        remotes_before,
        "nothing may be created by a rejected call"
    );
    assert_eq!(fixture.git(&["branch", "--list"]), before);
}

// ----------------------------------------------------------- the parser ---

#[test]
fn parse_refs_reads_nul_separated_records() {
    let mut bytes = Vec::new();
    // A branch with no upstream has two empty fields in a row, so four NULs
    // appear back to back; that must not be mistaken for a record boundary.
    bytes.extend_from_slice(b"refs/heads/main\0aaaa\0\0\0*\0\0first\0\0commit\0\0\r\n");
    bytes.extend_from_slice(
        b"refs/tags/v1\0bbbb\0refs/remotes/o/main\0[gone]\0 \0\0notes\0body\nmore\0tag\0\0\n",
    );

    let records = parse_refs(&bytes).expect("well-formed records should parse");
    assert_eq!(records.len(), 2, "{records:?}");

    let head = &records[0];
    assert_eq!(head.refname, "refs/heads/main");
    assert_eq!(head.oid, "aaaa");
    assert_eq!((head.upstream.as_str(), head.track.as_str()), ("", ""));
    assert!(head.head, "%(HEAD) is `*` for the checked-out branch");
    assert_eq!(head.symref, "");
    assert_eq!(head.subject, "first");
    assert_eq!(head.tag_message, "");
    assert_eq!(head.object_type, "commit");

    let tag = &records[1];
    assert_eq!(tag.refname, "refs/tags/v1");
    assert_eq!(tag.upstream, "refs/remotes/o/main");
    assert_eq!(tag.track, "[gone]", "git brackets the track field");
    assert!(!tag.head, "a space in %(HEAD) is not the head");
    assert_eq!(tag.subject, "notes");
    assert_eq!(
        tag.tag_message, "body more",
        "a multi-line body is collapsed to one line"
    );
    assert_eq!(tag.object_type, "tag");
}

#[test]
fn parse_refs_reports_what_is_missing() {
    // Six fields: refname, oid, upstream, track, HEAD and symref.
    let err = parse_refs(b"refs/heads/main\0aaaa\0\0\0*\0\0\0\n")
        .expect_err("a truncated record must not parse");
    assert_eq!(err.to_string(), "malformed ref record: no subject field");
    assert!(matches!(err, ParseError::BadRecord("no subject field")));

    let err = parse_refs(b"refs/heads/\xff\0aaaa\0\0\0*\0\0s\0\0commit\0\0\n")
        .expect_err("non-UTF-8 output must not parse");
    assert!(matches!(err, ParseError::Utf8), "{err}");
}
