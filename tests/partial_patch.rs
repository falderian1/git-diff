//! `patch::build` against the only referee that matters: `git apply`.
//!
//! The builder turns a parsed diff plus a selection into a patch. There is no
//! way to check such a patch by reading it — an off-by-one in a hunk header
//! produces something that looks perfectly plausible — so every case here is
//! handed to the real git binary and the resulting index blob is compared with
//! an independently computed expectation.
//!
//! The randomised part is a property test: one seeded xorshift stream drives the
//! base file, the mutation, the hunk selection and the selected line ranges. A
//! failure prints the seed, so `PARTIAL_PATCH_SEED=<seed> cargo test --test
//! partial_patch` reproduces it exactly.

// A selection carries a list of line ranges because one split-view row hands
// over two of them; most fixtures here want exactly one, which clippy reads as a
// vector that ought to be a bare range. The list is the point.
#![allow(clippy::single_range_in_vec_init)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use git_diff::diff::patch::{self, BuildError, HunkSelection};
use git_diff::diff::unified::{self, Change, FilePatch, Hunk, Line, LineKind};

// ---------------------------------------------------------------- randomness

/// xorshift64*: tiny, deterministic and good enough to shuffle lines around.
/// It is written here rather than pulled in as a dependency because the test
/// must be reproducible from a seed forever.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        // The state must never be zero, whatever the caller hands over.
        Self(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            (self.next_u64() % bound as u64) as usize
        }
    }

    /// True in `percent` of the cases.
    fn chance(&mut self, percent: u64) -> bool {
        self.next_u64() % 100 < percent
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for index in (1..items.len()).rev() {
            let other = self.below(index + 1);
            items.swap(index, other);
        }
    }
}

// ------------------------------------------------------------------ fixture

const WORDS: [&str; 12] = [
    "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet",
    "kilo", "lima",
];

fn git_raw(cwd: &Path, args: &[&str]) -> Output {
    Command::new("git")
        // A running fsmonitor daemon would make the repository state depend on
        // the machine the test happens to run on.
        .arg("-c")
        .arg("core.fsmonitor=false")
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

fn git_ok(cwd: &Path, args: &[&str]) -> Output {
    let output = git_raw(cwd, args);
    assert!(
        output.status.success(),
        "`git {}` failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("temporary directory");
        let root = temp.path().to_path_buf();
        git_ok(&root, &["init", "--quiet", "-b", "main"]);
        Self { _temp: temp, root }
    }

    fn write(&self, name: &str, contents: &str) {
        fs::write(self.root.join(name), contents).expect("write worktree file");
    }

    fn commit(&self, name: &str) {
        git_ok(&self.root, &["add", "--", name]);
        git_ok(&self.root, &["commit", "--quiet", "-m", "base"]);
    }

    fn diff(&self, name: &str) -> String {
        let output = git_ok(
            &self.root,
            &["diff", "--no-color", "--no-ext-diff", "-U3", "--", name],
        );
        String::from_utf8(output.stdout).expect("git diff prints utf-8 here")
    }

    fn index_blob(&self, name: &str) -> Vec<u8> {
        git_ok(&self.root, &["show", &format!(":{name}")]).stdout
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.root.join(name)).expect("read worktree file")
    }

    /// Apply `patch` to the worktree in reverse, checking first that git accepts
    /// it at all.
    fn apply_reverse(&self, patch: &str) -> Result<(), String> {
        let path = self.root.join("partial.diff");
        fs::write(&path, patch).expect("write patch file");
        let name = path.to_str().expect("utf-8 temporary path");

        let check = git_raw(&self.root, &["apply", "--reverse", "--check", name]);
        if !check.status.success() {
            return Err(String::from_utf8_lossy(&check.stderr).into_owned());
        }
        let applied = git_raw(&self.root, &["apply", "--reverse", name]);
        if !applied.status.success() {
            return Err(String::from_utf8_lossy(&applied.stderr).into_owned());
        }
        Ok(())
    }

    /// Apply `patch` to the index, checking first that git accepts it at all.
    fn apply_cached(&self, patch: &str) -> Result<(), String> {
        let path = self.root.join("partial.diff");
        fs::write(&path, patch).expect("write patch file");
        let name = path.to_str().expect("utf-8 temporary path");

        let check = git_raw(&self.root, &["apply", "--cached", "--check", name]);
        if !check.status.success() {
            return Err(String::from_utf8_lossy(&check.stderr).into_owned());
        }
        let applied = git_raw(&self.root, &["apply", "--cached", name]);
        if !applied.status.success() {
            return Err(String::from_utf8_lossy(&applied.stderr).into_owned());
        }
        Ok(())
    }
}

