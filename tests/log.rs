//! History and inspector tests: `git log` parsing, paging, filters and the
//! `--numstat` details the inspector shows.
//!
//! Like `tests/writes.rs`, every repository test builds a real repository under
//! `tempfile::tempdir()` and drives the real `git` binary with the host's git
//! config switched off, so a global `commit.gpgsign`, `log.date` or
//! `init.defaultBranch` cannot change the result.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use git_diff::git::Repo;
use git_diff::git::log::{self, Commit, FileStat, LogFilter, PAGE_SIZE, ParseError};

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
        git(&root, "git-diff tests", &["init", "-q", "-b", "main"]);
        git(
            &root,
            "git-diff tests",
            &["config", "user.name", "git-diff tests"],
        );
        git(
            &root,
            "git-diff tests",
            &["config", "user.email", "tests@localhost"],
        );
        Self { _temp: temp, root }
    }

    fn repo(&self) -> Repo {
        Repo::discover(&self.root).expect("fixture should be a repository")
    }

    fn write(&self, relative: &str, contents: &str) {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("could not create directory");
        }
        fs::write(path, contents).expect("could not write file");
    }

    fn write_bytes(&self, relative: &str, contents: &[u8]) {
        fs::write(self.root.join(relative), contents).expect("could not write file");
    }

    /// Run git in the fixture and return stdout (panics on failure).
    fn git(&self, args: &[&str]) -> String {
        git(&self.root, "git-diff tests", args)
    }

    /// Stage everything, commit it as `author`, and return the full oid.
    fn commit(&self, message: &str) -> String {
        self.commit_as("git-diff tests", message)
    }

    fn commit_as(&self, author: &str, message: &str) -> String {
        git(&self.root, author, &["add", "-A"]);
        git(&self.root, author, &["commit", "-q", "-m", message]);
        git(&self.root, author, &["rev-parse", "HEAD"])
            .trim()
            .to_owned()
    }
}

fn git(cwd: &Path, author: &str, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", author)
        .env("GIT_AUTHOR_EMAIL", "tests@localhost")
        .env("GIT_COMMITTER_NAME", author)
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

fn file<'a>(files: &'a [FileStat], path: &str) -> &'a FileStat {
    files
        .iter()
        .find(|file| file.path == path)
        .unwrap_or_else(|| panic!("{path} missing from the detail: {files:?}"))
}

/// Two records: a decorated tip and a merge with a multi-line body, written the
/// way `git log --format=` produces them (`\x1e` prefix, `\x1f` fields, a
/// newline after each record).
const TWO_RECORDS: &[u8] = b"\x1e1111111111111111111111111111111111111111\x1f2222222222222222222222222222222222222222\x1fAlice\x1falice@example.com\x1f1700000000\x1fFirst commit\x1f\x1fHEAD -> main, tag: v1.0\n\
\x1e3333333333333333333333333333333333333333\x1f4444444444444444444444444444444444444444 5555555555555555555555555555555555555555\x1fBob\x1fbob@example.com\x1f1700000100\x1fMerge the branch\x1fBody line one.\n\nBody line two.\n\n\n\x1f\n";

#[test]
fn parse_reads_two_records_with_parents_body_and_refs() {
    let commits = log::parse(TWO_RECORDS).expect("the hand-written records should parse");
    assert_eq!(commits.len(), 2, "both records must be found: {commits:?}");

    let first = &commits[0];
    assert_eq!(first.oid, "1".repeat(40));
    assert_eq!(first.parents, ["2".repeat(40)]);
    assert_eq!(first.author, "Alice");
    assert_eq!(first.email, "alice@example.com");
    assert_eq!(first.time, 1_700_000_000);
    assert_eq!(first.subject, "First commit");
    assert_eq!(first.body, "", "an empty body must stay empty");
    assert_eq!(first.refs, ["HEAD -> main", "tag: v1.0"]);
    assert!(first.is_head());

    let second = &commits[1];
    assert_eq!(second.oid, "3".repeat(40));
    assert_eq!(second.parents, ["4".repeat(40), "5".repeat(40)]);
    assert_eq!(second.author, "Bob");
    assert_eq!(second.email, "bob@example.com");
    assert_eq!(second.time, 1_700_000_100);
    assert_eq!(second.subject, "Merge the branch");
    assert_eq!(
        second.body, "Body line one.\n\nBody line two.",
        "inner newlines stay, trailing blank lines go"
    );
    assert!(
        second.refs.is_empty(),
        "no decoration must parse to no refs: {:?}",
        second.refs
    );
    assert!(!second.is_head());
}

