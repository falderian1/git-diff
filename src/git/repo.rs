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
                write!(
                    f,
                    "{} is not inside a git repository — cd into a checkout or pass a repo path",
                    path.display()
                )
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

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub struct Repo {
    workdir: PathBuf,
    git_dir: PathBuf,
    git: Git,
    /// Display path -> raw bytes for names that are not valid UTF-8, filled by
    /// `status()` and consulted when building argv and filesystem paths.
    pub(crate) raw_paths: Arc<Mutex<HashMap<String, Vec<u8>>>>,
}

/// Largest raw diff parsed in one go: beyond this the parser and renderer
/// would freeze the UI, so the text is cut on a line boundary and flagged.
const MAX_PATCH_BYTES: usize = 2 * 1024 * 1024;
const MAX_PATCH_LINES: usize = 200_000;

fn limit_patch_text(text: &str) -> (&str, bool) {
    let too_big = text.len() > MAX_PATCH_BYTES;
    let too_many = text.lines().take(MAX_PATCH_LINES + 1).count() > MAX_PATCH_LINES;
    if !too_big && !too_many {
        return (text, false);
    }
    let mut end = text.len().min(MAX_PATCH_BYTES);
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut cut = 0usize;
    for line in text[..end].split_inclusive('\n').take(MAX_PATCH_LINES) {
        if cut + line.len() > MAX_PATCH_BYTES {
            break;
        }
        cut += line.len();
    }
    (&text[..cut], true)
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
            raw_paths: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// Raw path bytes when the display string came from a non-UTF-8 name.
    pub fn path_os(&self, path: &str) -> OsString {
        if let Ok(map) = self.raw_paths.lock()
            && let Some(raw) = map.get(path)
        {
            return OsString::from_vec(raw.clone());
        }
        OsString::from(path)
    }

    /// Filesystem path inside the worktree, preserving non-UTF-8 bytes.
    pub fn path(&self, path: &str) -> PathBuf {
        self.workdir.join(self.path_os(path))
    }

    /// Raw path bytes, for commands that must embed the path in a larger arg
    /// (e.g. a git stage expression `:2:path`).
    pub fn path_bytes(&self, path: &str) -> Vec<u8> {
        self.path_os(path).into_vec()
    }

    /// Build `prefix ++ paths` as OsString argv, resolving each display path
    /// back to its raw bytes. `None` for an empty path list.
    pub fn args_with_paths(&self, prefix: &[&str], paths: &[String]) -> Option<Vec<OsString>> {
        if paths.is_empty() {
            return None;
        }
        let mut args: Vec<OsString> = prefix.iter().map(OsString::from).collect();
        args.extend(paths.iter().map(|path| self.path_os(path)));
        Some(args)
    }

    /// `prefix ++ path` as OsString argv.
    pub fn args_with_path(&self, prefix: &[&str], path: &str) -> Vec<OsString> {
        let mut args: Vec<OsString> = prefix.iter().map(OsString::from).collect();
        args.push(self.path_os(path));
        args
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
        let snapshot = status::parse(&output.stdout)?;
        if let Ok(mut map) = self.raw_paths.lock() {
            for entry in &snapshot.entries {
                if entry.raw_path != entry.path.as_bytes() {
                    map.insert(entry.path.clone(), entry.raw_path.clone());
                }
                if let (Some(orig), Some(raw)) = (&entry.orig_path, &entry.raw_orig_path)
                    && raw != orig.as_bytes()
                {
                    map.insert(orig.clone(), raw.clone());
                }
            }
        }
        Ok(snapshot)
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
        self.diff_with_whitespace(path, staged, context, false)
    }

    /// Like [`Repo::diff`], optionally asking git to ignore whitespace-only
    /// changes (`-w`) for the worktree view.
    pub fn diff_with_whitespace(
        &self,
        path: &str,
        staged: bool,
        context: u32,
        ignore_whitespace: bool,
    ) -> Result<FilePatch, RepoError> {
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
        if ignore_whitespace {
            args.push("-w");
        }
        if staged {
            args.push("--cached");
        }
        args.push("--");
        let mut argv: Vec<OsString> = args.into_iter().map(OsString::from).collect();
        argv.push(self.path_os(path));

        let output = self.git.run_ok(&argv)?;
        let lossy = String::from_utf8_lossy(&output.stdout);
        let (text, truncated) = limit_patch_text(&lossy);
        let mut files = unified::parse(text)?;
        let mut patch = files.drain(..).next().unwrap_or_default();
        patch.truncated = truncated;
        Ok(patch)
    }

    /// The same diff with enough context to contain the whole file, used only
    /// to seed the syntax highlighter. A navigational patch keeps its small
    /// hunks; this one is never shown.
    pub fn diff_full(&self, path: &str, staged: bool) -> Result<FilePatch, RepoError> {
        self.diff(path, staged, 1_000_000)
    }

    /// Diff a file the index has never seen against nothing. The index cannot
    /// answer for an untracked file, so this is what lets the preview show one
    /// instead of a sentence explaining that there is nothing to show.
    /// `--no-index` exits 1 whenever the files differ, which is always here.
    pub fn diff_untracked(&self, path: &str) -> Result<FilePatch, RepoError> {
        let args = self.args_with_path(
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
            ],
            path,
        );
        let output = self.git.run_allowing(&args, &[1])?;
        let lossy = String::from_utf8_lossy(&output.stdout);
        let (text, truncated) = limit_patch_text(&lossy);
        let mut files = unified::parse(text)?;
        let mut patch = files.drain(..).next().unwrap_or_default();
        patch.truncated = truncated;
        Ok(patch)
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

/// One submodule entry from `git submodule status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submodule {
    /// `' '` in sync, `'+'` different commit, `'-'` uninitialised, `'U'` conflict.
    pub status: char,
    pub oid: String,
    pub path: String,
}