fn parse(text: &str) -> Vec<FilePatch> {
    unified::parse(text).expect("the diff we generated ourselves must parse")
}

fn join(lines: &[String]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

fn make_line(rng: &mut Rng, id: &mut usize) -> String {
    // The counter suffix keeps the lines distinguishable, which is what makes a
    // misplaced hunk show up as a content mismatch instead of silently pass.
    *id += 1;
    format!("{}-{}", WORDS[rng.below(WORDS.len())], *id)
}

// ------------------------------------------------------------------- model

/// The index content the selections *should* produce, computed without looking
/// at the patch at all: walk the diff against a pointer into the base lines.
fn expected_index(
    seed: u64,
    iteration: usize,
    base: &[String],
    work: &[String],
    patch: &FilePatch,
    selections: &[HunkSelection],
) -> Vec<String> {
    let mut spans: Vec<Option<Vec<std::ops::RangeInclusive<usize>>>> =
        vec![None; patch.hunks.len()];
    for selection in selections {
        let hunk = &patch.hunks[selection.hunk];
        let ranges = match &selection.lines {
            None => std::iter::once(0..=hunk.lines.len() - 1).collect(),
            Some(ranges) => ranges.clone(),
        };
        spans[selection.hunk]
            .get_or_insert_with(Vec::new)
            .extend(ranges);
    }

    let mut out = Vec::new();
    let mut at = 0usize;
    for (index, hunk) in patch.hunks.iter().enumerate() {
        // Hunks are separated by stretches of the file no hunk mentions, so the
        // pointer has to jump to the first base line this hunk talks about.
        let target = match hunk.lines.iter().find_map(|line| line.old_no) {
            Some(number) => number as usize - 1,
            // A hunk of pure insertions has no old-side line: `old_start` is
            // then the line the text is inserted after.
            None => hunk.old_start as usize,
        };
        assert!(
            at <= target,
            "hunk {index} starts at base line {} but the walk is already at {}\n\
             seed {seed}, iteration {iteration}",
            target + 1,
            at + 1
        );
        while at < target.min(base.len()) {
            out.push(base[at].clone());
            at += 1;
        }
        for (line_index, line) in hunk.lines.iter().enumerate() {
            let included = spans[index]
                .as_ref()
                .is_some_and(|ranges| ranges.iter().any(|range| range.contains(&line_index)));
            match line.kind {
                // A context line proves the hunk geometry: if the numbers were
                // off, the walk would land on a different base line.
                LineKind::Context => {
                    assert_eq!(
                        base.get(at).map(String::as_str),
                        Some(&*line.text),
                        "context line {line_index} of hunk {index} does not sit on base line {}\n\
                         seed {seed}, iteration {iteration}\n--- base ---\n{}\n--- worktree ---\n{}",
                        at + 1,
                        join(base),
                        join(work)
                    );
                    out.push(line.text.to_string());
                    at += 1;
                }
                LineKind::Del => {
                    assert_eq!(
                        base.get(at).map(String::as_str),
                        Some(&*line.text),
                        "deleted line {line_index} of hunk {index} does not sit on base line {}\n\
                         seed {seed}, iteration {iteration}\n--- base ---\n{}\n--- worktree ---\n{}",
                        at + 1,
                        join(base),
                        join(work)
                    );
                    if !included {
                        // An unselected deletion leaves the line alone.
                        out.push(base[at].clone());
                    }
                    at += 1;
                }
                LineKind::Add => {
                    if included {
                        out.push(line.text.to_string());
                    }
                }
                LineKind::NoNewline => {}
            }
        }
    }
    // Hunks stop three lines after their last change; anything past the walk is
    // simply untouched.
    out.extend(base[at.min(base.len())..].iter().cloned());
    out
}

/// The lines nobody selected, as selections of their own.
///
/// Undoing a selection leaves the base plus the changes that were not selected,
/// which is the same content `expected_index` builds for this selection — so the
/// reverse direction can be checked against the same model.
fn complement(patch: &FilePatch, selections: &[HunkSelection]) -> Vec<HunkSelection> {
    let mut out = Vec::new();
    for (index, hunk) in patch.hunks.iter().enumerate() {
        let mut taken = vec![false; hunk.lines.len()];
        for selection in selections.iter().filter(|it| it.hunk == index) {
            match &selection.lines {
                None => taken.iter_mut().for_each(|line| *line = true),
                Some(ranges) => {
                    for range in ranges {
                        for line in range.clone() {
                            if let Some(flag) = taken.get_mut(line) {
                                *flag = true;
                            }
                        }
                    }
                }
            }
        }

        let mut ranges = Vec::new();
        let mut start: Option<usize> = None;
        for (position, taken) in taken.iter().enumerate() {
            match (taken, start) {
                (false, None) => start = Some(position),
                (true, Some(begin)) => {
                    ranges.push(begin..=position - 1);
                    start = None;
                }
                _ => {}
            }
        }
        if let (false, Some(begin)) = (taken.iter().all(|line| *line), start) {
            ranges.push(begin..=taken.len() - 1);
        }
        if !ranges.is_empty() {
            out.push(HunkSelection {
                hunk: index,
                lines: Some(ranges),
            });
        }
    }
    out
}

/// Everything a failing iteration has to show, so it can be understood without
/// running it again.
struct Mismatch<'a> {
    base: &'a [String],
    work: &'a [String],
    selections: &'a [HunkSelection],
    built: &'a str,
    expected: &'a str,
    actual: &'a str,
}