#[test]
fn parse_root_commit_has_no_parents() {
    let raw = b"\x1eabc1234\x1f\x1fRoot Author\x1froot@example.com\x1f0\x1froot commit\x1f\x1f\n";
    let commits = log::parse(raw).expect("a root record should parse");
    assert_eq!(commits.len(), 1);
    assert!(
        commits[0].parents.is_empty(),
        "a root commit has no parents: {:?}",
        commits[0]
    );
    assert!(commits[0].refs.is_empty());
    assert_eq!(commits[0].short(), "abc1234");
}

#[test]
fn parse_empty_input_is_no_commits() {
    assert!(log::parse(b"").expect("empty input").is_empty());
    assert!(
        log::parse(b"\n").expect("a stray newline").is_empty(),
        "separator whitespace is not a record"
    );
}

#[test]
fn parse_rejects_truncated_records_without_panicking() {
    // Missing field separators: what a wrong `--format` would look like.
    let truncated = b"\x1eoid\x1fonly-one-separator\n";
    match log::parse(truncated) {
        Err(ParseError::BadRecord(reason)) => {
            assert_eq!(reason, "field separators", "reason should name the shape")
        }
        other => panic!("a truncated record must be a parse error, got {other:?}"),
    }

    // Garbage with no record separator at all.
    assert!(
        matches!(
            log::parse(b"not a git log at all"),
            Err(ParseError::BadRecord(_))
        ),
        "garbage must be an error, not an empty history"
    );

    // Eight fields, but `%at` is not a number.
    let bad_time =
        b"\x1eoid\x1fparent\x1fAuthor\x1fauthor@example.com\x1fyesterday\x1fsubject\x1f\x1f\n";
    match log::parse(bad_time) {
        Err(ParseError::BadRecord(reason)) => assert_eq!(reason, "time"),
        other => panic!("a malformed timestamp must be BadRecord(\"time\"), got {other:?}"),
    }

    // Non-UTF-8 bytes inside a field.
    let not_utf8 = b"\x1eoid\x1f\x1fAuthor\x1fauthor@example.com\x1f0\x1f\xff\x1f\x1f\n";
    assert!(matches!(log::parse(not_utf8), Err(ParseError::Utf8)));
}

#[test]
fn log_pages_newest_first_and_reports_more() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.commit("one");
    fixture.write("a.txt", "one\ntwo\n");
    fixture.commit("two");
    fixture.write("a.txt", "one\ntwo\nthree\n");
    fixture.commit("three");

    let repo = fixture.repo();
    let all = repo
        .log(0, PAGE_SIZE, &LogFilter::default())
        .expect("full page");
    assert_eq!(PAGE_SIZE, 200);
    assert_eq!(
        all.commits
            .iter()
            .map(|commit| commit.subject.as_str())
            .collect::<Vec<_>>(),
        ["three", "two", "one"],
        "history must be newest first"
    );
    assert!(!all.has_more, "three commits fit in one page");
    assert!(all.commits[0].is_head(), "the tip carries the HEAD ref");

    let first_page = repo.log(0, 2, &LogFilter::default()).expect("page one");
    assert_eq!(first_page.commits.len(), 2);
    assert!(
        first_page.has_more,
        "one more commit waits beyond this page"
    );

    let second_page = repo.log(1, 2, &LogFilter::default()).expect("page two");
    assert_eq!(
        second_page.commits[0].oid, all.commits[1].oid,
        "skip = 1 must continue exactly where the previous page stopped"
    );
    assert_eq!(second_page.commits.len(), 2);
    assert!(!second_page.has_more);

    let past_end = repo.log(99, 2, &LogFilter::default()).expect("past end");
    assert!(past_end.commits.is_empty());
    assert!(!past_end.has_more);
}

