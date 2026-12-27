//! The stash: taking work aside, putting it back, and reading it.
//!
//! The same rules as `git/write.rs` apply:
//!
//! * No shell. Every stash reference travels as its own argv entry, and it is
//!   validated first: a reference that came from a screen (or a config file)
//!   must be `stash@{<digits>}`, so nothing that looks like a flag or a
//!   revision expression can reach git.
//! * `core.quotePath=false` wherever a path appears in output, so a file name
//!   stays UTF-8 instead of turning into a C-style escape.
//! * Diffs disable external diff drivers and textconv filters: a stash view
//!   shows repository content, not a helper named by `.gitattributes`.
//!
//! Two git behaviours shape the API:
//!
//! * `git stash push` is happy to do nothing: with no local changes it exits 0
//!   and says "No local changes to save". Callers would read that as success,
//!   so the working tree is checked first and an empty stash is an error here.
//! * `git stash pop` keeps the entry when applying fails. The error says so
//!   explicitly, because "the pop failed" and "your work is gone" are very
//!   different messages to show next to a conflict.

use std::io;
use std::process::Output;

use super::exec::GitError;
use super::repo::{Repo, RepoError};

/// Which parts of the working tree a stash takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    /// Only what is staged (`--staged`).
    Staged,
    /// Staged + unstaged tracked changes (git's default).
    #[default]
    Tracked,
    /// Also untracked files (`--include-untracked`).
    Untracked,
}

impl Scope {
    /// How the sidebar labels the choice: `staged`, `tracked`, `untracked too`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Staged => "staged",
            Self::Tracked => "tracked",
            Self::Untracked => "untracked too",
        }
    }

    /// The extra `git stash push` flag for this scope, if any.
    fn flag(self) -> Option<&'static str> {
        match self {
            Self::Staged => Some("--staged"),
            Self::Tracked => None,
            Self::Untracked => Some("--include-untracked"),
        }
    }
}

/// One entry of the stash stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// `stash@{0}` — the ref to pass back to git.
    pub reference: String,
    /// Index within the stack, 0 = newest.
    pub index: usize,
    pub oid: String,
    /// The commit's subject, i.e. `WIP on main: 1a2b3c4 message`.
    pub subject: String,
    /// `git stash list --date=unix` timestamp, when parseable.
    pub time: Option<i64>,
    /// The branch the stash was made on, when git recorded it.
    pub branch: Option<String>,
    /// `(files, insertions, deletions)` — needs `stash_stats`; `None` when it
    /// was not asked for. `list()` never spends a subprocess on it: the list
    /// pane fills it in lazily, one visible row at a time.
    pub stats: Option<(usize, u64, u64)>,
}

impl Repo {
    /// `git stash list` — newest first.
    ///
    /// An empty stack is `Ok(vec![])`: "no stashes" is a state to render, not
    /// a failure to report.
    pub fn stash_list(&self) -> Result<Vec<Entry>, RepoError> {
        let text = self.git().run_text(&[
            "-c",
            "core.quotePath=false",
            "stash",
            "list",
            "--date=unix",
            // Each record ends with `\0\0`, so a field can never be confused
            // with the record boundary and a subject with a tab or a comma is
            // still one field.
            "--format=%gd%x00%H%x00%cd%x00%gs%x00%x00",
        ])?;
        Ok(parse_list(&text))
    }

    /// `git stash push` with the given scope and an optional message.
    ///
    /// Returns git's own one-line report (`Saved working directory and index
    /// state …`); the new entry itself comes from [`Self::stash_list`], where
    /// its position and oid are authoritative.
    pub fn stash_push(&self, scope: Scope, message: Option<&str>) -> Result<String, RepoError> {
        let mut args = vec!["stash", "push"];
        if let Some(flag) = scope.flag() {
            args.push(flag);
        }
        if let Some(message) = message {
            args.push("-m");
            args.push(message);
        }

        if !self.has_stashable(scope)? {
            return Err(invalid(&args, "nothing to stash"));
        }

        let output = self.git().run_ok(&args)?;
        Ok(report(&output))
    }

