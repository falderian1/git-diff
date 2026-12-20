//! Thin, predictable wrapper around `git`.

use std::ffi::OsStr;
use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Environment every invocation gets.
///
/// * `LC_ALL=C` — porcelain and `rev-parse` output stays stable and parseable
///   regardless of the user's locale.
/// * `GIT_OPTIONAL_LOCKS=0` — we are a viewer; never make `git status` take
///   `index.lock`, so we cannot block the user's own `git add`/`git commit`.
/// * `GIT_TERMINAL_PROMPT=0` — a prompt we did not draw reads as a hang.
/// * `GIT_PAGER=cat` — we capture stdout ourselves.
///
/// `GIT_OPTIONAL_LOCKS=0` is also what keeps `git status` from rewriting the
/// index, which is why `git/watch.rs` may ignore `.git/index` in its noise
/// filter: our own reads never touch the file the watcher would see.
const BASE_ENV: [(&str, &str); 4] = [
    ("LC_ALL", "C"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_PAGER", "cat"),
];

#[derive(Debug)]
pub enum GitError {
    Spawn {
        argv: Vec<String>,
        source: io::Error,
    },
    Exit {
        argv: Vec<String>,
        code: Option<i32>,
        stderr: String,
    },
    Utf8 {
        argv: Vec<String>,
    },
}

impl GitError {
    fn argv<S: AsRef<OsStr>>(args: &[S]) -> Vec<String> {
        args.iter()
            .map(|arg| arg.as_ref().to_string_lossy().into_owned())
            .collect()
    }
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Spawn { argv, source } => {
                write!(f, "could not run `git {}`: {source}", argv.join(" "))
            }
            Self::Exit { argv, code, stderr } => {
                let code = (*code)
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "signal".into());
                let stderr = stderr.trim();
                if stderr.is_empty() {
                    write!(f, "`git {}` failed with status {code}", argv.join(" "))
                } else {
                    write!(
                        f,
                        "`git {}` failed with status {code}: {stderr}",
                        argv.join(" ")
                    )
                }
            }
            Self::Utf8 { argv } => {
                write!(f, "`git {}` produced non-UTF-8 output", argv.join(" "))
            }
        }
    }
}

impl std::error::Error for GitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Spawn { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// A `git` binary bound to a working directory.
#[derive(Debug, Clone)]
pub struct Git {
    cwd: PathBuf,
}

impl Git {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self { cwd: cwd.into() }
    }

    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// A pre-configured `git <args>` command, for callers that need control the
    /// capture helpers cannot give them: a child whose stderr is streamed line by
    /// line (`git/sync.rs`), or one attached to the real terminal so git can
    /// prompt (`term::passthrough`).
    pub fn command<S: AsRef<OsStr>>(&self, args: &[S]) -> Command {
        let mut command = Command::new("git");
        command
            .arg("--no-pager")
            .args(args)
            .current_dir(&self.cwd)
            .envs(BASE_ENV.iter().copied())
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE");
        command
    }

    /// Run `git <args>` and return the raw [`Output`] whatever the exit status.
    ///
    /// Used where a non-zero exit is an expected answer rather than a failure
    /// (`rev-parse --verify -q HEAD` on an unborn branch).
    pub fn run<S: AsRef<OsStr>>(&self, args: &[S]) -> Result<Output, GitError> {
        let mut command = Command::new("git");
        command
            .arg("--no-pager")
            .args(args)
            .current_dir(&self.cwd)
            .envs(BASE_ENV.iter().copied())
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE");
        command.output().map_err(|source| GitError::Spawn {
            argv: GitError::argv(args),
            source,
        })
    }

    /// Run `git <args>`, mapping a non-zero exit to [`GitError::Exit`].
    pub fn run_ok<S: AsRef<OsStr>>(&self, args: &[S]) -> Result<Output, GitError> {
        let output = self.run(args)?;
        if output.status.success() {
            return Ok(output);
        }
        Err(GitError::Exit {
            argv: GitError::argv(args),
            code: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    /// Run `git <args>` and accept the listed non-zero exit codes as success.
    /// `git diff --no-index` reports "the files differ" as exit 1, which for
    /// that command is the normal answer rather than a failure.
    pub fn run_allowing<S: AsRef<OsStr>>(
        &self,
        args: &[S],
        allowed: &[i32],
    ) -> Result<Output, GitError> {
        let output = self.run(args)?;
        if output.status.success()
            || output
                .status
                .code()
                .is_some_and(|code| allowed.contains(&code))
        {
            return Ok(output);
        }
        Err(GitError::Exit {
            argv: GitError::argv(args),
            code: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    /// Run and require UTF-8 stdout.
    pub fn run_text<S: AsRef<OsStr>>(&self, args: &[S]) -> Result<String, GitError> {
        let output = self.run_ok(args)?;
        String::from_utf8(output.stdout).map_err(|_| GitError::Utf8 {
            argv: GitError::argv(args),
        })
    }

    /// Run `git <args>` with `stdin` piped in. Used for `git apply` (a patch)
    /// and `git commit --file=-` (a message): parameters travel as data, never
    /// as argv or shell text.
    pub fn run_with_input<S: AsRef<OsStr>>(
        &self,
        args: &[S],
        stdin: &[u8],
    ) -> Result<Output, GitError> {
        let mut command = Command::new("git");
        command
            .arg("--no-pager")
            .args(args)
            .current_dir(&self.cwd)
            .envs(BASE_ENV.iter().copied())
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = command.spawn().map_err(|source| GitError::Spawn {
            argv: GitError::argv(args),
            source,
        })?;

        // A patch can be megabytes, so the bytes cannot simply be written
        // before `wait_with_output`: once the pipe buffer fills, git blocks on
        // writing its own output while we block on writing to it. The scoped
        // thread writes while this thread reads stdout/stderr.
        let pipe = child.stdin.take();
        let output = std::thread::scope(move |scope| {
            let writer = pipe.map(|mut pipe| {
                scope.spawn(move || {
                    // git may exit before reading everything (a rejected
                    // patch); a broken pipe is then expected and the exit
                    // status is the real answer. Other write errors surface
                    // the same way, so none of them panic here.
                    let _ = pipe.write_all(stdin);
                    // Dropping the pipe closes git's stdin, which is what
                    // makes git finish reading the last partial buffer.
                })
            });

            let output = child.wait_with_output();
            drop(writer);
            output
        });

        output.map_err(|source| GitError::Spawn {
            argv: GitError::argv(args),
            source,
        })
    }

    /// [`Self::run_with_input`] plus the non-zero-exit check of
    /// [`Self::run_ok`].
    pub fn run_ok_with_input<S: AsRef<OsStr>>(
        &self,
        args: &[S],
        stdin: &[u8],
    ) -> Result<Output, GitError> {
        let output = self.run_with_input(args, stdin)?;
        if output.status.success() {
            return Ok(output);
        }
        Err(GitError::Exit {
            argv: GitError::argv(args),
            code: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_missing_directory_without_panicking() {
        let git = Git::new("/definitely/not/a/directory/for/git-diff-tests");
        let err = git.run_ok(&["status"]).expect_err("cwd does not exist");
        // Either the spawn fails or git itself fails; both must be an error
        // value, never a panic or a silent Ok.
        assert!(matches!(
            err,
            GitError::Spawn { .. } | GitError::Exit { .. }
        ));
    }
}
