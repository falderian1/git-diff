//! Budget checks from `PLAN.md`: a 100k-line file paints in under 250 ms and
//! scrolling holds 16 ms per frame.
//!
//! These are `#[ignore]`d because they measure wall-clock time, and a debug
//! build is an order of magnitude slower than the release binary users run.
//! Run them with:
//!
//! ```text
//! cargo test --release --locked --test perf -- --ignored --nocapture
//! ```

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use git_diff::app::App;
use git_diff::cli::{Cli, ColorMode};
use git_diff::diff::Layout as DiffLayout;
use git_diff::diff::view;
use git_diff::git::Repo;
use git_diff::syntax;
use ratatui::Terminal;
use ratatui::backend::TestBackend;

fn lines() -> usize {
    std::env::var("PERF_LINES")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(100_000)
}
const FIRST_PAINT: Duration = Duration::from_millis(250);
const PER_FRAME: Duration = Duration::from_millis(16);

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

fn body(version: usize) -> String {
    let mut text = String::with_capacity(lines() * 24);
    for line in 0..lines() {
        // Real-ish source, so the syntax pass has something to chew on.
        text.push_str(&format!("pub fn item_{line}() -> usize {{ {version} }}\n"));
    }
    text
}

fn big_repo() -> Fixture {
    let temp = tempfile::tempdir().expect("could not create temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(root.join("src")).expect("could not create repo dir");
    git(&root, &["init", "-b", "main"]);
    fs::write(root.join("src/big.rs"), body(1)).expect("could not write fixture");
    git(&root, &["add", "src/big.rs"]);
    git(&root, &["commit", "-m", "big"]);
    fs::write(root.join("src/big.rs"), body(2)).expect("could not rewrite fixture");
    Fixture { _temp: temp, root }
}

#[test]
#[ignore = "wall-clock budget; run with --release --ignored"]
fn first_paint_and_scrolling_stay_inside_the_budget() {
    let fixture = big_repo();
    let repo = Repo::discover(&fixture.root).expect("fixture should be a repository");

    let started = Instant::now();
    let patch = repo
        .diff("src/big.rs", false, 100_000)
        .expect("diff should work");
    let diff_done = started.elapsed();
    let model = view::build(&patch, DiffLayout::Split);
    let build_done = started.elapsed();
    let styles = syntax::PatchStyles::new(&patch, true);
    let first_paint = started.elapsed();
    println!(
        "git diff: {diff_done:?}  build: {:?}",
        build_done - diff_done
    );
    println!("first paint: {first_paint:?} ({} rows)", model.len());

    // Highlighting is lazy now, so the cost that matters is the first screenful
    // — the rows the user actually sees when the file opens.
    let visible = 40;
    let highlight_started = Instant::now();
    let mut painted = 0;
    for row in model.rows.iter().take(visible.min(model.rows.len())) {
        if let git_diff::diff::view::Row::Line { left, right } = row {
            for side in [left, right].into_iter().flatten() {
                let source = match side.kind {
                    git_diff::diff::unified::LineKind::Del => syntax::Source::Old,
                    _ => syntax::Source::New,
                };
                painted += styles.line(source, side.source.0, side.source.1).len();
            }
        }
    }
    println!(
        "first screenful: {:?} ({painted} styled segments)",
        highlight_started.elapsed()
    );

    let cli = Cli {
        path: fixture.root.clone(),
        frame: true,
        json: false,
        keys: None,
        color: Some(ColorMode::Never),
        no_syntax: false,
        config: None,
        no_config: true,
        repo: None,
        init: false,
        clone_url: None,
    };
    let mut app = App::new(repo, &cli).expect("app");
    app.diff_layout = DiffLayout::Split;
    app.load_diff("src/big.rs".to_owned(), false);

    let backend = TestBackend::new(120, 40);
    let mut terminal = Terminal::new(backend).expect("terminal");

    let mut frames = 0;
    let scroll_started = Instant::now();
    for _ in 0..60 {
        terminal
            .draw(|frame| git_diff::ui::layout::draw(frame, &mut app))
            .expect("draw");
        app.handle_key(ratatui::crossterm::event::KeyEvent::new(
            ratatui::crossterm::event::KeyCode::Char('j'),
            ratatui::crossterm::event::KeyModifiers::NONE,
        ));
        frames += 1;
    }
    let per_frame = scroll_started.elapsed() / frames;
    println!("per frame: {per_frame:?} over {frames} frames");

    // Jumping to the end of a file longer than MAX_REPLAY restarts the parser
    // at the target and leaves those lines uncoloured until its state is known
    // again. It must never replay tens of thousands of lines inside a frame.
    let jump_started = Instant::now();
    app.handle_key(ratatui::crossterm::event::KeyEvent::new(
        ratatui::crossterm::event::KeyCode::Char('G'),
        ratatui::crossterm::event::KeyModifiers::SHIFT,
    ));
    terminal
        .draw(|frame| git_diff::ui::layout::draw(frame, &mut app))
        .expect("draw");
    let jump = jump_started.elapsed();
    println!("jump to end: {jump:?}");

    assert!(
        first_paint < FIRST_PAINT,
        "first paint took {first_paint:?}, budget {FIRST_PAINT:?}"
    );
    assert!(
        per_frame < PER_FRAME,
        "scrolling took {per_frame:?} per frame, budget {PER_FRAME:?}"
    );
    assert!(
        jump < FIRST_PAINT,
        "jumping to the end took {jump:?}, budget {FIRST_PAINT:?}"
    );
}