    /// Apply without dropping. `reference` is `stash@{n}` or `None` for the
    /// newest.
    ///
    /// `--index` is deliberate: a stash records the index separately from the
    /// worktree, so a plain `git stash apply` brings everything back
    /// *unstaged*, and a user who stashed a staged change would find it
    /// unstaged on return. With `--index` git reinstates both, and a caller
    /// still sees `M ` rather than ` M`.
    pub fn stash_apply(&self, reference: Option<&str>) -> Result<String, RepoError> {
        let reference = stash_reference(reference)?;
        let mut args = vec!["stash", "apply", "--index"];
        if let Some(reference) = reference {
            args.push(reference);
        }
        let output = self.git().run_ok(&args)?;
        Ok(report(&output))
    }

    /// Apply and drop. Conflicts leave the stash in place and return an `Err`.
    ///
    /// Git itself only drops the entry when applying succeeded, but "pop
    /// failed" alone reads as if the work had been thrown away: the error names
    /// the entry that is still there and how many files are unmerged.
    pub fn stash_pop(&self, reference: Option<&str>) -> Result<String, RepoError> {
        let reference = stash_reference(reference)?;
        let mut args = vec!["stash", "pop", "--index"];
        if let Some(reference) = reference {
            args.push(reference);
        }

        let output = self.git().run(&args)?;
        if output.status.success() {
            return Ok(report(&output));
        }

        let named = reference.unwrap_or("stash@{0}");
        let kept = self
            .stash_list()?
            .iter()
            .any(|entry| entry.reference == named);
        let conflicts = self.conflict_count()?;
        let git_says = String::from_utf8_lossy(&output.stderr);
        let git_says = git_says.trim();
        let fate = if kept {
            format!("{named} was kept, nothing was dropped")
        } else {
            format!("{named} is no longer in the stash list")
        };
        // `--index` makes the apply atomic: git checks the index first and
        // refuses the whole thing, so a conflicting pop leaves zero unmerged
        // files. Saying "0 files conflict" there would read as "nothing went
        // wrong", which is the opposite of what happened.
        let mut message = if conflicts == 0 {
            format!(
                "stash pop did not apply: {fate}; no file is unmerged — `--index` refuses \
                 the whole apply instead of leaving conflict markers"
            )
        } else {
            format!("stash pop did not apply: {conflicts} file(s) conflict; {fate}")
        };
        if !git_says.is_empty() {
            message.push_str("; ");
            message.push_str(git_says);
        }
        Err(invalid(&args, message))
    }

    /// Give a stash a new message without touching its content.
    ///
    /// `git stash store` adds the same commit at the top of the reflog with the
    /// new message; the old entry is then dropped (indices shift by one after
    /// the store, so drop `index + 1`).
    pub fn rename_stash(
        &self,
        reference: &str,
        oid: &str,
        message: &str,
    ) -> Result<String, RepoError> {
        let reference = stash_reference(Some(reference))?.unwrap_or_default();
        if message.trim().is_empty() {
            return Err(invalid(&["stash", "store"], "a stash needs a message"));
        }
        let entries = self.stash_list()?;
        let index = entries
            .iter()
            .find(|entry| entry.reference == reference)
            .map(|entry| entry.index)
            .ok_or_else(|| invalid(&["stash", "store"], format!("there is no {reference}")))?;
        self.git().run_ok(&["stash", "store", "-m", message, oid])?;
        let old = format!("stash@{{{}}}", index + 1);
        self.git().run_ok(&["stash", "drop", &old])?;
        Ok(format!("renamed {reference} to {message}"))
    }

    /// Create a branch from the selected stash, switch to it, and restore the
    /// stashed changes there (`git stash branch`).
    pub fn stash_branch(&self, name: &str, reference: &str) -> Result<String, RepoError> {
        self.validate_ref(name, "branch")?;
        let reference = stash_reference(Some(reference))?.unwrap_or_default();
        let args = ["stash", "branch", name, reference];
        let output = self.git().run_ok(&args)?;
        Ok(report(&output))
    }

