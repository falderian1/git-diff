//! Sync tests: background `git fetch` / `pull` / `push` with streamed events.
//!
//! No test touches the network. Every remote is a bare repository on disk
//! reached through a `file://` URL, so the same transport code (a child
//! `git-upload-pack`, a `\r`-separated progress stream, git's own exit codes)
//! runs as it would against a server.
//!
//! The fixtures pin the settings that decide what these commands do
//! (`pull.rebase`, commit signing) in the repository's own config: [`Sync`]
//! spawns git itself, so it inherits the test process's environment and cannot
//! be handed a per-call `GIT_CONFIG_GLOBAL` the way the helper below can.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use git_diff::git::Repo;
use git_diff::git::sync::{Event, Kind, Request, Sync, classify, progress};

/// Generous by an order of magnitude: a `file://` remote answers at once, but a
/// loaded machine can make the first `git` in a fresh repository slow.
const TIMEOUT: Duration = Duration::from_secs(60);

struct Fixture {
    // Held so the temporary directory outlives the repositories inside it.
    _temp: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    /// A bare `remote.git` and two independent clones of it, `seed` and `work`.
    ///
    /// `work` is the repository under test; `seed` publishes the commits `work`
    /// is supposed to receive. They are never the same clone, so a fetch or a
    /// pull has something real to move.
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("could not create temp dir");
        let root = temp.path().to_path_buf();
        let remote = root.join("remote.git");
        fs::create_dir_all(&remote).expect("could not create remote dir");
        git(&remote, &["init", "--bare", "-q", "-b", "main"]);

        let fixture = Self { _temp: temp, root };
        for name in ["seed", "work"] {
            fixture.init_clone(name);
        }
        fixture
    }

    fn init_clone(&self, name: &str) -> PathBuf {
        let path = self.root.join(name);
        fs::create_dir_all(&path).expect("could not create clone dir");
        git(&path, &["init", "-q", "-b", "main"]);
        // An identity is required for commits, and `git pull` refuses to merge
        // without one. Repository-local, so a host config cannot interfere.
        git(&path, &["config", "user.name", "git-diff tests"]);
        git(&path, &["config", "user.email", "tests@localhost"]);
        // A global `pull.rebase = true` would silently turn the pull test into
        // a rebase; a global signing setup would make the push tests depend on
        // a key that does not exist.
        git(&path, &["config", "pull.rebase", "false"]);
        git(&path, &["config", "commit.gpgsign", "false"]);
        git(&path, &["config", "tag.gpgsign", "false"]);
        git(&path, &["remote", "add", "origin", &self.url()]);
        path
    }

    fn url(&self) -> String {
        format!("file://{}", self.root.join("remote.git").display())
    }

    fn remote(&self) -> PathBuf {
        self.root.join("remote.git")
    }

    fn seed(&self) -> PathBuf {
        self.root.join("seed")
    }

    fn work(&self) -> PathBuf {
        self.root.join("work")
    }

    fn repo(&self) -> Repo {
        Repo::discover(&self.work()).expect("fixture should be a repository")
    }

    /// Commit `contents` as `relative` in `clone`.
    fn commit(&self, clone: &Path, relative: &str, contents: &str, message: &str) {
        let path = clone.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("could not create directory");
        }
        fs::write(&path, contents).expect("could not write file");
        git(clone, &["add", relative]);
        git(clone, &["commit", "-q", "-m", message]);
    }

    fn read(&self, clone: &Path, relative: &str) -> String {
        fs::read_to_string(clone.join(relative)).expect("could not read file")
    }
}

/// Run git in `cwd` and return stdout (panics on failure).
///
/// The host's git configuration is removed so a global `init.defaultBranch`,
/// `core.autocrlf` or hook path cannot change what these tests build.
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
        "`git {}` in {} failed: {}",
        args.join(" "),
        cwd.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Start `request` in the fixture and wait for it to finish.