fn diagnose(seed: u64, iteration: usize, case: Mismatch<'_>) -> String {
    format!(
        "seed {seed} (rerun with PARTIAL_PATCH_SEED={seed}), iteration {iteration}\n\
         --- selections ---\n{:?}\n\
         --- base ---\n{}\n\
         --- worktree ---\n{}\n\
         --- patch ---\n{}\
\
         --- expected index ---\n{}\n\
         --- actual index ---\n{}\n",
        case.selections,
        join(case.base),
        join(case.work),
        case.built,
        case.expected,
        case.actual,
    )
}

// -------------------------------------------------------- randomised cases

fn mutate(rng: &mut Rng, base: &[String], id: &mut usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in base {
        if rng.chance(12) {
            out.push(make_line(rng, id));
        }
        match rng.below(100) {
            0..=11 => {}                             // delete
            12..=26 => out.push(make_line(rng, id)), // replace
            _ => out.push(line.clone()),             // keep
        }
    }
    if rng.chance(25) {
        out.push(make_line(rng, id));
    }
    if out == base {
        // Keep the iteration meaningful: an unchanged file has no diff at all.
        let at = rng.below(out.len() + 1);
        out.insert(at, make_line(rng, id));
    }
    out
}

fn one_iteration(rng: &mut Rng, seed: u64, iteration: usize) {
    let fixture = Fixture::new();
    let file = "f.txt";

    let mut id = 0usize;
    let mut base = Vec::new();
    for _ in 0..2 + rng.below(79) {
        base.push(make_line(rng, &mut id));
    }
    fixture.write(file, &join(&base));
    fixture.commit(file);

    let work = mutate(rng, &base, &mut id);
    fixture.write(file, &join(&work));

    let text = fixture.diff(file);
    let mut patches = parse(&text);
    assert_eq!(patches.len(), 1, "one modified file, one patch");
    let patch = patches.remove(0);
    assert_eq!(patch.change, Some(Change::Modified));
    assert!(!patch.hunks.is_empty(), "a changed file always has a hunk");

    // Pick one to three hunks, in a random order, and for each either the whole
    // hunk or a contiguous slice of its lines.
    let mut order: Vec<usize> = (0..patch.hunks.len()).collect();
    rng.shuffle(&mut order);
    let wanted = 1 + rng.below(3);
    let mut selections = Vec::new();
    for &index in order.iter().take(wanted.min(order.len())) {
        let lines = &patch.hunks[index].lines;
        let lines = if rng.chance(40) {
            None
        } else {
            let start = rng.below(lines.len());
            let end = start + rng.below(lines.len() - start);
            let mut ranges = vec![start..=end];
            // The split layout puts one line of each side on a row, and those
            // two are not neighbours inside the hunk (a replacement walks the
            // del-run and the add-run in parallel), so a drag there hands over
            // several ranges with unselected lines between them.
            if rng.chance(35) {
                let another = rng.below(lines.len());
                let stop = another + rng.below(lines.len() - another);
                ranges.push(another..=stop);
                ranges.sort_by_key(|range| *range.start());
            }
            Some(ranges)
        };
        selections.push(HunkSelection { hunk: index, lines });
    }
    // The UI hands gestures over in the order they happened.
    rng.shuffle(&mut selections);

    let built = match patch::build(&patch, &selections) {
        Ok(built) => built,
        // A slice of context lines (or of `\ No newline` markers) changes
        // nothing at all, and git would reject a hunk like that.
        Err(BuildError::Empty) => return,
        Err(err) => panic!(
            "build failed for seed {seed}, iteration {iteration}: {err}\n\
             selections {selections:?}\n--- base ---\n{}\n--- worktree ---\n{}\n--- diff ---\n{text}",
            join(&base),
            join(&work)
        ),
    };
    assert!(
        built.ends_with('\n'),
        "a patch must end with a newline, seed {seed}, iteration {iteration}"
    );

    let expected = expected_index(seed, iteration, &base, &work, &patch, &selections);
    let expected = join(&expected);

    if let Err(stderr) = fixture.apply_cached(&built) {
        panic!(
            "git refused the patch\n{stderr}\n{}",
            diagnose(
                seed,
                iteration,
                Mismatch {
                    base: &base,
                    work: &work,
                    selections: &selections,
                    built: &built,
                    expected: &expected,
                    actual: "<not applied>",
                }
            )
        );
    }

    let actual = fixture.index_blob(file);
    let actual = String::from_utf8(actual).expect("the index holds utf-8 here");
    assert_eq!(
        actual,
        expected,
        "the index does not match the selection\n{}",
        diagnose(
            seed,
            iteration,
            Mismatch {
                base: &base,
                work: &work,
                selections: &selections,
                built: &built,
                expected: &expected,
                actual: &actual,
            }
        )
    );

    // The same selection, thrown away instead of staged: the patch is applied in
    // reverse to the worktree, so it has to take out exactly what staging would
    // have put in and land on the base plus the changes nobody selected.
    let undone = match patch::build_reverse(&patch, &selections) {
        Ok(undone) => undone,
        Err(BuildError::Empty) => {
            panic!("a selection that stages nothing cannot be undone: seed {seed}, {iteration}")
        }
        Err(err) => panic!(
            "build_reverse failed for seed {seed}, iteration {iteration}: {err}\n\
             selections {selections:?}\n--- base ---\n{}\n--- worktree ---\n{}\n--- diff ---\n{text}",
            join(&base),
            join(&work)
        ),
    };
    let left = complement(&patch, &selections);
    let expected_undone = join(&expected_index(
        seed, iteration, &base, &work, &patch, &left,
    ));
    if let Err(stderr) = fixture.apply_reverse(&undone) {
        panic!(
            "git refused the reverse patch\n{stderr}\n--- base ---\n{}\n--- worktree ---\n{}\
             --- selections ---\n{selections:?}\n--- built ---\n{undone}\n--- expected ---\n{expected_undone}",
            join(&base),
            join(&work)
        );
    }
    assert_eq!(
        fixture.read(file),
        expected_undone,
        "undoing the selection did not land where expected, \
         seed {seed}, iteration {iteration}\n--- selections ---\n{selections:?}\n\
         --- built ---\n{undone}"
    );
}