#[test]
fn log_on_an_unborn_branch_is_an_empty_page() {
    // `git log` fails outright on a branch without commits; an empty history is
    // an answer, so it must not surface as an error.
    let fixture = Fixture::new();
    let page = fixture
        .repo()
        .log(0, PAGE_SIZE, &LogFilter::default())
        .expect("an unborn branch has no history, which is not an error");
    assert!(page.commits.is_empty());
    assert!(!page.has_more);
}

#[test]
fn log_filters_by_grep_author_and_path() {
    let fixture = Fixture::new();
    fixture.write("alpha.txt", "a\n");
    fixture.commit_as("Alice", "initial alpha");
    fixture.write("beta.txt", "b\n");
    fixture.commit_as("Bob", "add beta");
    fixture.write("alpha.txt", "a\nmore\n");
    fixture.commit_as("Alice", "touch alpha again");

    let repo = fixture.repo();
    let subjects = |filter: &LogFilter| {
        repo.log(0, PAGE_SIZE, filter)
            .expect("filtered log")
            .commits
            .iter()
            .map(|commit| commit.subject.clone())
            .collect::<Vec<_>>()
    };

    assert_eq!(
        subjects(&LogFilter {
            author: Some("Alice".to_owned()),
            ..LogFilter::new()
        }),
        ["touch alpha again", "initial alpha"]
    );
    assert_eq!(
        subjects(&LogFilter {
            author: Some("Bob".to_owned()),
            ..LogFilter::new()
        }),
        ["add beta"]
    );
    assert_eq!(
        subjects(&LogFilter {
            grep: Some("beta".to_owned()),
            ..LogFilter::new()
        }),
        ["add beta"]
    );
    assert_eq!(
        subjects(&LogFilter {
            path: Some("beta.txt".to_owned()),
            ..LogFilter::new()
        }),
        ["add beta"],
        "a path filter only yields commits touching that path"
    );
    assert_eq!(
        subjects(&LogFilter {
            pickaxe: Some("more".to_owned()),
            ..LogFilter::new()
        }),
        ["touch alpha again"],
        "the pickaxe finds the commit that changed the count of `more`"
    );
    assert_eq!(
        subjects(&LogFilter {
            author: Some("Alice".to_owned()),
            path: Some("alpha.txt".to_owned()),
            ..LogFilter::new()
        }),
        ["touch alpha again", "initial alpha"],
        "filters combine"
    );

    // An empty pattern must not become `--author=`, which matches nothing.
    assert!(LogFilter::new().is_empty());
    assert!(
        LogFilter {
            author: Some(String::new()),
            ..LogFilter::new()
        }
        .is_empty()
    );
    assert_eq!(subjects(&LogFilter::default()).len(), 3);
    assert_eq!(
        subjects(&LogFilter {
            author: Some(String::new()),
            grep: Some(String::new()),
            path: None,
            pickaxe: Some(String::new()),
            ..LogFilter::new()
        })
        .len(),
        3,
        "empty filter values must be treated as unset"
    );
}

#[test]
fn blame_names_the_commit_behind_every_line() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\ntwo\n");
    let first = fixture.commit("initial");
    fixture.write("a.txt", "one\nchanged\n");
    let second = fixture.commit_as("Second Author", "second");

    let lines = fixture.repo().blame("a.txt").expect("blame should work");
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].line, 1);
    assert_eq!(lines[0].oid, first);
    assert_eq!(lines[0].text, "one");
    assert_eq!(lines[1].line, 2);
    assert_eq!(lines[1].oid, second);
    assert_eq!(lines[1].author, "Second Author");
    assert_eq!(lines[1].summary, "second");
    assert_eq!(lines[1].text, "changed");
}

