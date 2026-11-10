//! Repository discovery and the small set of facts the header needs.

use std::fmt;
use std::path::{Path, PathBuf};

use super::exec::{Git, GitError};
use super::status::{self, ParseError, Snapshot};
use crate::diff::unified::{self, FilePatch, PatchError};

/// A state git left in the working tree that needs the user's attention.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
    Bisect,
    ApplyMailbox,
}

impl Operation {
    pub fn label(self) -> &'static str {
        match self {
            Self::Merge => "MERGING",
            Self::Rebase => "REBASING",
            Self::CherryPick => "CHERRY-PICKING",
            Self::Revert => "REVERTING",
            Self::Bisect => "BISECTING",
            Self::ApplyMailbox => "AM",
        }
    }
}

#[derive(Debug)]
pub enum RepoError {
    Git(GitError),
    Status(ParseError),
    Patch(PatchError),
    NotARepository(PathBuf),
}

impl fmt::Display for RepoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Git(err) => write!(f, "{err}"),
            Self::Status(err) => write!(f, "could not parse `git status`: {err}"),
            Self::Patch(err) => write!(f, "could not parse `git diff`: {err}"),
            Self::NotARepository(path) => {
                write!(f, "{} is not inside a git repository", path.display())
            }
        }
    }
}

impl std::error::Error for RepoError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Git(err) => Some(err),
            Self::Status(err) => Some(err),
            Self::Patch(err) => Some(err),
            Self::NotARepository(_) => None,
        }
    }
}

impl From<GitError> for RepoError {
    fn from(err: GitError) -> Self {
        Self::Git(err)
    }
}

impl From<ParseError> for RepoError {
    fn from(err: ParseError) -> Self {
        Self::Status(err)
    }
}

impl From<PatchError> for RepoError {
    fn from(err: PatchError) -> Self {
        Self::Patch(err)
    }
}

#[derive(Debug, Clone)]
pub struct Repo {
    workdir: PathBuf,
    git_dir: PathBuf,
    git: Git,
}

impl Repo {
    /// Discover the repository containing `start`.
    ///
    /// `start` may be a file (a path passed on the command line, or a future
    /// "open in git-diff" integration): we resolve from its parent directory.
    /// Submodule paths resolve to the submodule's own repository, not the
    /// superproject — `rev-parse` decides, we do not guess.
    pub fn discover(start: &Path) -> Result<Self, RepoError> {
        let start = if start.is_file() {
            start.parent().unwrap_or(Path::new("."))
        } else {
            start
        };

        let probe = Git::new(start);
        let output = match probe.run(&["rev-parse", "--show-toplevel", "--absolute-git-dir"]) {
            Ok(output) => output,
            Err(GitError::Spawn { .. }) => {
                return Err(RepoError::NotARepository(start.to_path_buf()));
            }
            Err(err) => return Err(RepoError::Git(err)),
        };

        if !output.status.success() {
            return Err(RepoError::NotARepository(start.to_path_buf()));
        }

        let text = String::from_utf8_lossy(&output.stdout);
        let mut lines = text.lines();
        let (Some(workdir), Some(git_dir)) = (lines.next(), lines.next()) else {
            return Err(RepoError::NotARepository(start.to_path_buf()));
        };

        let workdir = PathBuf::from(workdir);
        Ok(Self {
            git: Git::new(&workdir),
            git_dir: PathBuf::from(git_dir),
            workdir,
        })
    }

    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    pub fn git(&self) -> &Git {
        &self.git
    }

    /// Directory name, used as the header title. Never an absolute path: the
    /// frame must be identical across machines.
    pub fn name(&self) -> String {
        self.workdir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| ".".to_owned())
    }

    pub fn status(&self) -> Result<Snapshot, RepoError> {
        let output = self.git.run_ok(&[
            // A repo-local `core.fsmonitor` names an arbitrary command that
            // `git status` would execute: opening an untrusted clone would run
            // a stranger's binary before a single diff is shown.
            "-c",
            "core.fsmonitor=false",
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            // Individual untracked files, not one collapsed `dir/` row.
            "--untracked-files=all",
        ])?;
        Ok(status::parse(&output.stdout)?)
    }

    /// Read the patch for one path.
    ///
    /// `staged` selects the index-to-`HEAD` side, `context` the number of
    /// unchanged lines around each hunk (the aligned view asks for everything).
    /// Quotes are disabled so paths survive as UTF-8 instead of C-escapes, and
    /// external diff drivers and textconv filters are switched off: a diff view
    /// must show repository content, not whatever a stranger's `.gitattributes`
    /// names as a filter.
    pub fn diff(&self, path: &str, staged: bool, context: u32) -> Result<FilePatch, RepoError> {
        let context = format!("-U{context}");
        let mut args = vec![
            "-c",
            "core.quotePath=false",
            "-c",
            "core.fsmonitor=false",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            // Renames cost nothing (git reuses the blob) and mean a moved file
            // reads as a move instead of a delete plus an add.
            "-M",
            context.as_str(),
        ];
        if staged {
            args.push("--cached");
        }
        args.push("--");
        args.push(path);

        let output = self.git.run_ok(&args)?;
        let text = String::from_utf8_lossy(&output.stdout);
        let mut files = unified::parse(&text)?;
        Ok(files.drain(..).next().unwrap_or_default())
    }

    /// Diff a file the index has never seen against nothing. The index cannot
    /// answer for an untracked file, so this is what lets the preview show one
    /// instead of a sentence explaining that there is nothing to show.
    /// `--no-index` exits 1 whenever the files differ, which is always here.
    pub fn diff_untracked(&self, path: &str) -> Result<FilePatch, RepoError> {
        let output = self.git.run_allowing(
            &[
                "-c",
                "core.quotePath=false",
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--no-index",
                "--",
                "/dev/null",
                path,
            ],
            &[1],
        )?;
        let text = String::from_utf8_lossy(&output.stdout);
        let mut files = unified::parse(&text)?;
        Ok(files.drain(..).next().unwrap_or_default())
    }

    /// Detect an in-progress merge/rebase/cherry-pick/revert/bisect/am.
    ///
    /// Checked by marker file because there is no single porcelain command for
    /// it; the order matters (`rebase-merge` also has `MERGE_HEAD` during an
    /// interactive rebase's conflict stop).
    pub fn operation(&self) -> Option<Operation> {
        let git_dir = &self.git_dir;
        let has = |name: &str| git_dir.join(name).exists();

        if git_dir.join("rebase-merge").is_dir() {
            Some(Operation::Rebase)
        } else if git_dir.join("rebase-apply").is_dir() {
            if has("rebase-apply/applying") {
                Some(Operation::ApplyMailbox)
            } else {
                Some(Operation::Rebase)
            }
        } else if has("MERGE_HEAD") {
            Some(Operation::Merge)
        } else if has("CHERRY_PICK_HEAD") {
            Some(Operation::CherryPick)
        } else if has("REVERT_HEAD") {
            Some(Operation::Revert)
        } else if has("BISECT_LOG") {
            Some(Operation::Bisect)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_directory_is_not_a_repository() {
        let err = Repo::discover(Path::new("/definitely/not/a/repository"))
            .expect_err("must not discover a repository");
        assert!(matches!(err, RepoError::NotARepository(_)));
    }

    #[test]
    fn operation_labels_are_upper_case() {
        assert_eq!(Operation::Rebase.label(), "REBASING");
        assert_eq!(Operation::ApplyMailbox.label(), "AM");
    }
}
