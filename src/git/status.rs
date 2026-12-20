//! Parser for `git status --porcelain=v2 --branch -z`.
//!
//! Why v2 and not v1: v2 reports the index and worktree states separately as
//! `X`/`Y` (so "staged + further modified" is expressible), gives rename
//! similarity, and distinguishes unmerged entries. Why `-z`: paths are
//! NUL-separated, so newlines, tabs and non-UTF-8 bytes in filenames cannot
//! break the record structure; we lose nothing because we render lossily.
//!
//! Record grammar (paths here are relative to the repository root):
//!
//! ```text
//! 1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>
//! 2 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <X><score> <path><NUL><origPath>
//! u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>
//! ? <path>
//! ! <path>
//! # branch.oid <oid> | # branch.head <head> | # branch.upstream <up> | # branch.ab +<a> -<b>
//! ```

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Head {
    /// On a branch that has at least one commit.
    Branch(String),
    /// `HEAD` points at a commit directly.
    Detached(String),
    /// On a branch with no commits yet.
    Unborn(String),
}

impl Head {
    /// The branch name, when HEAD is on a branch — including an unborn one, so
    /// "publish this branch" works on the first commit too.
    pub fn branch_name(&self) -> Option<&str> {
        match self {
            Self::Branch(name) | Self::Unborn(name) => Some(name),
            Self::Detached(_) => None,
        }
    }
}

impl fmt::Display for Head {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Branch(name) | Self::Unborn(name) => f.write_str(name),
            Self::Detached(oid) => {
                let short: String = oid.chars().take(7).collect();
                write!(f, "detached at {short}")
            }
        }
    }
}

