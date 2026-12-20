//! Resolving a conflict and finishing (or undoing) the operation that produced it.
//!
//! The three-way stages in the index are the truth about a conflict: the worktree
//! file is whatever the user's editor last saved, and a resolution may be a
//! deletion (`git rm`) or a manual merge with no marker left at all. So the
//! contents offered to a resolver come from `:1:`/`:2:`/`:3:`, never from the
//! file on disk, and "is this still unresolved?" is answered by the index
//! (`--diff-filter=U`), not by grepping for markers. Marker detection is only a
//! convenience for the UI — a worktree file *does* carry them until the user
//! saves over it.
//!
//! The operation verbs never let an editor run. git-diff owns the terminal, and a
//! `$EDITOR` spawned behind the alternate screen would wait for input on a screen
//! nobody can see: the UI would look frozen with no way out. `-c core.editor=true`
//! (and the `sequence.editor` twin for a rebase todo list) plus `GIT_EDITOR=true`
//! make any editor git chooses a no-op `true`, so the command either completes or
//! fails on its own terms.
//!
//! Failures are returned as sentences, not as git's raw stderr: "Committing is not
//! possible because you have unmerged files" is the most common thing to hit here
//! and the UI must be able to say it without the user reading a hint block.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};
use std::process::Output;
use std::sync::atomic::{AtomicU64, Ordering};

use super::exec::GitError;
use super::repo::{Operation, Repo, RepoError};

/// Marker lines git writes into a conflicted file. A bare marker (no label)
/// counts too, matching the parser's `marker_label` acceptance.
const MARKERS: [&[u8]; 3] = [b"<<<<<<<", b"|||||||", b">>>>>>>"];

/// Distinguishes this call's scratch directory from every other load's.
static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

/// Remove one call's scratch directory on every exit path, including errors.
struct ScratchGuard(PathBuf);