#[test]
fn commit_detail_reports_numstat_for_text_binary_and_rename() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\ntwo\nthree\n");
    fixture.commit("initial");

    // One modified text file and one brand-new binary file (a NUL makes it
    // binary; three bytes is enough), so the two numstat shapes appear in the
    // same commit.
    fixture.write("a.txt", "one\nTWO\nthree\nfour\n");
    fixture.write_bytes("bin.dat", b"x\x00y");
    let second = fixture.commit("second: text and binary");

    let repo = fixture.repo();
    let detail = repo.commit_detail(&second).expect("detail of the tip");
    assert_eq!(detail.commit.oid, second);
    assert_eq!(detail.commit.subject, "second: text and binary");
    assert_eq!(detail.files.len(), 2);

    let text = file(&detail.files, "a.txt");
    assert_eq!((text.insertions, text.deletions), (2, 1), "{text:?}");
    assert!(!text.binary);
    assert_eq!(text.old_path, None);

    let binary = file(&detail.files, "bin.dat");
    assert!(
        binary.binary,
        "a file with a NUL byte is binary: {binary:?}"
    );
    assert_eq!((binary.insertions, binary.deletions), (0, 0));

    assert_eq!(detail.insertions, 2, "totals are the sum over files");
    assert_eq!(detail.deletions, 1);
    assert_eq!(
        detail.insertions,
        detail.files.iter().map(|file| file.insertions).sum::<u64>()
    );
    assert_eq!(
        detail.deletions,
        detail.files.iter().map(|file| file.deletions).sum::<u64>()
    );

    // A pure rename is one entry whose path is the new name.
    fixture.git(&["mv", "a.txt", "c.txt"]);
    let renamed = fixture.commit("rename a to c");
    let detail = repo.commit_detail(&renamed).expect("detail of the rename");
    assert_eq!(detail.files.len(), 1, "{:?}", detail.files);
    let moved = &detail.files[0];
    assert_eq!(moved.path, "c.txt");
    assert_eq!(moved.old_path.as_deref(), Some("a.txt"));
    assert!(!moved.binary);
    assert_eq!((moved.insertions, moved.deletions), (0, 0));
    assert_eq!((detail.insertions, detail.deletions), (0, 0));
}

#[test]
fn head_refs_and_short_oids() {
    let fixture = Fixture::new();
    fixture.write("a.txt", "one\n");
    fixture.commit("one");
    fixture.write("a.txt", "one\ntwo\n");
    fixture.commit("two");

    let page = fixture
        .repo()
        .log(0, PAGE_SIZE, &LogFilter::default())
        .expect("history");
    assert!(page.commits[0].is_head(), "{:?}", page.commits[0].refs);
    assert!(!page.commits[1].is_head(), "{:?}", page.commits[1].refs);
    assert_eq!(page.commits[0].short().len(), 7);
    assert!(page.commits[0].oid.starts_with(page.commits[0].short()));

    let decorated = Commit {
        oid: "abcdef0123456789".to_owned(),
        refs: vec!["HEAD".to_owned()],
        ..Commit::default()
    };
    assert_eq!(decorated.short(), "abcdef0");
    assert!(decorated.is_head(), "detached HEAD decorates as plain HEAD");

    let branch = Commit {
        refs: vec!["tag: v1.0".to_owned(), "HEAD -> main".to_owned()],
        ..Commit::default()
    };
    assert!(
        branch.is_head(),
        "a checked-out branch decorates as HEAD -> x"
    );

    let remote = Commit {
        refs: vec!["origin/main".to_owned(), "tag: v1".to_owned()],
        ..Commit::default()
    };
    assert!(!remote.is_head());

    let short = Commit {
        oid: "abc".to_owned(),
        ..Commit::default()
    };
    assert_eq!(short.short(), "abc", "a shorter oid is returned whole");
}

#[cfg(unix)]
#[test]
fn commit_detail_renders_a_non_utf8_path_lossily() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let fixture = Fixture::new();
    let name = OsStr::from_bytes(b"bad\xffname.txt");
    fs::write(fixture.root.join(name), "one\n").expect("could not write the odd file");
    let oid = fixture.commit("non utf8 path");

    let detail = fixture
        .repo()
        .commit_detail(&oid)
        .expect("a non-UTF-8 path must not fail the detail");
    assert_eq!(detail.files.len(), 1);
    let file = &detail.files[0];
    assert!(
        file.path.contains('\u{fffd}'),
        "the replacement character should stand in for the bad byte: {:?}",
        file.path
    );
    assert_eq!((file.insertions, file.deletions), (1, 0));
    assert!(!file.binary);
}
