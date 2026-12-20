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
    // Raw bytes behind each lossy key: two undecodable paths must not collapse
    // into one replacement-character key and silently merge their stats.
    let mut seen: HashMap<String, Vec<u8>> = HashMap::new();
    let fields: Vec<&[u8]> = bytes.split(|byte| *byte == 0).collect();
    let mut index = 0;
    while index < fields.len() {
        let field = fields[index];
        index += 1;
        if field.is_empty() {
            continue;
        }

        // `splitn` on bytes keeps tabs inside the path; decoding the whole
        // record would let one undecodable path reject every other file.
        let mut parts = field.splitn(3, |byte| *byte == b'\t');
        let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };

        // A rename reports an empty path and puts both paths in the next two
        // fields. Consume them before validating the counts so the next record
        // stays aligned even when this one is malformed.
        let paths: Vec<&[u8]> = if path.is_empty() {
            let (Some(old), Some(new)) = (fields.get(index), fields.get(index + 1)) else {
                continue;
            };
            index += 2;
            vec![old, new]
        } else {
            vec![path]
        };

        let binary = added == b"-" || removed == b"-";
        let (Some(added), Some(removed)) = (number(added), number(removed)) else {
            continue;
        };
        let stat = Stat {
            added,
            removed,
            binary,
        };
        for path in paths {
            insert(&mut stats, &mut seen, path, stat);
        }
    }
    Ok(stats)
}

/// Insert one path's stat unless its lossy key is already spoken for by
/// different bytes. Valid UTF-8 keys keep their exact spelling; undecodable
/// ones are shown with replacement characters rather than dropping the file.
fn insert(
    stats: &mut HashMap<String, Stat>,
    seen: &mut HashMap<String, Vec<u8>>,
    path: &[u8],
    stat: Stat,
) {
    let key = String::from_utf8_lossy(path).into_owned();
    if seen.get(&key).is_some_and(|raw| raw != path) {
        return;
    }
    seen.insert(key.clone(), path.to_vec());
    stats.insert(key, stat);
}

fn number(field: &[u8]) -> Option<u64> {
    if field == b"-" {
        return Some(0);
    }
    std::str::from_utf8(field).ok()?.parse().ok()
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
    fn skips_a_record_that_is_not_three_fields() {
        let stats = parse(b"3\tsrc/main.rs\0").unwrap();
        assert!(stats.is_empty());
        // One bad record must not hide the good ones around it.
        let stats = parse(b"3\t2\tsrc/main.rs\0bad\0-\t-\tlogo.png\0").unwrap();
        assert_eq!(stats["src/main.rs"].added, 3);
        assert!(stats["logo.png"].binary);
    }

    #[test]
    fn undecodable_paths_are_lossy_without_hiding_other_files() {
        let stats = parse(b"2\t1\tbad-\xff-name\0-\t-\tlogo.png\0").unwrap();
        assert_eq!(stats["bad-\u{fffd}-name"].added, 2);
        assert!(stats["logo.png"].binary);
    }

    #[test]
    fn lossy_keys_from_different_paths_do_not_merge() {
        let stats = parse(b"1\t0\tbad-\xff-a\x002\t0\tbad-\xfe-a\0").unwrap();
        // Both collapse to the same replacement-character key; the first one
        // wins rather than the counts being silently summed or overwritten.
        assert_eq!(stats["bad-\u{fffd}-a"].added, 1);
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