impl Drop for ScratchGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    /// Paths with unmerged index entries, sorted.
    ///
    /// `--diff-filter=U` is the index's own answer: a path whose entries are
    /// still at stages 1/2/3, whether the worktree file was edited or not. It
    /// also covers a path resolved by deletion (`git rm`), where no file exists
    /// to inspect. `-z` keeps names byte-exact (a newline in a name would break
    /// line splitting); sorting here, once, means every caller renders the same
    /// order instead of inheriting git's.
    pub fn conflicted(&self) -> Result<Vec<String>, RepoError> {
        let output = self.git().run_ok(&[
            "-c",
            "core.quotePath=false",
            "diff",
            "--name-only",
            "--diff-filter=U",
            "-z",
        ])?;

        // Non-UTF-8 names are lossy rather than fatal: one undecodable path must
        // not hide the rest of the conflict list, which is what the user needs
        // to see to get unstuck.
        let text = String::from_utf8_lossy(&output.stdout);
        let mut paths: Vec<String> = text
            .split('\0')
            .filter(|path| !path.is_empty())
            .map(str::to_owned)
            .collect();
        paths.sort();
        paths.dedup();
        Ok(paths)
    }

    /// The blob at index stage `stage` (1 = base, 2 = ours, 3 = theirs).
    ///
    /// `Ok(None)` means that side does not exist, which is normal: a
    /// modify/delete conflict has no `:3:` when the other branch deleted the
    /// file, and no `:2:` in the mirror image. Existence is probed with
    /// `rev-parse --verify --quiet` rather than inferred from `git show`'s
    /// stderr, whose wording ("is in the index, but not at stage 3") is not
    /// something to parse across git versions.
    pub fn stage_content(&self, path: &str, stage: u8) -> Result<Option<String>, RepoError> {
        if !(1..=3).contains(&stage) {
            return Err(sentence(
                &["show"],
                format!("conflict stage {stage} does not exist; stages are 1, 2 and 3"),
            ));
        }

        let mut expression = format!(":{stage}:").into_bytes();
        expression.extend_from_slice(&self.path_bytes(path));
        let expression = OsString::from_vec(expression);
        let probe = self.git().run(&[
            OsString::from("rev-parse"),
            OsString::from("--verify"),
            OsString::from("--quiet"),
            expression.clone(),
        ])?;
        if !probe.status.success() {
            return Ok(None);
        }

        let output = self.git().run_ok(&[OsString::from("show"), expression])?;
        // A blob is bytes; the view is text. Lossy decoding is the only lossless
        // option for the API, and it leaves every valid UTF-8 conflict intact.
        Ok(Some(String::from_utf8_lossy(&output.stdout).into_owned()))
    }

    /// The conflicted file with `|||||||` base sections, rebuilt from the index
    /// stages when the file on disk was written in git's default two-way style.
    ///
    /// Two-way markers leave out the common ancestor, so a three-pane resolver
    /// would show an empty base column for the most ordinary merge there is.
    /// `git merge-file --diff3` recomputes exactly those sections from `:1:`,
    /// `:2:` and `:3:` — the same three blobs git used — so the result is the
    /// file git would have written with `merge.conflictStyle=diff3`.
    ///
    /// The scratch files live under `.git/git-diff-merge/` because the command
    /// takes paths and git's own directory is always writable and never part of
    /// the user's tree. They are removed even when the merge fails.
    pub fn diff3_content(&self, path: &str) -> Result<Option<String>, RepoError> {
        let (Some(ours), Some(base), Some(theirs)) = (
            self.stage_content(path, 2)?,
            self.stage_content(path, 1)?,
            self.stage_content(path, 3)?,
        ) else {
            // A modify/delete conflict has no three-way ancestor to show; the
            // caller falls back to the markers on disk.
            return Ok(None);
        };

        let root = self.git_dir().join("git-diff-merge");
        fs::create_dir_all(&root).map_err(|err| {
            sentence(
                &["merge-file"],
                format!("could not create {}: {err}", root.display()),
            )
        })?;
        let scratch = root.join(format!(
            "{}-{}",
            std::process::id(),
            SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&scratch).map_err(|err| {
            sentence(
                &["merge-file"],
                format!("could not create {}: {err}", scratch.display()),
            )
        })?;
        let _guard = ScratchGuard(scratch.clone());
        let ours_path = scratch.join("ours");
        let base_path = scratch.join("base");
        let theirs_path = scratch.join("theirs");
        for (file, text) in [
            (&ours_path, &ours),
            (&base_path, &base),
            (&theirs_path, &theirs),
        ] {
            fs::write(file, text).map_err(|err| {
                sentence(
                    &["merge-file"],
                    format!("could not write {}: {err}", file.display()),
                )
            })?;
        }

        let paths = [
            ours_path.to_string_lossy().into_owned(),
            base_path.to_string_lossy().into_owned(),
            theirs_path.to_string_lossy().into_owned(),
        ];
        let output = self.git().run(&[
            "merge-file",
            "-p",
            "--diff3",
            "-L",
            "ours",
            "-L",
            "base",
            "-L",
            "theirs",
            &paths[0],
            &paths[1],
            &paths[2],
        ]);
        let output = output?;
        // A positive exit code is the number of conflicts, which is the normal
        // case here; only a negative one means the command itself failed.
        if output.status.code().is_some_and(|code| code < 0) || output.stdout.is_empty() {
            return Ok(None);
        }
        Ok(Some(String::from_utf8_lossy(&output.stdout).into_owned()))
    }

    /// True when the worktree file still contains git's conflict markers.
    ///
    /// A missing, unreadable or binary file is `Ok(false)`, never an error: this
    /// is a hint for the resolver pane, and a permission problem or a PNG does
    /// not mean "resolved", it means "nothing to show". Matching on raw bytes
    /// avoids decoding a binary file just to conclude it has no marker.
    pub fn has_conflict_markers(&self, path: &str) -> Result<bool, RepoError> {
        let bytes = match fs::read(self.path(path)) {
            Ok(bytes) => bytes,
            Err(_) => return Ok(false),
        };
        // `split` on `\n` leaves the `\r` of a CRLF file after the label, which
        // is harmless: only the marker and its optional space are inspected.
        Ok(bytes.split(|byte| *byte == b'\n').any(|line| {
            MARKERS.iter().any(|marker| {
                if !line.starts_with(marker) {
                    return false;
                }
                let rest = &line[marker.len()..];
                rest.is_empty() || rest.starts_with(b" ")
            })
        }))
    }

    /// Write resolved text to the worktree file, byte for byte.
    ///
    /// `path` can come from a status entry, so it is validated before the join:
    /// an absolute path would leave the repository entirely, and a `..`
    /// component would climb out of it. Nothing here translates line endings —
    /// a resolution is the exact bytes the user resolved, and `core.autocrlf`
    /// is git's business on the next `add`, not ours.
    pub fn write_worktree(&self, path: &str, content: &str) -> Result<(), RepoError> {
        let relative = Path::new(path);
        let escapes = relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        });
        if path.is_empty() || relative.is_absolute() || escapes {
            return Err(sentence(
                &["add", "--"],
                format!("{path:?} is not a path inside the repository; it was not written"),
            ));
        }

        let target = self.path(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|err| fs_error(path, err))?;
        }
        fs::write(&target, content.as_bytes()).map_err(|err| fs_error(path, err))
    }

    /// Delete one worktree path (resolving a modify/delete conflict to the
    /// deleted side). Already gone is not an error.
    pub fn remove_worktree(&self, path: &str) -> Result<(), RepoError> {
        let relative = Path::new(path);
        let escapes = relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        });
        if path.is_empty() || relative.is_absolute() || escapes {
            return Err(sentence(
                &["rm", "--"],
                format!("{path:?} is not a path inside the repository; it was not removed"),
            ));
        }
        match fs::remove_file(self.path(path)) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(fs_error(path, err)),
        }
    }

    /// Finish the operation waiting in the repository and name what happened.
    ///
    /// A merge is finished by committing, the other operations by their own
    /// `--continue`. The unmerged-file check runs first so the UI gets a
    /// sentence naming the unresolved paths instead of git's exit 128 with a
    /// hint block — and, for a race where another process leaves a conflict
    /// between the check and the commit, a refusal that still mentions unmerged
    /// files is rewritten the same way.
    pub fn continue_operation(&self) -> Result<String, RepoError> {
        let operation = self.operation().ok_or_else(no_operation)?;
        match operation {
            Operation::Merge
            | Operation::Rebase
            | Operation::CherryPick
            | Operation::Revert
            | Operation::ApplyMailbox => {}
            Operation::Bisect => return Err(bisect_error()),
        }

        let unresolved = self.conflicted()?;
        if !unresolved.is_empty() {
            return Err(unresolved_error(operation, &unresolved));
        }

        let (args, done): (&[&str], &str) = match operation {
            Operation::Merge => (&["commit", "--no-edit"], "merged"),
            Operation::Rebase => (&["rebase", "--continue"], "rebase continued"),
            Operation::CherryPick => (&["cherry-pick", "--continue"], "cherry-pick continued"),
            Operation::Revert => (&["revert", "--continue"], "revert continued"),
            Operation::ApplyMailbox => (&["am", "--continue"], "am continued"),
            // Filtered above; listed so the match stays total if a variant is
            // ever added next to the unreachable closure.
            Operation::Bisect => return Err(bisect_error()),
        };

        match self.run_no_editor(args) {
            Ok(_) => Ok(done.to_owned()),
            Err(err) if operation == Operation::Merge => Err(self.merge_commit_failure(err)),
            Err(err) => Err(err),
        }
    }

    /// Abandon the operation and put the repository back where it started.
    ///
    /// This is the "lose the conflict, keep my branch tip" verb. For a rebase it
    /// also re-attaches HEAD to the branch, which a quit deliberately does not.
    pub fn abort_operation(&self) -> Result<String, RepoError> {
        let (args, done): (&[&str], &str) = match self.operation() {
            Some(Operation::Merge) => (&["merge", "--abort"], "merge aborted"),
            Some(Operation::Rebase) => (&["rebase", "--abort"], "rebase aborted"),
            Some(Operation::CherryPick) => (&["cherry-pick", "--abort"], "cherry-pick aborted"),
            Some(Operation::Revert) => (&["revert", "--abort"], "revert aborted"),
            Some(Operation::ApplyMailbox) => (&["am", "--abort"], "am aborted"),
            Some(Operation::Bisect) => return Err(bisect_error()),
            None => return Err(no_operation()),
        };
        self.run_no_editor(args)?;
        Ok(done.to_owned())
    }

    /// Forget the operation but keep the index and working tree as they are.
    ///
    /// Unlike an abort this does not move the branch back, so a half-finished
    /// rebase leaves a detached HEAD at the last applied commit while the branch
    /// ref still points at the original tip (see the tests). `merge --quit`
    /// exists for symmetry and only drops `MERGE_HEAD`.
    pub fn quit_operation(&self) -> Result<String, RepoError> {
        let (args, done): (&[&str], &str) = match self.operation() {
            Some(Operation::Merge) => (&["merge", "--quit"], "merge abandoned"),
            Some(Operation::Rebase) => (&["rebase", "--quit"], "rebase quit"),
            Some(Operation::CherryPick) => (&["cherry-pick", "--quit"], "cherry-pick quit"),
            Some(Operation::Revert) => (&["revert", "--quit"], "revert quit"),
            Some(Operation::ApplyMailbox) => (&["am", "--quit"], "am quit"),
            Some(Operation::Bisect) => return Err(bisect_error()),
            None => return Err(no_operation()),
        };
        self.run_no_editor(args)?;
        Ok(done.to_owned())
    }

    /// Run an operation verb with every editor disabled.
    ///
    /// `Git::command` is used instead of `run_ok` because of the extra
    /// `GIT_EDITOR` environment variable; the `-c` settings cover the paths git
    /// takes internally (a rebase's todo list, an `am` patch re-edit).
    fn run_no_editor(&self, args: &[&str]) -> Result<Output, RepoError> {
        let mut full = vec!["-c", "core.editor=true", "-c", "sequence.editor=true"];
        full.extend_from_slice(args);

        let output = self
            .git()
            .command(&full)
            .env("GIT_EDITOR", "true")
            .output()
            .map_err(|source| {
                RepoError::Git(GitError::Spawn {
                    argv: argv(&full),
                    source,
                })
            })?;

        if output.status.success() {
            return Ok(output);
        }
        Err(RepoError::Git(GitError::Exit {
            argv: argv(&full),
            code: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }))
    }

    /// Turn git's "unmerged files" refusal into the same sentence the pre-check
    /// produces. Anything else is passed through untouched.
    fn merge_commit_failure(&self, err: RepoError) -> RepoError {
        let text = err.to_string().to_lowercase();
        if !text.contains("unmerged") && !text.contains("unresolved") {
            return err;
        }
        match self.conflicted() {
            Ok(paths) if !paths.is_empty() => unresolved_error(Operation::Merge, &paths),
            _ => err,
        }
    }
}