#[test]
fn randomised_selections_apply_and_land_where_expected() {
    let seed = std::env::var("PARTIAL_PATCH_SEED")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0x0005_DEEC_E66D);
    let iterations = std::env::var("PARTIAL_PATCH_ITERATIONS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(200usize);

    let started = std::time::Instant::now();
    let mut rng = Rng::new(seed);
    for iteration in 0..iterations {
        one_iteration(&mut rng, seed, iteration);
    }
    eprintln!(
        "{iterations} randomised patches applied in {:.1?}",
        started.elapsed()
    );
}

// ------------------------------------------------------------ targeted cases

#[test]
fn whole_hunk_of_a_new_file_creates_it() {
    let fixture = Fixture::new();
    fixture.write("kept.txt", "one\n");
    fixture.commit("kept.txt");

    fixture.write("new.txt", "first\nsecond\n");
    // `intent-to-add` is what the worktree view shows for an untracked file.
    git_ok(&fixture.root, &["add", "-N", "--", "new.txt"]);

    let mut patches = parse(&fixture.diff("new.txt"));
    assert_eq!(patches.len(), 1);
    let patch = patches.remove(0);
    assert_eq!(patch.change, Some(Change::Added));

    let built = patch::build(
        &patch,
        &[HunkSelection {
            hunk: 0,
            lines: None,
        }],
    )
    .expect("a new file with one hunk is buildable");
    assert!(
        built.starts_with(
            "diff --git a/new.txt b/new.txt\nnew file mode 100644\n--- /dev/null\n+++ b/new.txt\n"
        ),
        "unexpected header:\n{built}"
    );

    fixture
        .apply_cached(&built)
        .expect("git accepts a creation");
    assert_eq!(fixture.index_blob("new.txt"), b"first\nsecond\n");
}