fn run(fixture: &Fixture, request: Request) -> (Vec<Event>, Result<String, String>) {
    let repo = fixture.repo();
    let mut sync = Sync::start(&repo, request).expect("could not start the job");
    let events = sync.wait(TIMEOUT);
    assert!(!sync.running(), "wait returned with the job still running");
    let finished = events
        .iter()
        .find_map(|event| match event {
            Event::Finished(result) => Some(result.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no Finished event in {events:?}"));
    (events, finished)
}

fn messages(events: &[Event]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Message(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn fetch_brings_a_new_remote_branch_into_the_clone() {
    let fixture = Fixture::new();

    // Published from the other clone *after* `work` exists, so the fetch has a
    // ref to discover rather than one it already has.
    fixture.commit(&fixture.seed(), "a.txt", "one\n", "initial");
    git(&fixture.seed(), &["push", "-q", "origin", "main"]);

    let repo = fixture.repo();
    let mut sync =
        Sync::start(&repo, Request::new(Kind::Fetch).with_remote("origin")).expect("spawn");
    assert!(sync.running(), "a started job must report Running");
    assert_eq!(sync.label(), "fetch origin");
    assert_eq!(sync.request().kind, Kind::Fetch);

    let events = sync.wait(TIMEOUT);
    assert!(!sync.running(), "Finished was delivered, the job is over");

    let finished = events
        .iter()
        .find_map(|event| match event {
            Event::Finished(result) => Some(result.clone()),
            _ => None,
        })
        .expect("no Finished event");
    let sentence = finished.expect("a fetch of an existing remote must succeed");
    assert_eq!(
        sentence,
        format!(
            "fetch finished → From {}",
            fixture.url().trim_end_matches(".git")
        )
    );

    let remote_refs = git(&fixture.work(), &["branch", "-r"]);
    assert!(
        remote_refs.contains("origin/main"),
        "origin/main missing from `git branch -r`: {remote_refs}"
    );
    assert!(
        messages(&events)
            .iter()
            .any(|line| line.contains("new branch")),
        "git's own `* [new branch]` line should reach the UI: {events:?}"
    );
}

#[test]
fn push_publishes_a_new_branch_and_sets_its_upstream() {
    let fixture = Fixture::new();
    fixture.commit(&fixture.work(), "a.txt", "one\n", "initial");
    git(&fixture.work(), &["checkout", "-q", "-b", "topic"]);
    fixture.commit(&fixture.work(), "b.txt", "two\n", "topic commit");

    let mut request = Request::new(Kind::Push)
        .with_remote("origin")
        .with_branch("topic");
    request.set_upstream = true;

    let (events, finished) = run(&fixture, request);

    let sentence = finished.expect("pushing a new branch with -u must succeed");
    assert_eq!(sentence, format!("pushed → To {}", fixture.url()));
    assert!(
        messages(&events)
            .iter()
            .any(|line| line.contains("new branch")),
        "the push's ref summary should reach the UI: {events:?}"
    );

    // The bare repository now has the branch ...
    let published = git(&fixture.remote(), &["rev-parse", "--verify", "topic"]);
    assert_eq!(published.len(), 41, "unexpected oid: {published:?}");
    // ... and the local branch tracks it.
    let upstream = git(
        &fixture.work(),
        &["rev-parse", "--abbrev-ref", "topic@{upstream}"],
    );
    assert_eq!(upstream.trim(), "origin/topic");
}

#[test]
fn force_with_lease_pushes_rewritten_history() {
    let fixture = Fixture::new();
    fixture.commit(&fixture.work(), "a.txt", "one\n", "initial");
    git(&fixture.work(), &["push", "-q", "-u", "origin", "main"]);
    git(
        &fixture.work(),
        &["commit", "-q", "--amend", "-m", "initial, amended"],
    );

    let mut request = Request::new(Kind::Push)
        .with_remote("origin")
        .with_branch("main");
    request.force_lease = true;

    let (_, finished) = run(&fixture, request);
    assert_eq!(finished, Ok(format!("pushed → To {}", fixture.url())));

    assert_eq!(
        git(&fixture.work(), &["rev-parse", "main"]),
        git(&fixture.remote(), &["rev-parse", "main"]),
    );
}

#[test]
fn pull_fast_forwards_the_clone() {
    let fixture = Fixture::new();
    fixture.commit(&fixture.work(), "a.txt", "one\n", "initial");
    git(&fixture.work(), &["push", "-q", "-u", "origin", "main"]);

    // The other clone makes and publishes its own commit.
    git(&fixture.seed(), &["fetch", "-q", "origin"]);
    git(
        &fixture.seed(),
        &["checkout", "-q", "-b", "main", "origin/main"],
    );
    fixture.commit(&fixture.seed(), "a.txt", "one\ntwo\n", "second");
    git(&fixture.seed(), &["push", "-q", "origin", "main"]);

    let before = git(&fixture.work(), &["rev-parse", "HEAD"]);
    let request = Request::new(Kind::Pull)
        .with_remote("origin")
        .with_branch("main");
    let (events, finished) = run(&fixture, request);

    let sentence = finished.expect("a fast-forward pull must succeed");
    assert!(sentence.starts_with("pulled → From "), "{sentence:?}");
    assert!(
        messages(&events)
            .iter()
            .any(|line| line.contains("Fast-forward") || line.contains("->")),
        "the pull should report what it moved: {events:?}"
    );

    let after = git(&fixture.work(), &["rev-parse", "HEAD"]);
    assert_ne!(before, after);
    assert_eq!(after, git(&fixture.seed(), &["rev-parse", "HEAD"]));
    assert_eq!(fixture.read(&fixture.work(), "a.txt"), "one\ntwo\n");
}

#[test]
fn a_rejected_push_fails_with_gits_reason() {
    let fixture = Fixture::new();
    fixture.commit(&fixture.work(), "a.txt", "one\n", "initial");
    git(&fixture.work(), &["push", "-q", "-u", "origin", "main"]);

    // The remote moves on without `work` ...
    git(&fixture.seed(), &["fetch", "-q", "origin"]);
    git(
        &fixture.seed(),
        &["checkout", "-q", "-b", "main", "origin/main"],
    );
    fixture.commit(&fixture.seed(), "a.txt", "theirs\n", "theirs");
    git(&fixture.seed(), &["push", "-q", "origin", "main"]);

    // ... and `work` commits on top of the old tip, so the push cannot be a
    // fast-forward and must not be forced.
    fixture.commit(&fixture.work(), "b.txt", "mine\n", "mine");

    let (_, finished) = run(
        &fixture,
        Request::new(Kind::Push)
            .with_remote("origin")
            .with_branch("main"),
    );

    let error = finished.expect_err("a non-fast-forward push must fail");
    assert!(
        error.starts_with("push origin main: "),
        "the sentence should name the job: {error:?}"
    );
    assert!(
        error.to_lowercase().contains("rejected"),
        "the rejection should be quoted from git: {error:?}"
    );
}

#[test]
fn progress_lines_are_shortened_for_the_status_line() {
    // Real shapes, as git prints them under LC_ALL=C.
    assert_eq!(
        progress("Receiving objects:  42% (42/100), 1.2 MiB | 900 KiB/s").as_deref(),
        Some("receiving objects 42%")
    );
    assert_eq!(
        progress("Receiving objects: 100% (42/42), 7.63 MiB | 29.06 MiB/s, done.").as_deref(),
        Some("receiving objects 100%")
    );
    assert_eq!(
        progress("Resolving deltas: 100% (5/5), done.").as_deref(),
        Some("resolving deltas 100%")
    );
    assert_eq!(
        progress("Writing objects:   3% (1/34)").as_deref(),
        Some("writing objects 3%")
    );
    assert_eq!(
        progress("Counting objects: 100% (42/42), done.").as_deref(),
        Some("counting objects 100%")
    );
    assert_eq!(
        progress("Unpacking objects: 100% (42/42), done.").as_deref(),
        Some("unpacking objects 100%")
    );

    // Not progress: a phase that finished without a percentage, and git's
    // summary lines.
    assert_eq!(progress("Enumerating objects: 42, done."), None);
    assert_eq!(progress("Total 42 (delta 0), reused 0 (delta 0)"), None);
    assert_eq!(progress(""), None);

    assert_eq!(
        classify("remote: Enumerating objects: 5, done."),
        Some(Event::Message("Enumerating objects: 5, done.".to_owned()))
    );
    assert_eq!(
        classify("To /tmp/x.git"),
        Some(Event::Message("To /tmp/x.git".to_owned()))
    );
    assert_eq!(classify(""), None);
    assert_eq!(classify("   "), None);
    assert_eq!(
        classify("Receiving objects:  42% (42/100), 1.2 MiB | 900 KiB/s"),
        Some(Event::Progress("receiving objects 42%".to_owned()))
    );
}

#[test]
fn classify_handles_carriage_returns() {
    // A `\r`-separated progress update is split by the reader, but a caller
    // holding a whole raw line must still be classified correctly.
    assert_eq!(
        classify("Resolving deltas: 100% (5/5), done.\r"),
        Some(Event::Progress("resolving deltas 100%".to_owned()))
    );
    assert_eq!(
        classify("Counting objects:   2% (1/42)\r"),
        Some(Event::Progress("counting objects 2%".to_owned()))
    );
    assert_eq!(
        classify("From /tmp/x.git\r"),
        Some(Event::Message("From /tmp/x.git".to_owned()))
    );
    assert_eq!(classify("remote: \r"), None);
}

#[test]
fn argv_is_exact() {
    assert_eq!(Request::new(Kind::Fetch).argv(), vec!["fetch"]);
    assert_eq!(Request::new(Kind::Fetch).label(), "fetch");

    let mut fetch = Request::new(Kind::Fetch).with_remote("origin");
    fetch.prune = true;
    fetch.tags = true;
    assert_eq!(
        fetch.argv(),
        vec!["fetch", "--prune", "--tags", "origin"],
        "flags come before the remote"
    );
    assert_eq!(fetch.label(), "fetch origin --prune --tags");

    let mut push = Request::new(Kind::Push)
        .with_remote("origin")
        .with_branch("main");
    push.force_lease = true;
    push.set_upstream = true;
    assert_eq!(
        push.argv(),
        vec![
            "push",
            "--force-with-lease",
            "--set-upstream",
            "origin",
            "main",
        ]
    );
    assert_eq!(
        push.label(),
        "push origin main --force-with-lease --set-upstream"
    );

    let pull = Request::new(Kind::Pull)
        .with_remote("origin")
        .with_branch("main");
    assert_eq!(pull.argv(), vec!["pull", "origin", "main"]);
    assert_eq!(pull.label(), "pull origin main");

    // `pull`/`push` read the first positional as the *remote*, so a branch on
    // its own is not passed: git would look for a remote called `main`.
    assert_eq!(
        Request::new(Kind::Pull).with_branch("main").argv(),
        vec!["pull"]
    );
    assert_eq!(
        Request::new(Kind::Push).with_branch("main").argv(),
        vec!["push"]
    );

    // A fetch takes no refspec here: the job updates every branch.
    assert_eq!(
        Request::new(Kind::Fetch)
            .with_remote("origin")
            .with_branch("main")
            .argv(),
        vec!["fetch", "origin"]
    );

    // Tags are the one flag `pull` gets: it maps onto fetch's own `--tags`.
    let mut tagged = Request::new(Kind::Pull).with_remote("origin");
    tagged.tags = true;
    assert_eq!(tagged.argv(), vec!["pull", "--tags", "origin"]);
}

#[test]
fn cancel_kills_a_blocked_fetch() {
    let fixture = Fixture::new();

    // Determinism without the network: the remote's `upload-pack` is replaced
    // by a script that never answers, so git blocks in the transport read the
    // way it would on a stalled connection. `remote.<name>.uploadpack` is
    // honoured for `file://` too, and it is repository-local config, so nothing
    // process-wide (PATH, GIT_SSH_COMMAND) has to be mutated and no other test
    // can be affected. A `sleep` cannot be awakened by SIGTERM, which is
    // exactly the case `cancel` has to handle.
    let hang = fixture.root.join("hang.sh");
    fs::write(&hang, "#!/bin/sh\nsleep 30\n").expect("could not write the hanging upload-pack");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&hang).expect("stat").permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&hang, permissions).expect("chmod");
    }
    git(
        &fixture.work(),
        &[
            "config",
            "remote.origin.uploadpack",
            &hang.display().to_string(),
        ],
    );

    let repo = fixture.repo();
    let mut sync = Sync::start(&repo, Request::new(Kind::Fetch).with_remote("origin"))
        .expect("could not start the fetch");
    // Give git time to reach the transport: cancelling a process that has not
    // started would not prove that a blocked read dies.
    std::thread::sleep(Duration::from_millis(300));
    assert!(sync.running());

    let started = Instant::now();
    sync.cancel();
    let events = sync.wait(Duration::from_secs(10));
    let elapsed = started.elapsed();

    assert!(
        elapsed < Duration::from_secs(2),
        "cancel took {elapsed:?}, SIGKILL should be immediate"
    );
    assert!(!sync.running());
    assert_eq!(
        events
            .iter()
            .filter(|event| **event == Event::Cancelled)
            .count(),
        1,
        "exactly one Cancelled event: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::Finished(_))),
        "a cancelled job never reports Finished: {events:?}"
    );

    // Idempotent: nothing more to kill, nothing more to deliver.
    sync.cancel();
    assert!(sync.poll().is_empty());
    assert!(sync.wait(Duration::from_millis(50)).is_empty());
}

#[test]
fn wait_returns_after_finished_and_is_idempotent() {
    let fixture = Fixture::new();
    fixture.commit(&fixture.work(), "a.txt", "one\n", "initial");
    git(&fixture.work(), &["push", "-q", "-u", "origin", "main"]);

    // Nothing new to fetch: git exits 0 silently, so the sentence has no
    // endpoint to append.
    let repo = fixture.repo();
    let mut sync = Sync::start(&repo, Request::new(Kind::Fetch).with_remote("origin"))
        .expect("could not start the fetch");

    let first = sync.wait(TIMEOUT);
    assert_eq!(
        first.last(),
        Some(&Event::Finished(Ok("fetch finished".to_owned())))
    );
    assert!(!sync.running());

    let started = Instant::now();
    let second = sync.wait(Duration::from_secs(5));
    assert!(second.is_empty(), "a finished job yields nothing more");
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(sync.poll().is_empty());
}

#[test]
fn start_rejects_option_shaped_names() {
    let fixture = Fixture::new();
    let repo = fixture.repo();

    let error = Sync::start(
        &repo,
        Request::new(Kind::Push).with_remote("--upload-pack=touch /tmp/pwned"),
    )
    .expect_err("a remote that looks like an option must be refused");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(error.to_string().contains("not a remote name"), "{error}");

    let error = Sync::start(
        &repo,
        Request::new(Kind::Push)
            .with_remote("origin")
            .with_branch("-f"),
    )
    .expect_err("a branch that looks like an option must be refused");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(error.to_string().contains("not a branch name"), "{error}");

    // Nothing was spawned: the bare remote still has no refs at all.
    let refs = git(&fixture.remote(), &["for-each-ref"]);
    assert!(refs.is_empty(), "a rejected request reached git: {refs}");
}