    /// Apply a single-file patch extracted from a stash to both index and worktree.
    pub fn apply_index(&self, patch: &str) -> Result<String, RepoError> {
        if patch.trim().is_empty() {
            return Err(invalid(&["apply"], "nothing to apply"));
        }
        let args = ["apply", "--whitespace=nowarn", "--index"];
        let mut check = args.to_vec();
        check.push("--check");
        self.git().run_ok_with_input(&check, patch.as_bytes())?;
        self.git().run_ok_with_input(&args, patch.as_bytes())?;
        Ok("applied the selected stash file".to_owned())
    }

    /// Drop without applying.
    pub fn stash_drop(&self, reference: &str) -> Result<String, RepoError> {
        let reference = stash_reference(Some(reference))?.unwrap_or_default();
        // git's own complaint for an unknown ref ("is not a valid reference")
        // does not say the entry is simply gone; a stale row in the list is the
        // usual cause, so say that instead of forwarding git's wording.
        if !self
            .stash_list()?
            .iter()
            .any(|entry| entry.reference == reference)
        {
            return Err(invalid(
                &["stash", "drop", reference],
                format!("there is no {reference}"),
            ));
        }

        let args = vec!["stash", "drop", reference];
        let output = self.git().run_ok(&args)?;
        Ok(report(&output))
    }

    /// Push a dropped stash commit back onto the stack.
    ///
    /// `stash drop` deletes the entry only: the stash commit survives in
    /// `refs/stash`'s log until a gc. `git stash store` adds an entry that
    /// points at it again — at the top, because the stack is a reflog and the
    /// old position is not worth reconstructing.
    pub fn restore_stash(&self, oid: &str, message: &str) -> Result<String, RepoError> {
        // `stash store` overwrites the message, so the caller passes the one
        // the entry had — a restore that renames the stash is not a restore.
        self.git().run_ok(&["stash", "store", "-m", message, oid])?;
        Ok(format!("restored the stash ({})", &oid[..oid.len().min(7)]))
    }