#[test]
fn a_new_executable_keeps_its_mode() {
    let fixture = Fixture::new();
    fixture.write("kept.txt", "one\n");
    fixture.commit("kept.txt");

    fixture.write("run.sh", "#!/bin/sh\necho one\necho two\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            fixture.root.join("run.sh"),
            fs::Permissions::from_mode(0o755),
        )
        .expect("chmod the script");
    }
    git_ok(&fixture.root, &["add", "-N", "--", "run.sh"]);

    let mut patches = parse(&fixture.diff("run.sh"));
    let patch = patches.remove(0);
    assert_eq!(patch.mode.as_deref(), Some("100755"));

    let built = patch::build(
        &patch,
        &[HunkSelection {
            hunk: 0,
            lines: None,
        }],
    )
    .expect("an executable is buildable");
    assert!(
        built.contains("new file mode 100755\n"),
        "the mode must come from the diff, not a guess:\n{built}"
    );

    fixture
        .apply_cached(&built)
        .expect("git accepts the creation");
    let listed =
        String::from_utf8_lossy(&git_ok(&fixture.root, &["ls-files", "-s", "--", "run.sh"]).stdout)
            .into_owned();
    assert!(
        listed.starts_with("100755 "),
        "the index must keep the mode bit: {listed}"
    );
}

