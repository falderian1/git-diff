//! Write-path tests: staging, unstaging, discarding, patch application,
//! committing, the job queue and the filesystem watcher.
//!
//! Every test builds a real repository under `tempfile::tempdir()` and drives
//! the real `git` binary. The fixtures ignore the host's git config (as
//! `tests/frames.rs` does) so a global `commit.gpgsign`, `core.autocrlf` or
//! `init.defaultBranch` cannot change the result.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

use git_diff::git::Repo;
use git_diff::git::jobs::{JobState, Jobs, Op};
use git_diff::git::status::{Entry, Kind, Snapshot};
use git_diff::git::watch::Watcher;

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
        // `Repo::commit` runs git through its own environment (no identity is
        // inherited from the shell), so the fixture carries one in its config.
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
        fs::create_dir_all(parent).expect("could not create directory");
    }
    fs::write(path, contents).expect("could not write file");
}

fn entry<'a>(snapshot: &'a Snapshot, path: &str) -> &'a Entry {
    snapshot
        .entries
        .iter()
        .find(|entry| entry.path == path)
        .unwrap_or_else(|| panic!("{path} missing from status: {snapshot:?}"))
}

fn paths(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

/// One commit with a single tracked file.
fn committed_file(name: &str, contents: &str) -> Fixture {
    let fixture = Fixture::new();
    fixture.write(name, contents);
    fixture.git(&["add", name]);
    fixture.git(&["commit", "-m", "initial"]);
    fixture
}

#[test]
fn stage_stages_modified_and_untracked_files() {
    let fixture = committed_file("a.txt", "one\n");
    fixture.write("b.txt", "keep\n");
    fixture.git(&["add", "b.txt"]);
    fixture.git(&["commit", "-m", "second"]);
    fixture.write("a.txt", "one\ntwo\n");
    fixture.write("new.txt", "fresh\n");

    let repo = fixture.repo();
    // An empty path list must never reach git: `git add -A --` without a
    // pathspec would stage the entire worktree.
    repo.stage(&[]).expect("staging nothing is a no-op");

    repo.stage(&paths(&["a.txt", "new.txt"]))
        .expect("stage should succeed");

    let snapshot = repo.status().expect("status should parse");
    let modified = entry(&snapshot, "a.txt");
    assert_eq!(modified.xy.0, 'M', "index side of a.txt: {modified:?}");
    assert!(modified.staged());
    let added = entry(&snapshot, "new.txt");
    assert_eq!(added.xy.0, 'A', "index side of new.txt: {added:?}");
    assert_eq!(added.kind, Kind::Tracked);
    assert!(added.staged());
}

#[test]
fn unstage_restores_the_index_on_a_branch_with_commits() {
    let fixture = committed_file("a.txt", "one\n");
    fixture.write("a.txt", "one\ntwo\n");

    let repo = fixture.repo();
    repo.stage(&paths(&["a.txt"])).expect("stage");
    assert!(entry(&repo.status().unwrap(), "a.txt").staged());

    repo.unstage(&paths(&["a.txt"]))
        .expect("unstage should succeed");

    let snapshot = repo.status().unwrap();
    let unstaged = entry(&snapshot, "a.txt");
    assert_eq!(unstaged.xy, ('.', 'M'), "worktree change must survive");
    assert!(!unstaged.staged());
    assert_eq!(fixture.read("a.txt"), "one\ntwo\n");
}

#[test]
fn unstage_works_on_an_unborn_branch() {
    // No commits: `git restore --staged` has nothing to restore from, so the
    // implementation falls back to `git rm --cached`.
    let fixture = Fixture::new();
    fixture.write("fresh.txt", "new\n");

    let repo = fixture.repo();
    assert!(!repo.head_exists().expect("head probe"));
    repo.stage(&paths(&["fresh.txt"])).expect("stage");
    assert!(entry(&repo.status().unwrap(), "fresh.txt").staged());

    repo.unstage(&paths(&["fresh.txt"]))
        .expect("unstage on an unborn branch should succeed");

    let snapshot = repo.status().unwrap();
    let fresh = entry(&snapshot, "fresh.txt");
    assert_eq!(fresh.kind, Kind::Untracked);
    assert!(!fresh.staged());
    assert_eq!(fixture.read("fresh.txt"), "new\n");
}

#[test]
fn discard_restores_tracked_files_and_deletes_untracked_ones() {
    let fixture = committed_file("a.txt", "one\n");
    fixture.write("a.txt", "one\ntwo\n");
    fixture.write("note.txt", "scratch\n");

    let repo = fixture.repo();
    repo.discard(&paths(&["a.txt"]), &paths(&["note.txt"]))
        .expect("discard should succeed");

    assert_eq!(fixture.read("a.txt"), "one\n");
    assert!(!fixture.root.join("note.txt").exists());
    assert!(
        repo.status().unwrap().entries.is_empty(),
        "worktree should be clean again"
    );

    // A path that is already gone is success, not an error: the user asked for
    // the file not to exist and it does not.
    repo.discard(&[], &paths(&["already-gone.txt"]))
        .expect("missing untracked path is not an error");
}

#[test]
fn commit_preserves_a_multiline_body() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.git(&["add", "a.txt"]);

    let repo = fixture.repo();
    let message = "Add the parser\n\nThe body explains why.\n\nAnd blank lines survive.\n";
    let oid = repo.commit(message, false, false).expect("commit");

    assert!(!oid.is_empty(), "a short oid is expected");
    assert!(
        oid.chars().all(|c| c.is_ascii_hexdigit()),
        "short oid should be hex, got {oid:?}"
    );

    let stored = fixture.git(&["log", "-1", "--pretty=%B"]);
    assert_eq!(
        stored.trim_end_matches('\n'),
        message.trim_end_matches('\n'),
        "the body must round-trip through `--file=-`"
    );
}

