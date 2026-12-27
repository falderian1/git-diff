//! Commit-level actions from the history pane: inspecting a commit, checking
//! one out, and moving refs or the worktree.
//!
//! The same rules as `git/write.rs` hold here:
//!
//! * No shell. Arguments travel as an `argv` array, so a revision or a ref name
//!   that contains a space, a quote or `$(...)` is data, not a command.
//! * A revision from the screen may start with `-`, which git would read as an
//!   option: `rev-parse` gets `--end-of-options`, and ref names are validated
//!   before they reach `git branch`/`git switch`.
//! * Diffs disable external diff drivers and textconv filters, so the patch
//!   shows repository content rather than whatever a repository's
//!   `.gitattributes` names as a helper.
//! * An annotated tag message travels on stdin, never as argv and never through
//!   an editor.

use std::io;

use std::ffi::{OsStr, OsString};

use super::exec::GitError;
use super::repo::{Repo, RepoError};
use crate::diff::unified::{self, FilePatch};

/// How much of the repository `git reset` is allowed to rewrite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResetMode {
    /// Move the branch tip only: the index and the worktree keep their content,
    /// so the difference shows up as staged changes.
    Soft,
    /// Move the branch tip and reset the index; the worktree is untouched, so
    /// the difference shows up as unstaged changes.
    #[default]
    Mixed,
    /// Move the branch tip, reset the index *and* overwrite the worktree:
    /// uncommitted work is discarded.
    Hard,
}

impl ResetMode {
    /// The bare mode name `git reset` takes as a flag: `soft`, `mixed`, `hard`.
    /// Callers prefix it with `--` when building the argument.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Soft => "soft",
            Self::Mixed => "mixed",
            Self::Hard => "hard",
        }
    }
}

impl Repo {
    /// The complete patch of one commit, all files, for copy/export.
    pub fn full_commit_patch(&self, oid: &str) -> Result<String, RepoError> {
        let full = self.resolve_full_rev(oid)?;
        self.git()
            .run_text(&[
                "-c",
                "core.quotePath=false",
                "show",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "-M",
                "--format=",
                &full,
            ])
            .map_err(RepoError::from)
    }

    /// The combined patch for an inclusive commit range, oldest through newest.
    ///
    /// The diff starts at the oldest commit's parent, or at git's empty tree
    /// when the range reaches a root commit, so the result works for the first
    /// commit in a repository too.
    pub fn full_range_patch(&self, oldest: &str, newest: &str) -> Result<String, RepoError> {
        let oldest = self.resolve_full_rev(oldest)?;
        let newest = self.resolve_full_rev(newest)?;
        let parents = self
            .git()
            .run_text(&["rev-list", "--parents", "-n", "1", &oldest])?;
        let base = match parents.split_whitespace().nth(1) {
            Some(parent) => parent.to_owned(),
            None => {
                let output = self.git().run_ok_with_input(&["mktree"], b"")?;
                String::from_utf8_lossy(&output.stdout).trim().to_owned()
            }
        };
        self.git()
            .run_text(&[
                "-c",
                "core.quotePath=false",
                "-c",
                "core.fsmonitor=false",
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "-M",
                &base,
                &newest,
            ])
            .map_err(RepoError::from)
    }

    /// Changes a named ref contributes since it diverged from the current HEAD:
    /// `git diff HEAD...<rev>`, resolved to object ids first so a ref name
    /// cannot be mistaken for an option.
    pub fn diff_ref_against_head(&self, rev: &str) -> Result<String, RepoError> {
        let head = self.resolve_full_rev("HEAD")?;
        let other = self.resolve_full_rev(rev)?;
        self.git()
            .run_text(&[
                "-c",
                "core.quotePath=false",
                "-c",
                "core.fsmonitor=false",
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "-M",
                &format!("{head}...{other}"),
            ])
            .map_err(RepoError::from)
    }

    /// The patch a commit introduced. `path = None` means the whole commit.
    ///
    /// `git show` diffs a root commit against the empty tree, so the result has
    /// no "parent missing" special case to handle. When the commit touches more
    /// than one path, the first file of the patch is returned; callers that
    /// want a specific one pass `path`.
    pub fn diff_commit(&self, oid: &str, path: Option<&str>) -> Result<FilePatch, RepoError> {
        let mut args = vec![
            "-c",
            "core.quotePath=false",
            "-c",
            "core.fsmonitor=false",
            "show",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "-M",
            // An empty format drops the commit header, leaving a bare patch.
            "--format=",
            oid,
        ];
        if let Some(path) = path {
            args.push("--");
            let mut argv: Vec<OsString> = args.into_iter().map(OsString::from).collect();
            argv.push(self.path_os(path));
            return self.first_patch(&argv);
        }
        self.first_patch(&args)
    }

