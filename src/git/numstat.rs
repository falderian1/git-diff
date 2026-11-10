//! `git diff --numstat`: how many lines each file adds and removes.
//!
//! The sidebar shows the same `+3 −1` an editor puts next to a changed file, and
//! it comes from git rather than from reading files: git already knows about
//! renames, binary files and the index, and one call per side covers the whole
//! list.

use std::collections::HashMap;
use std::fmt;

use super::repo::{Repo, RepoError};

/// Lines added and removed in one file. `binary` files have no line counts —
/// git prints `-` for them — so they are recorded as a flag instead of zeros.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stat {
    pub added: u64,
    pub removed: u64,
    pub binary: bool,
}

impl Stat {
    pub fn is_empty(&self) -> bool {
        !self.binary && self.added == 0 && self.removed == 0
    }

    /// Sum two sides of one file: an `MM` entry has staged and unstaged work,
    /// and a directory adds up everything beneath it.
    pub fn merge(self, other: Self) -> Self {
        Self {
            added: self.added + other.added,
            removed: self.removed + other.removed,
            binary: self.binary || other.binary,
        }
    }
}

#[derive(Debug)]
pub enum ParseError {
    BadRecord,
    Utf8,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadRecord => write!(f, "a --numstat record did not have three fields"),
            Self::Utf8 => write!(f, "a path was not valid UTF-8"),
        }
    }
}

impl std::error::Error for ParseError {}

/// Parse `git diff --numstat -z`. One record per file:
///
/// ```text
/// 3\t2\tpath\0            a change
/// 0\t0\t\0old\0new\0      a rename, both paths kept
/// -\t-\timage.png\0       binary
/// ```
///
/// A rename's record has an empty third field; the two paths follow as their own
/// NUL-terminated fields. Both are mapped to the same stat because the list can
/// draw either name depending on the group.
pub fn parse(bytes: &[u8]) -> Result<HashMap<String, Stat>, ParseError> {
    let mut stats = HashMap::new();
    let fields: Vec<&[u8]> = bytes.split(|byte| *byte == 0).collect();
    let mut index = 0;
    while index < fields.len() {
        let field = fields[index];
        if field.is_empty() {
            index += 1;
            continue;
        }
        let record = std::str::from_utf8(field).map_err(|_| ParseError::Utf8)?;
        let mut parts = record.splitn(3, '\t');
        let added = parts.next().ok_or(ParseError::BadRecord)?.to_owned();
        let removed = parts.next().ok_or(ParseError::BadRecord)?.to_owned();
        let path = parts.next().ok_or(ParseError::BadRecord)?;
        let stat = Stat {
            added: number(&added)?,
            removed: number(&removed)?,
            binary: added == "-" || removed == "-",
        };
        if path.is_empty() {
            let old = fields.get(index + 1).ok_or(ParseError::BadRecord)?;
            let new = fields.get(index + 2).ok_or(ParseError::BadRecord)?;
            let old = std::str::from_utf8(old).map_err(|_| ParseError::Utf8)?;
            let new = std::str::from_utf8(new).map_err(|_| ParseError::Utf8)?;
            stats.insert(old.to_owned(), stat);
            stats.insert(new.to_owned(), stat);
            index += 3;
        } else {
            stats.insert(path.to_owned(), stat);
            index += 1;
        }
    }
    Ok(stats)
}

fn number(field: &str) -> Result<u64, ParseError> {
    if field == "-" {
        return Ok(0);
    }
    field.parse().map_err(|_| ParseError::BadRecord)
}

impl Repo {
    /// Line counts for the whole worktree, or for the index when `staged`.
    ///
    /// `--no-ext-diff --no-textconv` for the same reason as everywhere else: a
    /// repository's own attributes must not make git run a stranger's program.
    pub fn numstat(&self, staged: bool) -> Result<HashMap<String, Stat>, RepoError> {
        let mut args = vec![
            "-c",
            "core.quotePath=false",
            "-c",
            "core.fsmonitor=false",
            "diff",
            "--numstat",
            "-z",
            "-M",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
        ];
        if staged {
            args.push("--cached");
        }
        let output = self.git().run(&args)?;
        parse(&output.stdout).map_err(|err| {
            RepoError::Git(super::exec::GitError::Exit {
                argv: vec!["git".to_owned(), "diff".to_owned(), "--numstat".to_owned()],
                code: Some(0),
                stderr: format!("could not parse `git diff --numstat`: {err}"),
            })
        })
    }
}

/// Count an untracked file the way git would if it were staged: every line is an
/// addition. Git reports nothing for these — they are not in the index yet — but
/// the sidebar should still say how big the file is.
///
/// Large files are skipped (the counts are a hint, not an audit) and a NUL byte
/// in the head marks the file binary, which is the same rule git applies.
pub fn count_file(path: &std::path::Path) -> Option<Stat> {
    const LIMIT: u64 = 4 * 1024 * 1024;
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > LIMIT {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.iter().take(8000).any(|byte| *byte == 0) {
        return Some(Stat {
            added: 0,
            removed: 0,
            binary: true,
        });
    }
    let newlines = bytes.iter().filter(|byte| **byte == b'\n').count() as u64;
    let added = if bytes.is_empty() || bytes.ends_with(b"\n") {
        newlines
    } else {
        newlines + 1
    };
    Some(Stat {
        added,
        removed: 0,
        binary: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_plain_change() {
        let stats = parse(b"3\t2\tsrc/main.rs\0").unwrap();
        assert_eq!(
            stats["src/main.rs"],
            Stat {
                added: 3,
                removed: 2,
                binary: false
            }
        );
    }

    #[test]
    fn reads_a_rename_from_both_paths() {
        let stats = parse(b"1\t0\t\0old/name.rs\0new/name.rs\0").unwrap();
        assert_eq!(stats["old/name.rs"].added, 1);
        assert_eq!(stats["new/name.rs"].removed, 0);
    }

    #[test]
    fn marks_a_binary_file_instead_of_counting_it() {
        let stats = parse(b"-\t-\tlogo.png\0").unwrap();
        assert!(stats["logo.png"].binary);
        assert_eq!(stats["logo.png"].added, 0);
    }

    #[test]
    fn keeps_a_path_with_spaces() {
        // `-z` removes git's quoting, so the tab is the only separator.
        let stats = parse(b"2\t2\tmy notes/today.md\0").unwrap();
        assert_eq!(stats["my notes/today.md"].added, 2);
    }

    #[test]
    fn rejects_a_record_that_is_not_three_fields() {
        assert!(matches!(
            parse(b"3\tsrc/main.rs\0"),
            Err(ParseError::BadRecord)
        ));
    }

    #[test]
    fn merges_two_sides_of_one_file() {
        let a = Stat {
            added: 2,
            removed: 0,
            binary: false,
        };
        let b = Stat {
            added: 0,
            removed: 3,
            binary: false,
        };
        assert_eq!(
            a.merge(b),
            Stat {
                added: 2,
                removed: 3,
                binary: false
            }
        );
        assert!(!a.merge(b).is_empty());
        assert!(Stat::default().is_empty());
    }
}