impl Head {
    pub fn is_unborn(&self) -> bool {
        matches!(self, Self::Unborn(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Tracked change, possibly a rename (see `orig_path`).
    Tracked,
    /// Unmerged: both sides changed the same path.
    Unmerged,
    /// Not tracked by git.
    Untracked,
    /// Matched by an ignore rule (only with `--ignored`).
    Ignored,
}

/// One path from the status output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    /// Raw bytes of `path` from git, used for argv and filesystem access when
    /// the name is not valid UTF-8 (the display string is lossy).
    pub raw_path: Vec<u8>,
    /// Set for renames and copies (`R`/`C` in either column).
    pub orig_path: Option<String>,
    pub raw_orig_path: Option<Vec<u8>>,
    /// Index (`X`) and worktree (`Y`) state; `.` means unmodified.
    pub xy: (char, char),
    pub kind: Kind,
}

/// The remaining bytes after the `spaces`-th space separator of a record.
fn raw_after_spaces(record: &[u8], spaces: usize) -> Option<&[u8]> {
    let mut seen = 0;
    for (index, byte) in record.iter().enumerate() {
        if *byte == b' ' {
            seen += 1;
            if seen == spaces {
                return Some(&record[index + 1..]);
            }
        }
    }
    None
}

impl Entry {
    pub fn staged(&self) -> bool {
        self.kind == Kind::Tracked && self.xy.0 != '.'
    }

    pub fn unstaged(&self) -> bool {
        self.kind == Kind::Tracked && self.xy.1 != '.'
    }

    /// The letter to show in a one-character status column.
    pub fn indicator(&self) -> char {
        match self.kind {
            Kind::Untracked => '?',
            Kind::Unmerged => 'U',
            Kind::Ignored => '!',
            Kind::Tracked => {
                if self.xy.0 != '.' && self.xy.1 != '.' {
                    // Both stages carry a change: show the worktree one, the
                    // index change is visible in the "Staged" group too.
                    self.xy.1
                } else if self.xy.0 != '.' {
                    self.xy.0
                } else {
                    self.xy.1
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub head: Head,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub entries: Vec<Entry>,
}

impl Snapshot {
    pub fn counts(&self) -> Counts {
        let mut counts = Counts::default();
        for entry in &self.entries {
            match entry.kind {
                Kind::Unmerged => counts.conflicts += 1,
                Kind::Untracked => counts.untracked += 1,
                Kind::Ignored => {}
                Kind::Tracked => {
                    if entry.staged() {
                        counts.staged += 1;
                    }
                    if entry.unstaged() {
                        counts.changes += 1;
                    }
                }
            }
        }
        counts
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub staged: usize,
    pub changes: usize,
    pub conflicts: usize,
    pub untracked: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub record: String,
    pub reason: &'static str,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bad status record ({}) : {}", self.reason, self.record)
    }
}

impl std::error::Error for ParseError {}

/// Parse the NUL-separated body of `git status --porcelain=v2 --branch -z`.
pub fn parse(raw: &[u8]) -> Result<Snapshot, ParseError> {
    let mut snapshot = Snapshot {
        head: Head::Unborn("HEAD".to_owned()),
        upstream: None,
        ahead: 0,
        behind: 0,
        entries: Vec::new(),
    };

    let mut saw_head = false;
    let mut unborn = false;
    let mut oid: Option<String> = None;
    let records: Vec<&[u8]> = raw.split(|byte| *byte == 0).collect();
    let mut index = 0;

    while index < records.len() {
        let record = records[index];
        index += 1;
        if record.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(record);
        let kind = record[0];

        match kind {
            b'#' => {
                parse_header(&text, &mut snapshot, &mut saw_head, &mut unborn, &mut oid)?;
            }
            b'1' | b'2' => {
                let renamed_record = kind == b'2';
                // `1` has 9 space-separated fields, `2` has 10: the rename
                // record inserts `<X><score>` before the path.
                let field_count = if renamed_record { 10 } else { 9 };
                let fields: Vec<&str> = text.splitn(field_count, ' ').collect();
                if fields.len() < field_count {
                    return Err(bad(&text, "too few fields in an ordinary change record"));
                }
                let (x, y) = xy(fields[1]).ok_or_else(|| bad(&text, "bad XY field"))?;
                let path = fields[field_count - 1].to_owned();
                let raw_path_owned = raw_after_spaces(record, if renamed_record { 9 } else { 8 })
                    .unwrap_or_default()
                    .to_vec();

                let (orig_path, raw_orig_path) = if renamed_record {
                    // In `-z` mode the original path is its own NUL-terminated
                    // field, i.e. the next record.
                    let raw = records.get(index).copied().unwrap_or_default();
                    let orig = String::from_utf8_lossy(raw).into_owned();
                    index += 1;
                    match orig {
                        orig if !orig.is_empty() => (Some(orig), Some(raw.to_vec())),
                        _ => return Err(bad(&text, "rename record without an original path")),
                    }
                } else if x == 'R' || x == 'C' || y == 'R' || y == 'C' {
                    return Err(bad(&text, "rename flags on a non-rename record"));
                } else {
                    (None, None)
                };

                snapshot.entries.push(Entry {
                    path,
                    raw_path: raw_path_owned,
                    orig_path,
                    raw_orig_path,
                    xy: (x, y),
                    kind: Kind::Tracked,
                });
            }
            b'u' => {
                let fields: Vec<&str> = text.splitn(11, ' ').collect();
                if fields.len() < 11 {
                    return Err(bad(&text, "expected 11 fields in an unmerged record"));
                }
                let (x, y) = xy(fields[1]).ok_or_else(|| bad(&text, "bad XY field"))?;
                snapshot.entries.push(Entry {
                    path: fields[10].to_owned(),
                    raw_path: raw_after_spaces(record, 10).unwrap_or_default().to_vec(),
                    orig_path: None,
                    raw_orig_path: None,
                    xy: (x, y),
                    kind: Kind::Unmerged,
                });
            }
            b'?' | b'!' => {
                let path = text.split_once(' ').map(|(_, path)| path).unwrap_or("");
                if path.is_empty() {
                    return Err(bad(&text, "path-less untracked/ignored record"));
                }
                snapshot.entries.push(Entry {
                    path: path.to_owned(),
                    raw_path: raw_after_spaces(record, 1).unwrap_or_default().to_vec(),
                    orig_path: None,
                    raw_orig_path: None,
                    xy: ('.', '.'),
                    kind: if kind == b'?' {
                        Kind::Untracked
                    } else {
                        Kind::Ignored
                    },
                });
            }
            _ => return Err(bad(&text, "unknown record type")),
        }
    }

    if !saw_head {
        // `--branch` always emits `# branch.head`/`oid`; a missing one means the
        // caller did not pass it, and every branch display would lie.
        return Err(ParseError {
            record: String::from("# branch.*"),
            reason: "no branch headers; did the caller pass --branch?",
        });
    }

    Ok(snapshot)
}

fn parse_header(
    text: &str,
    snapshot: &mut Snapshot,
    saw_head: &mut bool,
    unborn: &mut bool,
    oid: &mut Option<String>,
) -> Result<(), ParseError> {
    let Some(rest) = text.strip_prefix("# ") else {
        return Err(bad(text, "malformed header"));
    };
    let Some((key, value)) = rest.split_once(' ') else {
        return Err(bad(text, "header without a value"));
    };

    match key {
        "branch.oid" => {
            if value == "(initial)" {
                // The branch name is not known yet; `branch.head` carries it.
                *unborn = true;
            } else {
                *oid = Some(value.to_owned());
            }
        }
        "branch.head" => {
            *saw_head = true;
            let is_unborn = *unborn;
            snapshot.head = match value {
                "(detached)" => Head::Detached(oid.clone().unwrap_or_default()),
                name if is_unborn => Head::Unborn(name.to_owned()),
                name => Head::Branch(name.to_owned()),
            };
        }
        "branch.upstream" => snapshot.upstream = Some(value.to_owned()),
        "branch.ab" => {
            let mut parts = value.split(' ');
            let ahead = parts.next().unwrap_or("+0");
            let behind = parts.next().unwrap_or("-0");
            snapshot.ahead = ahead
                .strip_prefix('+')
                .and_then(|n| n.parse().ok())
                .ok_or_else(|| bad(text, "bad ahead count"))?;
            snapshot.behind = behind
                .strip_prefix('-')
                .and_then(|n| n.parse().ok())
                .ok_or_else(|| bad(text, "bad behind count"))?;
        }
        // Unknown `#` keys are explicitly allowed: git adds them over time and
        // an unknown key must never break the view.
        _ => {}
    }

    Ok(())
}

fn xy(field: &str) -> Option<(char, char)> {
    let mut chars = field.chars();
    let x = chars.next()?;
    let y = chars.next()?;
    if chars.next().is_some() || !is_status(x) || !is_status(y) {
        return None;
    }
    Some((x, y))
}

fn is_status(c: char) -> bool {
    matches!(c, '.' | 'M' | 'T' | 'A' | 'D' | 'R' | 'C' | 'U')
}

fn bad(record: &str, reason: &'static str) -> ParseError {
    ParseError {
        record: record.to_owned(),
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &[u8] = b"# branch.oid 1234567890abcdef1234567890abcdef12345678\0\
# branch.head main\0\
# branch.upstream origin/main\0\
# branch.ab +2 -1\0\
1 .M N... 100644 100644 100644 aaaa bbbb src/lib.rs\0\
1 M. N... 100644 100644 100644 aaaa bbbb README.md\0\
1 MM N... 100644 100644 100644 aaaa bbbb Cargo.toml\0\
2 R. N... 100644 100644 100644 aaaa bbbb R100 src/new.rs\0src/old.rs\0\
u UU N... 100644 100644 100644 100644 aaaa bbbb cccc conflict.txt\0\
? notes.txt\0";

    #[test]
    fn parses_branch_headers_and_counts() {
        let snapshot = parse(FIXTURE).expect("fixture should parse");
        assert_eq!(snapshot.head, Head::Branch("main".to_owned()));
        assert_eq!(snapshot.upstream.as_deref(), Some("origin/main"));
        assert_eq!((snapshot.ahead, snapshot.behind), (2, 1));
        let counts = snapshot.counts();
        assert_eq!(counts.staged, 3); // M., MM and the rename R.
        assert_eq!(counts.changes, 2); // .M and MM
        assert_eq!(counts.untracked, 1);
        assert_eq!(counts.conflicts, 1);
    }

    #[test]
    fn parses_rename_original_path() {
        let snapshot = parse(FIXTURE).unwrap();
        let renamed = snapshot
            .entries
            .iter()
            .find(|entry| entry.path == "src/new.rs")
            .expect("rename record missing");
        assert_eq!(renamed.orig_path.as_deref(), Some("src/old.rs"));
        assert_eq!(renamed.indicator(), 'R');
    }

    #[test]
    fn unborn_branch_is_recognised() {
        let raw = b"# branch.oid (initial)\0# branch.head main\0? a.txt\0";
        let snapshot = parse(raw).unwrap();
        assert!(snapshot.head.is_unborn());
        assert_eq!(snapshot.counts().untracked, 1);
    }

    #[test]
    fn rejects_missing_branch_headers() {
        let err = parse(b"? a.txt\0").expect_err("--branch output is mandatory");
        assert_eq!(
            err.reason,
            "no branch headers; did the caller pass --branch?"
        );
    }

    #[test]
    fn rejects_unknown_record_type() {
        let raw = b"# branch.head main\0Z something\0";
        assert!(parse(raw).is_err());
    }

    #[test]
    fn accepts_empty_status() {
        let raw = b"# branch.oid abc\0# branch.head main\0";
        let snapshot = parse(raw).unwrap();
        assert!(snapshot.entries.is_empty());
        assert_eq!(snapshot.counts(), Counts::default());
    }
}