/// The sentence a caller sees when the index still has unmerged stages.
fn unresolved_error(operation: Operation, paths: &[String]) -> RepoError {
    let count = paths.len();
    let shown: Vec<&str> = paths.iter().take(3).map(String::as_str).collect();
    let more = if count > shown.len() {
        format!(", and {} more", count - shown.len())
    } else {
        String::new()
    };
    let noun = if count == 1 { "file is" } else { "files are" };
    sentence(
        &["commit"],
        format!(
            "the {} is not finished: {count} {noun} still unresolved ({}{more}); \
             resolve them and stage the result before continuing",
            name(operation),
            shown.join(", ")
        ),
    )
}

fn bisect_error() -> RepoError {
    sentence(
        &["bisect"],
        "a bisect is in progress: it has no continue or abort step here — run `git bisect reset` to leave bisect mode",
    )
}

fn no_operation() -> RepoError {
    sentence(&["status"], "no operation is in progress")
}

/// Lower-case name for sentences: the `Operation` labels are for the status bar.
fn name(operation: Operation) -> &'static str {
    match operation {
        Operation::Merge => "merge",
        Operation::Rebase => "rebase",
        Operation::CherryPick => "cherry-pick",
        Operation::Revert => "revert",
        Operation::ApplyMailbox => "am session",
        Operation::Bisect => "bisect",
    }
}

/// Wrap a message as an input error carrying the argv the UI will see.
fn sentence(args: &[&str], message: impl Into<String>) -> RepoError {
    RepoError::Git(GitError::Spawn {
        argv: argv(args),
        source: io::Error::new(io::ErrorKind::InvalidInput, message.into()),
    })
}

/// A filesystem failure. `RepoError` has no filesystem variant and `repo.rs` is
/// not this module's to edit, so the OS error rides on the spawn-shaped
/// `GitError` — the same compromise `git/write.rs` makes for `discard`.
fn fs_error(path: &str, err: io::Error) -> RepoError {
    RepoError::Git(GitError::Spawn {
        argv: vec!["write".to_owned(), "--".to_owned(), path.to_owned()],
        source: err,
    })
}

fn argv(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}