#[test]
fn whole_hunk_of_a_deleted_file_removes_it() {
    let fixture = Fixture::new();
    fixture.write("gone.txt", "one\ntwo\nthree\n");
    fixture.commit("gone.txt");

    fs::remove_file(fixture.root.join("gone.txt")).expect("remove the worktree file");

    let mut patches = parse(&fixture.diff("gone.txt"));
    assert_eq!(patches.len(), 1);
    let patch = patches.remove(0);
    assert_eq!(patch.change, Some(Change::Deleted));

    let built = patch::build(
        &patch,
        &[HunkSelection {
            hunk: 0,
            lines: None,
        }],
    )
    .expect("a deletion with one hunk is buildable");
    assert!(
        built.contains("+++ /dev/null\n"),
        "a deletion must point at /dev/null:\n{built}"
    );

    fixture
        .apply_cached(&built)
        .expect("git accepts a deletion");
    let listed = git_ok(&fixture.root, &["ls-files", "--", "gone.txt"]).stdout;
    assert!(listed.is_empty(), "the file is gone from the index");
}

#[test]
fn a_path_with_a_space_is_quoted_and_still_applies() {
    let fixture = Fixture::new();
    fixture.write("my file.txt", "one\ntwo\nthree\n");
    fixture.commit("my file.txt");

    fixture.write("my file.txt", "one\nTWO\nthree\n");
    let mut patches = parse(&fixture.diff("my file.txt"));
    assert_eq!(patches.len(), 1);
    let patch = patches.remove(0);

    let built = patch::build(
        &patch,
        &[HunkSelection {
            hunk: 0,
            lines: None,
        }],
    )
    .expect("one hunk is buildable");
    assert!(
        built.starts_with("diff --git \"a/my file.txt\" \"b/my file.txt\"\n--- \"a/my file.txt\"\n+++ \"b/my file.txt\"\n"),
        "the path has to be quoted like git does:\n{built}"
    );

    fixture
        .apply_cached(&built)
        .expect("git parses its own quoting");
    assert_eq!(fixture.index_blob("my file.txt"), b"one\nTWO\nthree\n");
}

#[test]
fn a_file_without_a_trailing_newline_keeps_the_marker_rules() {
    let base = "alpha\nbravo\ncharlie";

    // Deleting the last line: the base line has no newline, so the patch has to
    // say so, and the result ends with the newline that closed "bravo".
    let deletion = Fixture::new();
    deletion.write("f.txt", base);
    deletion.commit("f.txt");
    deletion.write("f.txt", "alpha\nbravo\nCHARLIE\n");
    let mut patches = parse(&deletion.diff("f.txt"));
    let patch = patches.remove(0);
    let del = patch.hunks[0]
        .lines
        .iter()
        .position(|line| line.kind == LineKind::Del)
        .expect("a deletion line");
    let built = patch::build(
        &patch,
        &[HunkSelection {
            hunk: 0,
            lines: Some(vec![del..=del]),
        }],
    )
    .expect("only the deletion");
    assert!(
        built.contains("\\ No newline at end of file"),
        "the deleted end-of-file line has no newline:\n{built}"
    );
    deletion.apply_cached(&built).expect("git accepts it");
    assert_eq!(deletion.index_blob("f.txt"), b"alpha\nbravo\n");

    // Inserting before the last line: the last line is now context, and the
    // marker travels with it so the end of the file still has no newline.
    let insertion = Fixture::new();
    insertion.write("f.txt", base);
    insertion.commit("f.txt");
    insertion.write("f.txt", "alpha\nbravo\nNEW\ncharlie");
    let mut patches = parse(&insertion.diff("f.txt"));
    let patch = patches.remove(0);
    let add = patch.hunks[0]
        .lines
        .iter()
        .position(|line| line.kind == LineKind::Add)
        .expect("an addition line");
    let built = patch::build(
        &patch,
        &[HunkSelection {
            hunk: 0,
            lines: Some(vec![add..=add]),
        }],
    )
    .expect("only the addition");
    assert_eq!(
        built,
        "diff --git a/f.txt b/f.txt\n--- a/f.txt\n+++ b/f.txt\n\
         @@ -3,1 +3,2 @@\n+NEW\n charlie\n\\ No newline at end of file\n"
    );
    insertion.apply_cached(&built).expect("git accepts it");
    assert_eq!(insertion.index_blob("f.txt"), b"alpha\nbravo\nNEW\ncharlie");

    // Adding a new last line on its own cannot be expressed at all: the newline
    // that separates it from the old last line exists only on the new side, and
    // git would glue the two lines together. Nothing is applied instead.
    let addition = Fixture::new();
    addition.write("f.txt", base);
    addition.commit("f.txt");
    addition.write("f.txt", "alpha\nbravo\nCHARLIE");
    let mut patches = parse(&addition.diff("f.txt"));
    let patch = patches.remove(0);
    let add = patch.hunks[0]
        .lines
        .iter()
        .position(|line| line.kind == LineKind::Add)
        .expect("an addition line");
    assert!(matches!(
        patch::build(
            &patch,
            &[HunkSelection {
                hunk: 0,
                lines: Some(vec![add..=add])
            }]
        ),
        Err(BuildError::Empty)
    ));

    // The whole hunk must reproduce the worktree exactly.
    let whole = Fixture::new();
    whole.write("f.txt", base);
    whole.commit("f.txt");
    whole.write("f.txt", "alpha\nbravo\nCHARLIE");
    let mut patches = parse(&whole.diff("f.txt"));
    let patch = patches.remove(0);
    let built = patch::build(
        &patch,
        &[HunkSelection {
            hunk: 0,
            lines: None,
        }],
    )
    .expect("the whole hunk");
    whole.apply_cached(&built).expect("git accepts it");
    assert_eq!(whole.index_blob("f.txt"), b"alpha\nbravo\nCHARLIE");
}

