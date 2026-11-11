//! Write operations: staging, discarding, patch application, committing.
//!
//! Two rules hold for every method here, because paths and messages come from
//! the user's screen:
//!
//! * Paths are passed after `--` as separate argv entries, never joined into a
//!   command line. A file called `-f` or `$(rm -rf ~)` is just a path.
//! * Patches and commit messages travel on stdin. A patch is not argv-sized and
//!   a message must not be re-quoted by a shell, so both are data.
//!
//! Empty path lists are a no-op on purpose: `git add -A --` with no pathspec
//! stages the whole repository, which is never what "stage these zero entries"
//! means.

use std::io;

use super::exec::GitError;
use super::repo::{Repo, RepoError};
use super::status::Kind;

/// A path git has been told to ignore, and which flag hides it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hidden {
    pub path: String,
    /// `true` for `--skip-worktree`, `false` for `--assume-unchanged`.
    pub skip: bool,
}

impl Repo {
    /// `git add -A -- <paths>`: stages modifications, deletions and untracked
    /// files.
    pub fn stage(&self, paths: &[String]) -> Result<(), RepoError> {
        let Some(args) = with_paths(&["add", "-A", "--"], paths) else {
            return Ok(());
        };
        self.git().run_ok(&args)?;
        Ok(())
    }

    /// Unstage `paths`, leaving the working tree untouched.
    ///
    /// `git restore --staged` needs a commit to restore *from*; on an unborn
    /// branch there is nothing to restore, so the entries are dropped from the
    /// index with `git rm --cached` instead. `--ignore-unmatch` keeps a path
    /// that is already untracked from failing the whole batch.
    pub fn unstage(&self, paths: &[String]) -> Result<(), RepoError> {
        if paths.is_empty() {
            return Ok(());
        }
        if self.head_exists()? {
            let Some(args) = with_paths(&["restore", "--staged", "--"], paths) else {
                return Ok(());
            };
            self.git().run_ok(&args)?;
        } else {
            let Some(args) = with_paths(&["rm", "--cached", "-r", "--ignore-unmatch", "--"], paths)
            else {
                return Ok(());
            };
            self.git().run_ok(&args)?;
        }
        Ok(())
    }

