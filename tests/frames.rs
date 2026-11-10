//! Frame snapshots.
//!
//! These build real repositories with the real `git` binary, render one frame
//! headlessly and compare it to a committed text golden. The frame carries no
//! style and no absolute paths, and the fixtures ignore the host's git config,
//! so the same golden holds on any machine and on the CI runner.
//!
//! A missing golden is a failure, never a silent pass: goldens are produced
//! explicitly with `UPDATE_FRAMES=1 cargo test` and committed, so a deleted or
//! never-generated golden cannot quietly turn these tests into no-ops.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use git_diff::cli::{Cli, ColorMode, Layout};
use git_diff::git::Repo;

struct Fixture {
    // Held so the temporary directory outlives the repository inside it.
    _temp: tempfile::TempDir,
    root: PathBuf,
}

fn git(cwd: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        // The fixture must not inherit the developer's git config: a global
        // `commit.gpgsign`, `core.hooksPath`, `core.autocrlf` or
        // `init.defaultBranch` would either break the fixture or make the
        // golden frame depend on whose machine ran the test.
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

fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("could not create directory");
    }
    fs::write(path, contents).expect("could not write fixture file");
}

/// One commit, then one path in each section: staged, staged+modified,
/// worktree-only, renamed, untracked.
fn busy_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    // A fixed directory name keeps the header (which shows the repo name)
    // identical across runs and machines.
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("could not create repo dir");

    git(&root, &["init", "-b", "main"]);
    write(&root, "README.md", "one\n");
    // Long enough that the aligned view (whole file) and stacked view (three
    // context lines) cannot possibly look the same.
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"demo\"\nedition = \"2021\"\nlicense = \"MIT\"\ndescription = \"demo crate\"\n\n[dependencies]\nserde = \"1\"\n",
    );
    write(&root, "src/lib.rs", "pub fn one() {}\n");
    write(&root, "notes.txt", "scratch\n");
    git(&root, &["add", "README.md", "Cargo.toml", "src/lib.rs"]);
    git(&root, &["commit", "-m", "initial"]);

    // Staged.
    write(&root, "README.md", "one\ntwo\n");
    git(&root, &["add", "README.md"]);

    // Staged, then modified again in the worktree ("MM").
    let staged = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\nlicense = \"MIT\"\ndescription = \"demo crate\"\n\n[dependencies]\nserde = \"1\"\n";
    write(&root, "Cargo.toml", staged);
    git(&root, &["add", "Cargo.toml"]);
    write(&root, "Cargo.toml", &staged.replace("0.1.0", "0.2.0"));

    // Staged rename.
    git(&root, &["mv", "src/lib.rs", "src/core.rs"]);

    Fixture { _temp: temp, root }
}

fn clean_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(&root).expect("could not create repo dir");
    git(&root, &["init", "-b", "main"]);
    write(&root, "README.md", "one\n");
    git(&root, &["add", "README.md"]);
    git(&root, &["commit", "-m", "initial"]);
    Fixture { _temp: temp, root }
}

fn render(root: &Path, keys: Option<&str>) -> String {
    let cli = Cli {
        path: root.to_path_buf(),
        frame: true,
        keys: keys.map(str::to_owned),
        layout: Layout::Flat,
        color: ColorMode::Never,
        no_syntax: false,
    };
    let repo = Repo::discover(root).expect("fixture should be a repository");
    git_diff::render_frame(&cli, repo).expect("frame should render")
}

fn assert_snapshot(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/frames")
        .join(name);

    let updating =
        std::env::var_os("UPDATE_FRAMES").is_some_and(|value| !value.is_empty() && value != "0");

    if updating {
        fs::create_dir_all(path.parent().expect("golden has a parent"))
            .expect("could not create frames dir");
        fs::write(&path, actual).expect("could not write golden frame");
        eprintln!("updated golden frame {}", path.display());
        return;
    }

    let expected = fs::read_to_string(&path).unwrap_or_else(|err| {
        panic!(
            "golden frame {} is missing ({}). Regenerate it with \
             `UPDATE_FRAMES=1 cargo test`, inspect the output, and commit it.",
            path.display(),
            err
        )
    });
    assert_eq!(
        expected, actual,
        "frame {name} changed; inspect it, then rerun with UPDATE_FRAMES=1"
    );
}