fn sample_patch() -> FilePatch {
    let line = |kind, text: &str, old_no, new_no| Line {
        kind,
        text: std::sync::Arc::from(text),
        old_no,
        new_no,
    };
    FilePatch {
        old_path: Some("sample.txt".to_string()),
        new_path: Some("sample.txt".to_string()),
        change: Some(Change::Modified),
        mode: None,
        binary: false,
        truncated: false,
        hunks: vec![Hunk {
            old_start: 1,
            old_len: 4,
            new_start: 1,
            new_len: 4,
            section: String::new(),
            lines: vec![
                line(LineKind::Context, "a", Some(1), Some(1)),
                line(LineKind::Del, "b", Some(2), None),
                line(LineKind::Add, "B", None, Some(2)),
                line(LineKind::Context, "c", Some(3), Some(3)),
                line(LineKind::Context, "d", Some(4), Some(4)),
            ],
        }],
    }
}

#[test]
fn selections_that_change_nothing_are_rejected() {
    let patch = sample_patch();

    assert!(matches!(patch::build(&patch, &[]), Err(BuildError::Empty)));

    // Line 0 is context only: there is nothing to apply.
    assert!(matches!(
        patch::build(
            &patch,
            &[HunkSelection {
                hunk: 0,
                lines: Some(vec![0..=0])
            }]
        ),
        Err(BuildError::Empty)
    ));

    assert!(matches!(
        patch::build(
            &patch,
            &[HunkSelection {
                hunk: 3,
                lines: None
            }]
        ),
        Err(BuildError::NoSuchHunk(3))
    ));

    assert!(matches!(
        patch::build(
            &patch,
            &[HunkSelection {
                hunk: 0,
                lines: Some(vec![4..=7])
            }]
        ),
        Err(BuildError::BadRange { hunk: 0, lines: 5 })
    ));
    // An inverted range is a caller bug, and it is reported as such.
    #[allow(clippy::reversed_empty_ranges)]
    let inverted = 2..=1;
    assert!(matches!(
        patch::build(
            &patch,
            &[HunkSelection {
                hunk: 0,
                lines: Some(vec![inverted])
            }]
        ),
        Err(BuildError::BadRange { hunk: 0, lines: 5 })
    ));

    let mut binary = sample_patch();
    binary.binary = true;
    assert!(matches!(
        patch::build(
            &binary,
            &[HunkSelection {
                hunk: 0,
                lines: None
            }]
        ),
        Err(BuildError::Binary)
    ));
}