    /// Restore tracked paths from the index and delete untracked ones.
    ///
    /// Recorded deletions of untracked files are intentionally absent: only
    /// regular files are removed here (`remove_file`, never `remove_dir_all`),
    /// so a directory reached through a crafted status entry cannot wipe a
    /// subtree.
    pub fn discard(&self, tracked: &[String], untracked: &[String]) -> Result<(), RepoError> {
        if let Some(args) = with_paths(&["restore", "--worktree", "--"], tracked) {
            self.git().run_ok(&args)?;
        }

        for path in untracked {
            // `join` here is filesystem access, not command building: the path
            // came from `git status` and is already repository-relative.
            match std::fs::remove_file(self.workdir().join(path)) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => {
                    // `RepoError` has no filesystem variant and `repo.rs` is
                    // outside this module's ownership, so the OS error rides on
                    // a spawn-shaped `GitError`: it is the only variant that
                    // keeps both the path and the underlying cause readable.
                    return Err(RepoError::Git(GitError::Spawn {
                        argv: vec!["rm".to_owned(), "--".to_owned(), path.clone()],
                        source: err,
                    }));
                }
            }
        }
        Ok(())
    }

    /// Apply a patch to the index (`git apply --cached`), after a `--check`
    /// dry run.
    ///
    /// The check run is what keeps a partial application out of the index: when
    /// it fails, git's stderr says which hunk did not match, and nothing has
    /// been written.
    pub fn apply_cached(&self, patch: &str, reverse: bool) -> Result<(), RepoError> {
        self.apply(patch, reverse, true)
    }

    /// Apply a patch to the working tree (used to discard a hunk), after
    /// `--check`.
    pub fn apply_worktree(&self, patch: &str, reverse: bool) -> Result<(), RepoError> {
        self.apply(patch, reverse, false)
    }

    /// The unstaged changes of `paths` as a patch, binary payloads included.
    ///
    /// This is what makes a discard undoable: `git restore --worktree` is the
    /// only copy of those lines, so they must be read before it runs. Paths are
    /// the ones the status showed, so a rename arrives as its two sides.
    pub fn worktree_patch(&self, paths: &[String]) -> Result<String, RepoError> {
        let Some(args) = with_paths(
            &["diff", "--binary", "--no-color", "--no-ext-diff", "--"],
            paths,
        ) else {
            return Ok(String::new());
        };
        Ok(self.git().run_text(&args)?)
    }

    /// Write whole files back, creating missing directories. Used by the undo
    /// of a discard for the untracked half, which has no patch to replay.
    pub fn restore_files(&self, files: &[(String, Vec<u8>)]) -> Result<(), RepoError> {
        for (path, bytes) in files {
            let full = self.workdir().join(path);
            if let Some(parent) = full.parent()
                && let Err(err) = std::fs::create_dir_all(parent)
            {
                return Err(RepoError::Git(GitError::Spawn {
                    argv: vec!["mkdir".to_owned(), "-p".to_owned(), path.clone()],
                    source: err,
                }));
            }
            if let Err(err) = std::fs::write(&full, bytes) {
                return Err(RepoError::Git(GitError::Spawn {
                    argv: vec!["write".to_owned(), "--".to_owned(), path.clone()],
                    source: err,
                }));
            }
        }
        Ok(())
    }

    /// Remove files from disk, tracked or not. Failures are reported rather than
    /// swallowed, but a path that is already gone is not a failure.
    pub fn delete_files(&self, paths: &[String]) -> Result<(), RepoError> {
        for path in paths {
            match std::fs::remove_file(self.workdir().join(path)) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(RepoError::Git(GitError::Spawn {
                        argv: vec!["rm".to_owned(), "--".to_owned(), path.clone()],
                        source: err,
                    }));
                }
            }
        }
        Ok(())
    }

    /// Move a file on disk. A tracked path goes through `git mv`, which records
    /// the rename in the index; an untracked one is just a filesystem rename.
    pub fn rename_path(&self, from: &str, to: &str) -> Result<(), RepoError> {
        let tracked = self
            .status()
            .map(|status| {
                status
                    .entries
                    .iter()
                    .any(|entry| entry.path == from && entry.kind != Kind::Untracked)
            })
            .unwrap_or(false);
        if tracked {
            self.git().run_ok(&["mv", "--", from, to])?;
            return Ok(());
        }
        let full_from = self.workdir().join(from);
        let full_to = self.workdir().join(to);
        if let Some(parent) = full_to.parent()
            && let Err(err) = std::fs::create_dir_all(parent)
        {
            return Err(RepoError::Git(GitError::Spawn {
                argv: vec!["mkdir".to_owned(), "-p".to_owned(), to.to_owned()],
                source: err,
            }));
        }
        if let Err(err) = std::fs::rename(&full_from, &full_to) {
            return Err(RepoError::Git(GitError::Spawn {
                argv: vec!["mv".to_owned(), "--".to_owned(), from.to_owned()],
                source: err,
            }));
        }
        Ok(())
    }

    /// Append patterns to `.gitignore`, keeping the ones already there.
    pub fn append_ignore(&self, patterns: &[String]) -> Result<usize, RepoError> {
        let path = self.workdir().join(".gitignore");
        let mut text = std::fs::read_to_string(&path).unwrap_or_default();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        let existing: Vec<String> = text.lines().map(|line| line.trim().to_owned()).collect();
        let mut added = 0;
        for pattern in patterns {
            let pattern = pattern.trim();
            if pattern.is_empty() || existing.iter().any(|line| line == pattern) {
                continue;
            }
            text.push_str(pattern);
            text.push('\n');
            added += 1;
        }
        if added == 0 {
            return Ok(0);
        }
        if let Err(err) = std::fs::write(&path, text) {
            return Err(RepoError::Git(GitError::Spawn {
                argv: vec!["write".to_owned(), ".gitignore".to_owned()],
                source: err,
            }));
        }
        Ok(added)
    }

    /// Paths git currently hides from `status`: `git ls-files -v` marks them
    /// with a lowercase letter (assume-unchanged) or `S` (skip-worktree).
    pub fn hidden(&self) -> Result<Vec<Hidden>, RepoError> {
        let output = self.git().run_ok(&["ls-files", "-v", "-z"])?;
        let text = String::from_utf8_lossy(&output.stdout);
        let mut entries = Vec::new();
        for record in text.split('\0').filter(|record| !record.is_empty()) {
            let mut chars = record.chars();
            let Some(flag) = chars.next() else { continue };
            let Some(path) = chars.next().map(|_| chars.as_str()) else {
                continue;
            };
            let skip = match flag {
                'S' => true,
                'h' | 'm' | 'a' | 'r' | 'c' | 'k' | '?' => false,
                _ => continue,
            };
            entries.push(Hidden {
                path: path.to_owned(),
                skip,
            });
        }
        Ok(entries)
    }

    /// `git update-index --[no-]assume-unchanged` / `--[no-]skip-worktree`.
    ///
    /// These flags are the only way to tell git "ignore my edits to this file"
    /// (generated files, local config); they are per-clone, not committed.
    pub fn set_hidden(&self, path: &str, skip: bool, on: bool) -> Result<(), RepoError> {
        let flag = match (skip, on) {
            (true, true) => "--skip-worktree",
            (true, false) => "--no-skip-worktree",
            (false, true) => "--assume-unchanged",
            (false, false) => "--no-assume-unchanged",
        };
        self.git().run_ok(&["update-index", flag, "--", path])?;
        Ok(())
    }

    fn apply(&self, patch: &str, reverse: bool, cached: bool) -> Result<(), RepoError> {
        // An empty patch is not an instruction to apply nothing; treating it as
        // a no-op keeps callers from turning "no hunk selected" into a git
        // error about invalid input.
        if patch.trim().is_empty() {
            return Ok(());
        }

        let mut args = vec!["apply", "--whitespace=nowarn"];
        if cached {
            args.push("--cached");
        }
        if reverse {
            args.push("--reverse");
        }

        let mut check = args.clone();
        check.push("--check");
        self.git().run_ok_with_input(&check, patch.as_bytes())?;
        self.git().run_ok_with_input(&args, patch.as_bytes())?;
        Ok(())
    }

    /// True when HEAD resolves (false on a fresh repo with no commits).
    pub fn head_exists(&self) -> Result<bool, RepoError> {
        // `--verify --quiet` exits 1 on an unborn branch: that is an answer,
        // not a failure, so the raw exit status is used instead of `run_ok`.
        let output = self
            .git()
            .run(&["rev-parse", "--verify", "--quiet", "HEAD"])?;
        Ok(output.status.success())
    }

    /// Full message of HEAD, for pre-filling an amend.
    pub fn last_commit_message(&self) -> Result<String, RepoError> {
        let text = self.git().run_text(&["log", "-1", "--pretty=%B"])?;
        // `%B` is the raw body; git terminates the log entry with a newline
        // that is not part of the message and must not accumulate on a re-amend.
        Ok(text.trim_end_matches('\n').to_owned())
    }

    /// Commit the staged changes with `message`, returning the short oid.
    ///
    /// `--cleanup=strip` drops leading/trailing blank lines and trailing
    /// whitespace so the object does not carry whatever padding the editor
    /// left. Note that git's `strip` mode also drops commentary: a body line
    /// starting with `#` is not stored. `--file=-` keeps the message off the
    /// command line, where a leading `-` or a quote would otherwise matter.
    pub fn commit(&self, message: &str, amend: bool, signoff: bool) -> Result<String, RepoError> {
        if message.trim().is_empty() {
            // git would fail with "empty commit message"; saying it here names
            // the actual problem and keeps hooks/locks untouched.
            return Err(RepoError::Git(GitError::Spawn {
                argv: vec!["commit".to_owned(), "--file=-".to_owned()],
                source: io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the commit message is empty; git refuses commits without a message",
                ),
            }));
        }

        let mut args = vec!["commit", "--file=-", "--cleanup=strip"];
        if amend {
            args.push("--amend");
        }
        if signoff {
            args.push("--signoff");
        }
        self.git().run_ok_with_input(&args, message.as_bytes())?;

        let oid = self.git().run_text(&["rev-parse", "--short", "HEAD"])?;
        Ok(oid.trim().to_owned())
    }

    /// Undo the last commit while keeping its content staged.
    ///
    /// `git reset --soft HEAD^` moves the branch back and leaves the index
    /// alone, so the undone work shows up as staged changes. A root commit has
    /// no parent to reset to, so it is dropped with `git update-ref -d HEAD`,
    /// which likewise only rewrites the ref. Returns the short oid of the
    /// commit that was undone.
    pub fn undo_commit(&self) -> Result<String, RepoError> {
        let oid = self.git().run_text(&["rev-parse", "--short", "HEAD"])?;
        let has_parent = self
            .git()
            .run(&["rev-parse", "--verify", "--quiet", "HEAD^"])?
            .status
            .success();

        if has_parent {
            self.git().run_ok(&["reset", "--soft", "HEAD^"])?;
        } else {
            self.git().run_ok(&["update-ref", "-d", "HEAD"])?;
        }

        Ok(oid.trim().to_owned())
    }
}

/// Build `prefix ++ paths`, or `None` for an empty path list.
fn with_paths<'a>(prefix: &'a [&'a str], paths: &'a [String]) -> Option<Vec<&'a str>> {
    if paths.is_empty() {
        return None;
    }
    let mut args = Vec::with_capacity(prefix.len() + paths.len());
    args.extend_from_slice(prefix);
    args.extend(paths.iter().map(String::as_str));
    Some(args)
}