    /// The stash's raw patch text, for `crate::diff::unified::parse`.
    ///
    /// `git stash show -p` is used rather than `git diff stash@{0}^ stash@{0}`:
    /// a stash commit has more than one parent (the index lives in the second,
    /// untracked files in the third), and `stash show -p` picks the right one
    /// itself instead of leaving that choice to a `^` suffix.
    ///
    /// Note that untracked files are *not* part of this patch: they were never
    /// in the stash's first parent, so `git stash show` has nothing to diff.
    pub fn stash_diff(&self, reference: &str) -> Result<String, RepoError> {
        let reference = stash_reference(Some(reference))?.unwrap_or_default();
        let output = self.git().run_ok(&[
            "-c",
            "core.quotePath=false",
            "stash",
            "show",
            "-p",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            // Without this, a stash made with `-u` looks like it never saw the
            // untracked files it is holding — the third parent is not diffed by
            // `stash show` unless asked.
            "--include-untracked",
            // Same reason the diff and the history pane use `-M`: a moved file
            // should read as a move, not as a delete plus an add.
            "-M",
            reference,
        ])?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Whole-file version of [`Self::stash_diff`], for syntax state only.
    pub fn stash_diff_full(&self, reference: &str) -> Result<String, RepoError> {
        let reference = stash_reference(Some(reference))?.unwrap_or_default();
        let output = self.git().run_ok(&[
            "-c",
            "core.quotePath=false",
            "stash",
            "show",
            "-p",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--include-untracked",
            "-M",
            "-U1000000",
            reference,
        ])?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// `git stash show --shortstat` numbers for one entry, for the list pane.
    pub fn stash_stats(&self, reference: &str) -> Result<(usize, u64, u64), RepoError> {
        let reference = stash_reference(Some(reference))?.unwrap_or_default();
        let text = self.git().run_text(&[
            "-c",
            "core.quotePath=false",
            "stash",
            "show",
            "--shortstat",
            reference,
        ])?;
        Ok(parse_shortstat(&text))
    }

    /// Files touched by a stash, for the peek pane's file list.
    ///
    /// Returns `(new path, insertions, deletions, binary)`. A rename is reported
    /// under its new path only: the tuple has no room for the old one, and the
    /// list pane shows where the file is now.
    pub fn stash_files(&self, reference: &str) -> Result<Vec<(String, u64, u64, bool)>, RepoError> {
        let reference = stash_reference(Some(reference))?.unwrap_or_default();
        let text = self.git().run_text(&[
            "-c",
            "core.quotePath=false",
            "stash",
            "show",
            "--numstat",
            "-z",
            reference,
        ])?;
        Ok(parse_numstat(&text))
    }

    /// True when `scope` would actually put something in a stash.
    ///
    /// `--porcelain=v1` instead of status' own snapshot: only the index column
    /// of each record matters here, and parsing two bytes per record keeps this
    /// from pulling in the status model.
    fn has_stashable(&self, scope: Scope) -> Result<bool, RepoError> {
        let output =
            self.git()
                .run_ok(&["status", "--porcelain=v1", "-z", "--untracked-files=all"])?;
        let text = String::from_utf8_lossy(&output.stdout);
        Ok(text.split('\0').any(|record| match scope {
            // Anything at all, untracked files included.
            Scope::Untracked => !record.is_empty(),
            // `??` is untracked and `!!` ignored: a plain stash saves neither,
            // so a tree whose only entries are those has nothing to save.
            _ => match record.as_bytes().first().copied() {
                None | Some(b'?' | b'!') => false,
                // A space in the index column means "no staged change", which
                // `git stash push --staged` would pass by.
                Some(b' ') => scope != Scope::Staged,
                Some(_) => true,
            },
        }))
    }

    /// How many files are unmerged right now.
    fn conflict_count(&self) -> Result<usize, RepoError> {
        let text = self.git().run_text(&[
            "-c",
            "core.quotePath=false",
            "diff",
            "--name-only",
            "--diff-filter=U",
            "-z",
        ])?;
        Ok(text.split('\0').filter(|path| !path.is_empty()).count())
    }
}

/// Parse `--format=%gd%x00%H%x00%cd%x00%gs%x00%x00` output.
///
/// Records are separated by a blank line; each field is NUL-terminated, so a
/// record ends with two empty fields. Splitting on blank lines first and on
/// NULs per record keeps a subject that contains a comma or a tab intact.
///
/// The `%gd` field is not used for the ordinal. `--date=unix` redefines the
/// reflog selector's braces: a stash listed with it comes back as
/// `stash@{1794311864}` (the entry's epoch, a *date* selector) instead of
/// `stash@{0}`. `git stash list` walks the stack newest first, so the position
/// in the listing is the ordinal, and `stash@{<position>}` is the reference
/// every other command in this module validates and passes back to git.
fn parse_list(text: &str) -> Vec<Entry> {
    let mut entries = Vec::new();
    for record in text.split("\n\n") {
        for line in record.lines() {
            let line = line.trim_end_matches('\r');
            if line.is_empty() {
                continue;
            }
            let mut fields = line.split('\0');
            let (Some(_selector), Some(oid), Some(time), Some(subject)) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let index = entries.len();
            entries.push(Entry {
                reference: format!("stash@{{{index}}}"),
                index,
                oid: oid.to_owned(),
                subject: subject.to_owned(),
                time: time.trim().parse().ok(),
                branch: branch_of(subject),
                stats: None,
            });
        }
    }
    entries
}

/// The `N` of `stash@{N}`.
fn stash_index(reference: &str) -> Option<usize> {
    reference
        .strip_prefix("stash@{")?
        .strip_suffix('}')?
        .parse()
        .ok()
}

/// The branch a stash was taken on.
///
/// git phrases the subject differently depending on how the entry was made:
/// `WIP on main: 1a2b3c4 message` for a plain `stash push`, `On main: message`
/// when `-m` was given, and `WIP on (no branch): …` on a detached HEAD.
fn branch_of(subject: &str) -> Option<String> {
    let rest = subject
        .strip_prefix("WIP on ")
        .or_else(|| subject.strip_prefix("On "))?;
    let branch = rest.split(':').next()?;
    let branch = branch.trim();
    if branch.is_empty() || branch == "(no branch)" {
        None
    } else {
        Some(branch.to_owned())
    }
}

/// Accept `stash@{<digits>}` and nothing else.
///
/// A reference is passed to git as one argv entry, but git would still read
/// `--all`, `HEAD~2` or `stash@{0}^2` as something other than "that stash
/// entry"; restricting the shape is what makes the argument inert.
fn stash_reference(reference: Option<&str>) -> Result<Option<&str>, RepoError> {
    let Some(reference) = reference else {
        return Ok(None);
    };
    match stash_index(reference) {
        Some(_) => Ok(Some(reference)),
        None => Err(invalid(&["stash"], "not a stash reference")),
    }
}

/// Git's own report for a successful write: stdout when it says something
/// (`stash drop` writes to stderr instead), otherwise stderr.
fn report(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let text = stdout.trim();
    if !text.is_empty() {
        return text.to_owned();
    }
    String::from_utf8_lossy(&output.stderr).trim().to_owned()
}

/// Wrap a message as an input error carrying the argv git would have seen.
fn invalid(args: &[&str], message: impl Into<String>) -> RepoError {
    RepoError::Git(GitError::Spawn {
        argv: args.iter().map(|arg| (*arg).to_owned()).collect(),
        source: io::Error::new(io::ErrorKind::InvalidInput, message.into()),
    })
}

/// Parse `git stash show --shortstat`: ` 2 files changed, 14 insertions(+), 3
/// deletions(-)`. Any of the three parts may be missing, and a single-file
/// stash says "1 file changed".
fn parse_shortstat(text: &str) -> (usize, u64, u64) {
    let mut files = 0;
    let mut insertions = 0;
    let mut deletions = 0;
    for part in text.split(',') {
        let mut words = part.split_whitespace();
        let Some(number) = words.next().and_then(|word| word.parse::<u64>().ok()) else {
            continue;
        };
        match words.next().unwrap_or_default() {
            label if label.starts_with("file") => files = number as usize,
            label if label.starts_with("insertion") => insertions = number,
            label if label.starts_with("deletion") => deletions = number,
            _ => {}
        }
    }
    (files, insertions, deletions)
}

/// Parse `git stash show --numstat -z`.
///
/// With `-z` each record is `ins\tdel\t` followed by the path and a NUL.
/// A rename writes an empty path field and then both names, oldest first
/// (`0\t0\t\0old\0new\0`), so the record's own field is empty and the two
/// following fields are the pair; the new path is what the file list shows.
/// Bare path fields are never records of their own, so the loop skips them.
fn parse_numstat(text: &str) -> Vec<(String, u64, u64, bool)> {
    let segments: Vec<&str> = text.split('\0').collect();
    let mut files = Vec::new();
    let mut i = 0;
    while i < segments.len() {
        let Some((rest, insertions, deletions, binary)) = numstat_head(segments[i]) else {
            i += 1;
            continue;
        };

        let path = if rest.is_empty() {
            i += 2;
            segments.get(i).copied().unwrap_or_default().to_owned()
        } else {
            rest.to_owned()
        };
        files.push((path, insertions, deletions, binary));
        i += 1;
    }
    files
}

/// Split the `ins\tdel\tpath` head off a numstat record. `None` when the
/// segment is a bare path (a rename's second half) or anything else.
fn numstat_head(segment: &str) -> Option<(&str, u64, u64, bool)> {
    let mut fields = segment.splitn(3, '\t');
    let added = fields.next()?;
    let deleted = fields.next()?;
    let rest = fields.next()?;

    let binary = added == "-" && deleted == "-";
    if !binary && (added.parse::<u64>().is_err() || deleted.parse::<u64>().is_err()) {
        return None;
    }
    Some((
        rest,
        added.parse().unwrap_or(0),
        deleted.parse().unwrap_or(0),
        binary,
    ))
}