#[test]
fn busy_worktree_renders_every_section() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, None);

    assert!(frame.contains("Staged"), "missing Staged section:\n{frame}");
    assert!(
        frame.contains("Changes"),
        "missing Changes section:\n{frame}"
    );
    assert!(
        frame.contains("Untracked"),
        "missing Untracked section:\n{frame}"
    );
    assert!(
        frame.contains("src/core.rs"),
        "missing rename target:\n{frame}"
    );
    assert!(
        frame.contains("<- src/lib.rs"),
        "missing rename origin:\n{frame}"
    );
    assert!(
        frame.contains("notes.txt"),
        "missing untracked file:\n{frame}"
    );
    assert!(frame.contains("main"), "missing branch name:\n{frame}");

    // The Cargo.toml "MM" entry is rendered twice: once under Staged, once
    // under Changes (plus the footer, which echoes the selected path).
    assert!(
        frame.matches("Cargo.toml").count() >= 2,
        "an MM entry must appear in both sections:\n{frame}"
    );

    assert_snapshot("worktree_flat.txt", &frame);
}

#[test]
fn clean_worktree_renders_an_empty_state() {
    let fixture = clean_repo();
    let frame = render(&fixture.root, None);
    assert!(
        frame.contains("Working tree clean."),
        "wrong empty state:\n{frame}"
    );
    assert_snapshot("worktree_clean.txt", &frame);
}

#[test]
fn key_replay_moves_the_selection() {
    let fixture = busy_repo();
    let start = render(&fixture.root, None);
    let moved = render(&fixture.root, Some("j"));
    assert_ne!(start, moved, "`j` should move the selection");

    // The frame carries no colour, so selection is only observable through the
    // footer, which echoes the selected path.
    let footer = |frame: &str| frame.lines().last().unwrap_or_default().to_owned();
    assert_ne!(
        footer(&start),
        footer(&moved),
        "`j` must change the selected path in the footer"
    );
    assert!(
        !footer(&start).is_empty(),
        "the initial selection must be an entry, not a group header"
    );
}

#[test]
fn frame_never_leaks_absolute_paths() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, None);
    let temp = fixture
        .root
        .parent()
        .expect("repo lives in a temp dir")
        .to_string_lossy()
        .into_owned();
    assert!(
        !frame.contains(&temp),
        "frame contains the absolute path {temp}:\n{frame}"
    );
}

#[test]
fn diff_pane_shows_the_patch_for_the_selected_file() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("l"));

    assert!(
        frame.contains("Cargo.toml"),
        "missing file header:\n{frame}"
    );
    assert!(frame.contains("unstaged"), "missing side label:\n{frame}");
    assert!(frame.contains("@@ -"), "missing hunk header band:\n{frame}");
    assert!(
        frame.contains("- version = \"0.1.0\""),
        "missing removed line:\n{frame}"
    );
    assert!(
        frame.contains("+ version = \"0.2.0\""),
        "missing added line:\n{frame}"
    );
    assert_snapshot("diff_stacked.txt", &frame);
}

#[test]
fn every_layout_renders_the_same_hunk_differently() {
    let fixture = busy_repo();
    let stacked = render(&fixture.root, Some("l"));
    let split = render(&fixture.root, Some("l,|"));
    let aligned = render(&fixture.root, Some("l,|,|"));
    let back = render(&fixture.root, Some("l,|,|,|"));

    assert_ne!(stacked, split, "`|` should switch to the split layout");
    assert_ne!(split, aligned, "`|` should switch to the aligned layout");
    assert_eq!(stacked, back, "layouts should cycle back to stacked");

    assert!(split.contains("split"), "split layout not labelled");
    assert!(split.contains("│"), "split layout has no column divider");
    assert!(aligned.contains("aligned"), "aligned layout not labelled");

    // Aligned asks git for the whole file, so changes far outside the three
    // context lines show up too.
    assert!(
        aligned.contains("serde = \"1\""),
        "aligned view should include the whole file:\n{aligned}"
    );
    assert!(
        !stacked.contains("serde = \"1\""),
        "stacked view should stop after the context lines:\n{stacked}"
    );
    assert_snapshot("diff_split.txt", &split);
}

#[test]
fn search_jumps_to_a_matching_line() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("l,/,v,e,r,s,i,o,n,enter"));
    assert!(
        frame.contains("/version"),
        "search prompt not shown:\n{frame}"
    );
    assert!(
        frame.contains("row "),
        "search did not report a matching row:\n{frame}"
    );
}

#[test]
fn untracked_file_explains_why_there_is_no_diff() {
    let fixture = busy_repo();
    // `G` selects the last entry, which is the untracked file.
    let frame = render(&fixture.root, Some("G,l"));
    assert!(
        frame.contains("untracked file"),
        "untracked file needs an explanation, not a parser note:\n{frame}"
    );
    assert!(
        !frame.contains("no textual changes"),
        "the generic note is wrong for an untracked file:\n{frame}"
    );
}

#[test]
fn search_reports_when_nothing_matches() {
    let fixture = busy_repo();
    let frame = render(&fixture.root, Some("l,/,z,z,z,enter"));
    assert!(
        frame.contains("no match"),
        "a failed search must say so:\n{frame}"
    );
}