impl Repo {
    /// Update a submodule (and initialise it when needed).
    pub fn update_submodule(&self, path: &str) -> Result<String, RepoError> {
        let args = ["submodule", "update", "--init", "--recursive", "--", path];
        self.git().run_ok(&args)?;
        Ok(format!("updated submodule {path}"))
    }

    /// Copy submodule URLs from `.gitmodules` into `.git/config`.
    pub fn sync_submodule(&self, path: &str) -> Result<String, RepoError> {
        let args = ["submodule", "sync", "--recursive", "--", path];
        self.git().run_ok(&args)?;
        Ok(format!("synchronised submodule {path}"))
    }

    /// Submodule paths and their checkout status from `git submodule status`.
    pub fn submodules(&self) -> Result<Vec<Submodule>, RepoError> {
        let output = self
            .git
            .run_ok(&["-c", "core.quotePath=false", "submodule", "status"])?;
        let text = String::from_utf8_lossy(&output.stdout);
        let mut out = Vec::new();
        for line in text.lines() {
            let mut chars = line.chars();
            let Some(first) = chars.next() else { continue };
            let (status, rest) = if matches!(first, ' ' | '+' | '-' | 'U') {
                (first, &line[first.len_utf8()..])
            } else {
                (' ', line)
            };
            let mut parts = rest.splitn(2, ' ');
            let Some(oid) = parts.next() else { continue };
            let Some(tail) = parts.next() else { continue };
            let path = tail.split_whitespace().next().unwrap_or(tail).to_owned();
            if path.is_empty() {
                continue;
            }
            out.push(Submodule {
                status,
                oid: oid.to_owned(),
                path,
            });
        }
        Ok(out)
    }
}

/// One reflog entry shown in the undo-history overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflogEntry {
    pub oid: String,
    pub selector: String,
    pub subject: String,
    pub time: i64,
}

impl Repo {
    /// `git reflog` newest first, for the undo-history view.
    pub fn reflog(&self) -> Result<Vec<ReflogEntry>, RepoError> {
        let text =
            self.git
                .run_text(&["reflog", "--date=unix", "--format=%H%x00%gd%x00%gs%x00%ct"])?;
        let mut out = Vec::new();
        for line in text.lines() {
            let mut parts = line.split('\0');
            let (Some(oid), Some(selector), Some(subject), Some(ts)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            out.push(ReflogEntry {
                oid: oid.to_owned(),
                selector: selector.to_owned(),
                subject: subject.to_owned(),
                time: ts.parse().unwrap_or(0),
            });
        }
        Ok(out)
    }
}