#[test]
fn a_deletion_alone_carries_the_context_that_follows_it() {
    let patch = sample_patch();

    // Selecting only `-b` gives `@@ -2,2 +3,1 @@`: the patch keeps the context
    // line after the change, because `git apply` treats a hunk without trailing
    // context as "must match at end of file" and would refuse it mid-file.
    let built = patch::build(
        &patch,
        &[HunkSelection {
            hunk: 0,
            lines: Some(vec![1..=1]),
        }],
    )
    .expect("the deletion is buildable");
    assert_eq!(
        built,
        "diff --git a/sample.txt b/sample.txt\n--- a/sample.txt\n+++ b/sample.txt\n\
         @@ -2,2 +3,1 @@\n-b\n c\n"
    );

    // An insertion keeps the old side to the one context line it needs.
    let built = patch::build(
        &patch,
        &[HunkSelection {
            hunk: 0,
            lines: Some(vec![2..=2]),
        }],
    )
    .expect("the addition is buildable");
    assert_eq!(
        built,
        "diff --git a/sample.txt b/sample.txt\n--- a/sample.txt\n+++ b/sample.txt\n\
         @@ -3,1 +2,2 @@\n+B\n c\n"
    );
}

#[test]
fn selections_out_of_order_and_repeated_still_build_one_hunk() {
    let patch = sample_patch();

    let built = patch::build(
        &patch,
        &[
            HunkSelection {
                hunk: 0,
                lines: Some(vec![2..=2]),
            },
            HunkSelection {
                hunk: 0,
                lines: Some(vec![1..=1]),
            },
            HunkSelection {
                hunk: 0,
                lines: Some(vec![1..=1]),
            },
        ],
    )
    .expect("overlapping selections merge");
    // The smallest range covering both selections is the whole change.
    assert_eq!(
        built,
        "diff --git a/sample.txt b/sample.txt\n--- a/sample.txt\n+++ b/sample.txt\n\
         @@ -2,2 +2,2 @@\n-b\n+B\n c\n"
    );
}

#[test]
fn a_split_row_selects_its_two_lines_and_leaves_the_gap_alone() {
    // The split layout pairs the k-th deletion of a run with the k-th addition
    // of the run that follows it, so one visual row there selects two lines that
    // are far apart inside the hunk: the rest of the deletion run and the start
    // of the addition run sit between them. Staging that row must touch exactly
    // the two lines and nothing in the gap.
    let fixture = Fixture::new();
    fixture.write("f.txt", "keep\nb1\nb2\nb3\ntail\n");
    fixture.commit("f.txt");
    fixture.write("f.txt", "keep\nn1\nn2\nn3\ntail\n");
    let mut patches = parse(&fixture.diff("f.txt"));
    let patch = patches.remove(0);

    let lines = &patch.hunks[0].lines;
    let dels: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.kind == LineKind::Del)
        .map(|(index, _)| index)
        .collect();
    let adds: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.kind == LineKind::Add)
        .map(|(index, _)| index)
        .collect();
    assert_eq!(dels.len(), 3, "the run is three deletions: {lines:?}");
    assert_eq!(adds.len(), 3, "the run is three additions: {lines:?}");

    // Row 1 of the paired run: the second deletion and the second addition.
    let left = dels[1];
    let right = adds[1];
    assert!(right > left + 1, "the two sides must not be neighbours");

    let built = patch::build(
        &patch,
        &[HunkSelection {
            hunk: 0,
            lines: Some(vec![left..=left, right..=right]),
        }],
    )
    .expect("two ranges in one hunk are buildable");
    assert!(
        !built.contains("-b1") && !built.contains("+n1") && !built.contains("+n3"),
        "lines outside the row must not be in the patch:\n{built}"
    );
    fixture.apply_cached(&built).expect("git accepts it");
    assert_eq!(
        fixture.index_blob("f.txt"),
        b"keep\nb1\nb3\nn2\ntail\n",
        "only the row's two lines may change, patch:\n{built}"
    );
}