#[test]
fn cleanup_strip_drops_commentary_lines_from_the_message() {
    // Documented git behaviour: `--cleanup=strip` removes lines that start with
    // the comment character, exactly as if the message had been typed into an
    // editor. A literal `#` line therefore does *not* survive; everything else
    // does. The app uses `strip` to keep editor padding out of the object, so
    // this is the behaviour to expect (and to explain to a user who wonders
    // where their comment went).
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.git(&["add", "a.txt"]);

    let repo = fixture.repo();
    repo.commit(
        "Subject\n\n# this line is commentary\nkept line\n",
        false,
        false,
    )
    .expect("commit");

    let stored = fixture.git(&["log", "-1", "--pretty=%B"]);
    assert!(stored.contains("kept line"), "body lost: {stored}");
    assert!(
        !stored.contains("# this line is commentary"),
        "git strips commentary under --cleanup=strip: {stored}"
    );
}

#[test]
fn signoff_is_recorded_in_the_message() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.git(&["add", "a.txt"]);

    let repo = fixture.repo();
    let oid = repo.commit("Add a signoff\n", false, true).expect("commit");
    assert!(!oid.is_empty());

    let stored = fixture.git(&["log", "-1", "--pretty=%B"]);
    assert!(
        stored.contains("Signed-off-by: git-diff tests <tests@localhost>"),
        "signoff trailer missing: {stored}"
    );
}

#[test]
fn an_empty_message_is_rejected_and_creates_no_commit() {
    let fixture = committed_file("a.txt", "one\n");
    let before = fixture.git(&["rev-parse", "HEAD"]);

    let repo = fixture.repo();
    let err = repo
        .commit("  \n\t\n", false, false)
        .expect_err("an empty message must be refused");
    assert!(
        err.to_string().contains("message"),
        "the error should mention the message: {err}"
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), before);
    assert_eq!(fixture.git(&["rev-list", "--count", "HEAD"]).trim(), "1");
}

#[test]
fn head_exists_tracks_the_first_commit() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.git(&["add", "a.txt"]);

    let repo = fixture.repo();
    assert!(!repo.head_exists().expect("probe on an unborn branch"));

    let message = "Initial commit\n\nBody text.\n";
    repo.commit(message, false, false).expect("first commit");
    assert!(repo.head_exists().expect("probe after the first commit"));

    assert_eq!(
        repo.last_commit_message().expect("message of HEAD"),
        message.trim_end_matches('\n')
    );
}