    /// Whole-file version of [`Self::diff_commit`], for syntax state only.
    pub fn diff_commit_full(&self, oid: &str, path: &str) -> Result<FilePatch, RepoError> {
        let args = self.args_with_path(
            &[
                "-c",
                "core.quotePath=false",
                "-c",
                "core.fsmonitor=false",
                "show",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "-M",
                "-U1000000",
                "--format=",
                oid,
                "--",
            ],
            path,
        );
        self.first_patch(&args)
    }

    /// What the working tree would change if this commit's content were applied
    /// now: diff from the commit to the worktree.
    ///
    /// Like `git diff`, this compares the commit against both the index and the
    /// working tree, so staged and unstaged edits both show up.
    pub fn diff_commit_worktree(
        &self,
        oid: &str,
        path: Option<&str>,
    ) -> Result<FilePatch, RepoError> {
        let mut args = vec![
            "-c",
            "core.quotePath=false",
            "-c",
            "core.fsmonitor=false",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "-M",
            oid,
        ];
        if let Some(path) = path {
            args.push("--");
            let mut argv: Vec<OsString> = args.into_iter().map(OsString::from).collect();
            argv.push(self.path_os(path));
            return self.first_patch(&argv);
        }
        self.first_patch(&args)
    }

    /// Whole-file version of [`Self::diff_commit_worktree`], for syntax only.
    pub fn diff_commit_worktree_full(&self, oid: &str, path: &str) -> Result<FilePatch, RepoError> {
        let args = self.args_with_path(
            &[
                "-c",
                "core.quotePath=false",
                "-c",
                "core.fsmonitor=false",
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "-M",
                "-U1000000",
                oid,
                "--",
            ],
            path,
        );
        self.first_patch(&args)
    }

    /// The short oid a revision resolves to, for display; errors if it does not
    /// resolve.
    pub fn resolve_rev(&self, rev: &str) -> Result<String, RepoError> {
        self.resolve(rev, true)
    }

    /// Full (40-char) oid, for copy-to-clipboard and confirmations.
    pub fn resolve_full_rev(&self, rev: &str) -> Result<String, RepoError> {
        self.resolve(rev, false)
    }

    /// Detached checkout of a commit (not a branch).
    ///
    /// `git switch --detach` needs git ≥ 2.23; the project already requires
    /// git ≥ 2.30, so there is no `checkout` fallback.
    pub fn checkout_detached(&self, rev: &str) -> Result<String, RepoError> {
        // Resolve before the checkout, and pass an oid: `git switch` has no
        // `--` that also accepts a revision, so a leading `-` would be an option.
        let oid = self.resolve_full_rev(rev)?;
        self.git().run_ok(&["switch", "--detach", &oid])?;
        let short = self.resolve_rev(&oid)?;
        Ok(format!("checked out {short}"))
    }

    /// Switch to an existing branch.
    ///
    /// A leading `-` is refused here: `git switch` would parse such a name as
    /// an option (there is no `--` that also accepts a branch name).
    pub fn checkout_branch(&self, branch: &str) -> Result<String, RepoError> {
        if branch.starts_with('-') {
            return Err(invalid(
                &["switch", branch],
                format!("refusing branch name {branch:?}: a leading `-` reads as an option"),
            ));
        }
        self.git().run_ok(&["switch", branch])?;
        Ok(format!("switched to {branch}"))
    }

    /// Create `name` pointing at `at` without switching to it.
    ///
    /// The name is validated with `git check-ref-format --branch` first, so an
    /// invalid name is reported as such instead of as a branch that git half
    /// created.
    pub fn create_branch(&self, name: &str, at: &str) -> Result<String, RepoError> {
        self.validate_ref(name, "branch")?;
        // An oid keeps a revision starting with `-` out of git's option slot.
        let oid = self.resolve_full_rev(at)?;
        self.git().run_ok(&["branch", "--", name, &oid])?;
        let short = self.resolve_rev(&oid)?;
        Ok(format!("created branch {name} at {short}"))
    }