#[test]
fn undo_commit_keeps_the_content_staged() {
    let fixture = committed_file("a.txt", "one\n");
    let repo = fixture.repo();

    fixture.write("a.txt", "one\ntwo\n");
    fixture.git(&["add", "a.txt"]);
    let oid = repo
        .commit("second\n", false, false)
        .expect("second commit");
    assert!(repo.head_exists().expect("HEAD after the second commit"));

    let undone = repo.undo_commit().expect("undo the last commit");
    assert_eq!(undone, oid);

    // The branch is back at the first commit and the undone change is staged.
    assert_eq!(fixture.git(&["rev-list", "--count", "HEAD"]).trim(), "1");
    let snapshot = repo.status().expect("status after undo");
    assert!(entry(&snapshot, "a.txt").staged(), "{snapshot:?}");
    assert_eq!(fixture.read("a.txt"), "one\ntwo\n");
}

#[test]
fn undo_commit_works_on_the_root_commit() {
    let fixture = committed_file("a.txt", "one\n");
    let repo = fixture.repo();

    repo.undo_commit().expect("undo the root commit");

    // A root commit has no parent to reset to; HEAD is gone and the file is
    // staged for the very first commit instead.
    assert!(!repo.head_exists().expect("HEAD after undoing the root"));
    let snapshot = repo.status().expect("status after undo");
    assert!(entry(&snapshot, "a.txt").staged(), "{snapshot:?}");
}

// Written with `concat!` so no line-continuation can eat the space that makes
// a context line a context line.
const PATCH: &str = concat!(
    "diff --git a/a.txt b/a.txt\n",
    "--- a/a.txt\n",
    "+++ b/a.txt\n",
    "@@ -1 +1,2 @@\n",
    " one\n",
    "+two\n",
);

#[test]
fn apply_cached_stages_a_patch_and_reverse_takes_it_back() {
    let fixture = committed_file("a.txt", "one\n");
    let repo = fixture.repo();

    repo.apply_cached(PATCH, false).expect("apply to the index");

    let snapshot = repo.status().unwrap();
    let staged = entry(&snapshot, "a.txt");
    assert_eq!(staged.xy.0, 'M', "index side: {staged:?}");
    assert!(
        fixture
            .git(&["diff", "--cached", "--", "a.txt"])
            .contains("+two")
    );

    repo.apply_cached(PATCH, true)
        .expect("reverse from the index");
    assert!(
        repo.status().unwrap().entries.is_empty(),
        "reverse should leave the index identical to HEAD"
    );

    // The same patch against the working tree, then back out again.
    repo.apply_worktree(PATCH, false)
        .expect("apply to worktree");
    assert_eq!(fixture.read("a.txt"), "one\ntwo\n");
    repo.apply_worktree(PATCH, true)
        .expect("reverse from worktree");
    assert_eq!(fixture.read("a.txt"), "one\n");
}

#[test]
fn a_patch_that_does_not_apply_leaves_the_index_untouched() {
    let fixture = committed_file("a.txt", "one\n");
    let repo = fixture.repo();

    let bad = concat!(
        "diff --git a/a.txt b/a.txt\n",
        "--- a/a.txt\n",
        "+++ b/a.txt\n",
        "@@ -1 +1,2 @@\n",
        " nope\n",
        "+two\n",
    );

    let err = repo
        .apply_cached(bad, false)
        .expect_err("a mismatched patch must fail");
    assert!(
        !err.to_string().is_empty(),
        "the git error should explain the failure"
    );
    assert!(
        repo.status().unwrap().entries.is_empty(),
        "a failed --check must not leave a partial application"
    );
    assert!(fixture.git(&["diff", "--cached", "--name-only"]).is_empty());
}

#[test]
fn jobs_run_a_stage_on_the_worker_thread() {
    let fixture = committed_file("a.txt", "one\n");
    fixture.write("a.txt", "one\ntwo\n");

    let repo = fixture.repo();
    let mut jobs = Jobs::new(repo.clone());

    let id = jobs.submit(Op::Stage(paths(&["a.txt"])));
    assert_eq!(jobs.log()[0].id, id);
    assert_eq!(jobs.log()[0].state, JobState::Queued);
    assert!(jobs.busy());

    let mut saw_running = false;
    let mut observed = None;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let finished = jobs.pump();
        saw_running |= jobs
            .log()
            .iter()
            .any(|job| job.id == id && job.state == JobState::Running);
        if let Some(outcome) = finished.into_iter().find(|outcome| outcome.id == id) {
            observed = Some(outcome);
            break;
        }
        sleep(Duration::from_millis(10));
    }

    let outcome = observed.expect("the stage job should finish within 10s");
    assert_eq!(outcome.result.as_deref(), Ok("staged 1 file"));
    assert!(saw_running, "the log should have shown the job running");

    let logged = jobs
        .log()
        .iter()
        .find(|job| job.id == id)
        .expect("job should be in the log");
    assert_eq!(logged.state, JobState::Done { ok: true });
    assert_eq!(logged.detail, "staged 1 file");

    assert!(!jobs.busy());
    assert!(jobs.running().is_none());
    assert!(
        entry(&repo.status().unwrap(), "a.txt").staged(),
        "the index should contain the staged change"
    );
}

#[test]
fn cancel_pending_drops_queued_jobs_before_they_run() {
    let fixture = committed_file("a.txt", "one\n");
    fixture.write("a.txt", "one\ntwo\n");
    fixture.write("b.txt", "keep\n");
    fixture.git(&["add", "b.txt"]);
    fixture.git(&["commit", "-m", "second"]);
    fixture.write("b.txt", "keep\nmore\n");

    let repo = fixture.repo();
    let mut jobs = Jobs::new(repo.clone());

    let first = jobs.submit(Op::Stage(paths(&["a.txt"])));
    let second = jobs.submit(Op::Stage(paths(&["b.txt"])));
    // Hand the first op to the worker, then cancel before it can finish: the
    // queue is drained, the running job is deliberately left alone.
    jobs.pump();
    assert_eq!(jobs.cancel_pending(), 1);

    let mut ran_second = false;
    let mut first_done = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !(first_done && !jobs.busy()) {
        for outcome in jobs.pump() {
            if outcome.id == second {
                ran_second = true;
            }
            if outcome.id == first {
                first_done = true;
            }
        }
        sleep(Duration::from_millis(10));
    }
    assert!(first_done, "the running job should still finish");

    let logged = jobs
        .log()
        .iter()
        .find(|job| job.id == second)
        .expect("cancelled job stays in the log");
    assert_eq!(logged.state, JobState::Cancelled);
    assert!(!ran_second, "a cancelled job must never run");

    let snapshot = repo.status().unwrap();
    assert!(entry(&snapshot, "a.txt").staged());
    assert!(
        !entry(&snapshot, "b.txt").staged(),
        "the cancelled stage must not have touched b.txt"
    );
    assert_eq!(fixture.read("b.txt"), "keep\nmore\n");
}

#[test]
fn watcher_reports_worktree_changes() {
    let fixture = Fixture::new();
    let watcher = Watcher::new(&fixture.root).expect("watcher should be created");

    // Drain anything the fixture setup produced before watching for our write.
    while watcher.changed() {}

    fixture.write("watched.txt", "one\n");

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut seen = false;
    while Instant::now() < deadline {
        if watcher.changed() {
            seen = true;
            break;
        }
        sleep(Duration::from_millis(20));
    }
    assert!(seen, "the watcher should notice a new file within 3s");

    // Events from the previous write may still be in flight.
    sleep(Duration::from_millis(100));
    while watcher.changed() {}

    // Churn under `.git/objects/` is git's own bookkeeping: it must be filtered
    // out (no refresh loop) and must never panic the callback.
    let noise = fixture.root.join(".git/objects/info");
    fs::create_dir_all(&noise).expect("could not create noise dir");
    fs::write(noise.join("noise.txt"), "x\n").expect("could not write noise file");
    sleep(Duration::from_millis(300));
    assert!(
        !watcher.changed(),
        "writes under .git/objects must not trigger a refresh"
    );
}