    /// Check out a new local branch tracking `remote_ref` (e.g. `origin/topic`)
    /// and switch to it in one step.
    pub fn checkout_tracking_branch(
        &self,
        name: &str,
        remote_ref: &str,
    ) -> Result<String, RepoError> {
        self.validate_ref(name, "branch")?;
        if remote_ref.is_empty() || remote_ref.starts_with('-') {
            return Err(RepoError::Git(GitError::Spawn {
                argv: vec!["switch".to_owned(), "-c".to_owned(), name.to_owned()],
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("refusing remote ref {remote_ref:?}: a leading `-` reads as an option"),
                ),
            }));
        }
        self.git()
            .run_ok(&["switch", "-c", name, "--track", remote_ref])?;
        Ok(format!("checked out {name} tracking {remote_ref}"))
    }

    /// `message = None` creates a lightweight tag, `Some` an annotated one
    /// (message via stdin, no editor).
    pub fn create_tag(
        &self,
        name: &str,
        at: &str,
        message: Option<&str>,
    ) -> Result<String, RepoError> {
        self.validate_ref(name, "tag")?;
        // Resolve first: the oid is the commit the caller named, and passing it
        // keeps a revision starting with `-` out of option position.
        let oid = self.resolve_full_rev(at)?;
        match message {
            Some(message) => {
                self.git()
                    .run_ok_with_input(&["tag", "-a", "-F", "-", name, &oid], message.as_bytes())?;
            }
            None => {
                self.git().run_ok(&["tag", name, &oid])?;
            }
        }
        // Resolve the target, not the tag: an annotated tag names a tag object,
        // while the caller asked which commit was tagged.
        let short = self.resolve_rev(&oid)?;
        Ok(format!("created tag {name} at {short}"))
    }

    /// Apply the change of `oid` on top of HEAD as a new commit.
    ///
    /// On a conflict git exits non-zero and leaves the repository mid-operation
    /// (`CHERRY_PICK_HEAD`): the error is returned as-is, and the caller must
    /// consult [`Repo::operation`] and offer continue/abort instead of treating
    /// the worktree as ordinary.
    pub fn cherry_pick(&self, oid: &str) -> Result<String, RepoError> {
        // A screen revision may be a range expression or start with `-`; an
        // oid is unambiguous and safe in git's argument position.
        let full = self.resolve_full_rev(oid)?;
        self.git().run_ok(&["cherry-pick", "--no-edit", &full])?;
        let short = self.resolve_rev(&full)?;
        Ok(format!("cherry-picked {short}"))
    }

    /// Commit the inverse of `oid` on top of HEAD.
    ///
    /// As with [`Repo::cherry_pick`], a conflict returns the git error and
    /// leaves `REVERT_HEAD` behind; the caller must check [`Repo::operation`].
    pub fn revert(&self, oid: &str) -> Result<String, RepoError> {
        let full = self.resolve_full_rev(oid)?;
        self.git().run_ok(&["revert", "--no-edit", &full])?;
        let short = self.resolve_rev(&full)?;
        Ok(format!("reverted {short}"))
    }

    /// Cherry-pick several commits (oldest first) in one git invocation.
    pub fn cherry_pick_many(&self, oids: &[String]) -> Result<String, RepoError> {
        if oids.is_empty() {
            return Err(invalid(&["cherry-pick"], "no commits to cherry-pick"));
        }
        let mut full = Vec::new();
        for oid in oids {
            full.push(self.resolve_full_rev(oid)?);
        }
        let mut args = vec!["cherry-pick", "--no-edit"];
        args.extend(full.iter().map(String::as_str));
        self.git().run_ok(&args)?;
        Ok(format!("cherry-picked {} commits", full.len()))
    }

    /// Revert several commits in one git invocation.
    pub fn revert_many(&self, oids: &[String]) -> Result<String, RepoError> {
        if oids.is_empty() {
            return Err(invalid(&["revert"], "no commits to revert"));
        }
        let mut full = Vec::new();
        for oid in oids {
            full.push(self.resolve_full_rev(oid)?);
        }
        let mut args = vec!["revert", "--no-edit"];
        args.extend(full.iter().map(String::as_str));
        self.git().run_ok(&args)?;
        Ok(format!("reverted {} commits", full.len()))
    }

    /// Squash HEAD into its parent. `keep_message = false` is a fixup: the
    /// parent's message survives; true uses HEAD's message for the new commit.
    pub fn squash_head(&self, keep_message: bool) -> Result<String, RepoError> {
        if !self.head_exists()? {
            return Err(invalid(&["reset"], "there is no commit to squash"));
        }
        let parent = self
            .git()
            .run(&["rev-parse", "--verify", "--quiet", "HEAD~1"]);
        if !parent.as_ref().is_ok_and(|out| out.status.success()) {
            return Err(invalid(&["reset"], "HEAD has no parent to squash into"));
        }
        let message = self.git().run_text(&["log", "-1", "--pretty=%B", "HEAD"])?;
        let message = message.trim_end_matches('\n').to_owned();
        self.git().run_ok(&["reset", "--soft", "HEAD~1"])?;
        if keep_message {
            self.git()
                .run_ok(&["commit", "--amend", "--no-edit", "--no-gpg-sign"])?;
        } else {
            self.git().run_ok_with_input(
                &["commit", "--amend", "-F", "-", "--no-gpg-sign"],
                message.as_bytes(),
            )?;
        }
        Ok("squashed HEAD into its parent".to_owned())
    }

    /// Move the current branch (and, depending on `mode`, the index/worktree)
    /// to `rev`.
    ///
    /// [`ResetMode::Hard`] discards worktree and index changes, so the UI must
    /// require a typed confirmation before calling it; there is deliberately no
    /// runtime guard here, because a scripted reset is a legitimate request.
    pub fn reset(&self, mode: ResetMode, rev: &str) -> Result<String, RepoError> {
        // Resolve before the reset moves HEAD: `HEAD^` names a different commit
        // afterwards. Pass the oid so a revision starting with `-` is not read
        // as an option, and the sentence describes what was actually reset to.
        let oid = self.resolve_full_rev(rev)?;
        let short = self.resolve_rev(&oid)?;
        // `as_str` is the bare name (`soft`), so the flag is built here.
        let flag = format!("--{}", mode.as_str());
        self.git().run_ok(&["reset", &flag, &oid])?;
        Ok(format!("reset {flag} to {short}"))
    }

    /// Names of local branches whose tip is exactly this commit (for "checkout
    /// branch at commit").
    pub fn branches_at(&self, oid: &str) -> Result<Vec<String>, RepoError> {
        let text = self.git().run_text(&[
            "for-each-ref",
            "--points-at",
            oid,
            "--format=%(refname:short)",
            "refs/heads",
        ])?;
        Ok(text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect())
    }

    /// `rev-parse --verify` with an optional `--short`, keeping the revision out
    /// of option position.
    fn resolve(&self, rev: &str, short: bool) -> Result<String, RepoError> {
        let mut args = vec!["rev-parse", "--verify"];
        if short {
            args.push("--short");
        }
        args.push("--end-of-options");
        args.push(rev);

        let output = self.git().run(&args)?;
        if !output.status.success() {
            return Err(unresolved(&args, rev, &output.stderr));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let oid = text.trim();
        if oid.is_empty() {
            return Err(unresolved(&args, rev, &output.stderr));
        }
        Ok(oid.to_owned())
    }

    /// Run a diff-shaped command and parse the first file section.
    fn first_patch<S: AsRef<OsStr>>(&self, args: &[S]) -> Result<FilePatch, RepoError> {
        let output = self.git().run_ok(args)?;
        let text = String::from_utf8_lossy(&output.stdout);
        let mut files = unified::parse(&text)?;
        Ok(files.drain(..).next().unwrap_or_default())
    }

    /// Reject `name` unless `git check-ref-format --branch` accepts it.
    pub(crate) fn validate_ref(&self, name: &str, kind: &str) -> Result<(), RepoError> {
        let args = ["check-ref-format", "--branch", name];
        let output = self.git().run(&args)?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        let message = if detail.is_empty() {
            format!("{name:?} is not a valid {kind} name")
        } else {
            format!("{name:?} is not a valid {kind} name: {detail}")
        };
        Err(invalid(&args, message))
    }
}

/// A user-input error that names the offending revision.
///
/// `RepoError` has no input variant and `repo.rs` is outside this module's
/// ownership; a spawn-shaped [`GitError`] is the variant that keeps the argv and
/// the message readable, as `git/write.rs` does for an empty commit message.
fn unresolved(args: &[&str], rev: &str, stderr: &[u8]) -> RepoError {
    let stderr = String::from_utf8_lossy(stderr);
    let detail = stderr.trim();
    let message = if detail.is_empty() {
        format!("could not resolve revision {rev:?}")
    } else {
        format!("could not resolve revision {rev:?}: {detail}")
    };
    invalid(args, message)
}

/// Wrap a message as an input error carrying the argv git would have seen.
fn invalid(args: &[&str], message: impl Into<String>) -> RepoError {
    RepoError::Git(GitError::Spawn {
        argv: args.iter().map(|arg| (*arg).to_owned()).collect(),
        source: io::Error::new(io::ErrorKind::InvalidInput, message.into()),
    })
}
