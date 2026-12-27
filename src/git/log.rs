//! Parsing `git log` and `git show --numstat` output into commits.
//!
//! History and the inspector are two different git commands, so they share one
//! record grammar. Both invocations ask git for a pretty record whose fields
//! are separated by `\x1f` and prefixed by `\x1e`:
//!
//! ```text
//! \x1e<oid>\x1f<parents>\x1f<author>\x1f<email>\x1f<at>\x1f<subject>\x1f<body>\x1f<decorations>\n
//! ```
//!
//! The control characters are the point: a subject or a body may contain any
//! printable text, including `:` or `|`, without disturbing the field layout.
//! `--numstat -z` appends NUL-terminated stat entries after that header, where a
//! rename is `insertions\tdeletions\t\0old\0new\0` and a binary file reports
//! `-` in place of both counts.
//!
//! Parsing is total: malformed output yields [`ParseError`], never a panic. The
//! one thing it cannot rescue is a commit whose message or author is not UTF-8;
//! git copies those bytes verbatim, so such a page fails with
//! [`ParseError::Utf8`] instead of showing mojibake.

use std::fmt;

use super::exec::GitError;
use super::repo::{Repo, RepoError};

/// Byte git emits before every record (`%x1e`, ASCII "record separator").
const RECORD: u8 = 0x1e;
/// Byte between the fields of a record (`%x1f`, ASCII "unit separator").
const FIELD: u8 = 0x1f;
/// The pretty format both commands are asked for; field order is fixed and is
/// the contract [`parse`] reads.
const FORMAT: &str = "--format=%x1e%H%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%s%x1f%b%x1f%D";

/// How many commits one page of history holds unless the caller asks otherwise.
pub const PAGE_SIZE: usize = 200;

/// Narrow a history listing.
///
/// An empty (or absent) value never reaches git: `git log --author=` with an
/// empty argument matches nothing, which would read as "the repository has no
/// commits" rather than "no filter".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogFilter {
    /// `--author=<pattern>`: a regexp matched against the author line.
    pub author: Option<String>,
    /// `--grep=<pattern>`: a regexp matched against the commit message.
    pub grep: Option<String>,
    /// A path: only commits touching it are listed.
    pub path: Option<String>,
    /// `-S<text>`: only commits whose diff changes the number of occurrences of
    /// the text — the pickaxe, which finds code by what it added or removed.
    pub pickaxe: Option<String>,
    /// A branch, tag or ref limiting the history (`main`, `origin/main`).
    pub branch: Option<String>,
    /// A revision range such as `main..feature`.
    pub range: Option<String>,
    /// `--since=<date>`.
    pub since: Option<String>,
    /// `--until=<date>`.
    pub until: Option<String>,
}

impl LogFilter {
    /// No filtering at all.
    pub fn new() -> Self {
        Self::default()
    }

    /// True when no filter would be passed to git.
    pub fn is_empty(&self) -> bool {
        self.author.as_deref().is_none_or(str::is_empty)
            && self.grep.as_deref().is_none_or(str::is_empty)
            && self.path.as_deref().is_none_or(str::is_empty)
            && self.pickaxe.as_deref().is_none_or(str::is_empty)
            && self.branch.as_deref().is_none_or(str::is_empty)
            && self.range.as_deref().is_none_or(str::is_empty)
            && self.since.as_deref().is_none_or(str::is_empty)
            && self.until.as_deref().is_none_or(str::is_empty)
    }
}

/// One commit as the history list and the inspector need it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Commit {
    /// Full 40-hex object id.
    pub oid: String,
    /// Parent oids, oldest first; empty for a root commit and two entries (or
    /// more) for a merge.
    pub parents: Vec<String>,
    /// Author name (`%an`), not the committer: history attributes work to the
    /// person who wrote it.
    pub author: String,
    /// Author email (`%ae`).
    pub email: String,
    /// Author timestamp, seconds since the Unix epoch (`%at`). Signed because
    /// commits with dates before 1970 exist.
    pub time: i64,
    /// First line of the message (`%s`).
    pub subject: String,
    /// Everything after the first line (`%b`), with trailing blank lines
    /// removed. Newlines inside the text are preserved.
    pub body: String,
    /// Decorations verbatim (`%D`), e.g. `HEAD -> main`, `tag: v1.0`,
    /// `origin/main`. Branch, tag and remote names are not re-encoded.
    pub refs: Vec<String>,
}

impl Commit {
    /// First 7 characters of the oid — git's usual abbreviation, used in the
    /// list view and in messages.
    pub fn short(&self) -> &str {
        let end = self
            .oid
            .char_indices()
            .nth(7)
            .map_or(self.oid.len(), |(index, _)| index);
        &self.oid[..end]
    }

    /// True when `HEAD` is one of the decorations, i.e. this commit is checked
    /// out. Detached `HEAD` decorates the commit as plain `HEAD`; a branch
    /// point reads `HEAD -> main`.
    pub fn is_head(&self) -> bool {
        self.refs
            .iter()
            .any(|reference| reference == "HEAD" || reference.starts_with("HEAD -> "))
    }
}

/// One file's contribution to a commit, from `--numstat`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileStat {
    /// Repository-relative path to show; for a rename this is the new path.
    pub path: String,
    /// Raw bytes of the path from git, for non-UTF-8 names.
    pub raw_path: Vec<u8>,
    /// Added lines; 0 for a binary file.
    pub insertions: u64,
    /// Removed lines; 0 for a binary file.
    pub deletions: u64,
    /// git calls the file binary (it saw a NUL byte), so it reports no counts.
    pub binary: bool,
    /// The previous path of a rename, otherwise `None`.
    pub old_path: Option<String>,
    /// Raw bytes of the previous path of a rename.
    pub old_raw_path: Option<Vec<u8>>,
}

/// A commit plus its per-file `--numstat` data, for the inspector pane.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Detail {
    /// The commit itself, including its full message.
    pub commit: Commit,
    /// One entry per changed file, in the order git reported them.
    pub files: Vec<FileStat>,
    /// Sum of [`FileStat::insertions`] over `files`.
    pub insertions: u64,
    /// Sum of [`FileStat::deletions`] over `files`.
    pub deletions: u64,
}

/// One page of history, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    /// At most as many commits as the caller asked for.
    pub commits: Vec<Commit>,
    /// True when git had at least one more commit after this page.
    pub has_more: bool,
}

/// Why a commit stream could not be understood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseError {
    /// A record was structurally wrong; the payload names the field that was
    /// missing or malformed (`"time"` for a non-numeric `%at`).
    BadRecord(&'static str),
    /// A field of a record was not valid UTF-8. Paths in numstat are the one
    /// exception: they are rendered lossily instead.
    Utf8,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadRecord(reason) => write!(f, "bad log record: {reason}"),
            Self::Utf8 => f.write_str("a log record is not valid UTF-8"),
        }
    }
}

impl std::error::Error for ParseError {}

/// Parse the concatenated records produced by the `--format` string above.
///
/// Each record may be terminated by a newline (as `git log` does) or, for
/// `-z` output, by NUL; both are normalised away. Empty input is an empty
/// history, not an error.
pub fn parse(raw: &[u8]) -> Result<Vec<Commit>, ParseError> {
    let mut commits = Vec::new();
    for record in raw.split(|byte| *byte == RECORD) {
        let record = trim_record_tail(record);
        if record.is_empty() {
            // The chunk before the first `\x1e`, and the blank chunk after a
            // final newline, are separators rather than records.
            continue;
        }
        commits.push(parse_commit(record)?);
    }
    Ok(commits)
}

impl Repo {
    /// One page of history, newest first.
    ///
    /// One extra commit is fetched so [`Page::has_more`] is a fact rather than
    /// a guess. On an unborn branch there is no history to ask git for: `git
    /// log` would fail ("does not have any commits yet"), so the empty page is
    /// returned without invoking it.
    pub fn log(&self, skip: usize, count: usize, filter: &LogFilter) -> Result<Page, RepoError> {
        if !self.head_exists()? {
            return Ok(Page::default());
        }

        let max_count = format!("--max-count={}", count.saturating_add(1));
        let skip_arg = format!("--skip={skip}");
        let mut args = vec![
            "-c",
            "core.quotePath=false",
            "log",
            "--topo-order",
            "-M",
            "--no-color",
            max_count.as_str(),
            skip_arg.as_str(),
            FORMAT,
        ];

        // Filters are built into their own argv entries; nothing is ever
        // concatenated into a command line.
        let mut filters: Vec<String> = Vec::new();
        for (label, value) in [
            ("branch", filter.branch.as_deref()),
            ("range", filter.range.as_deref()),
        ] {
            if let Some(value) = value.filter(|value| !value.is_empty()) {
                if value.starts_with('-') {
                    return Err(RepoError::Git(GitError::Spawn {
                        argv: vec!["log".to_owned(), value.to_owned()],
                        source: std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            format!("refusing {label} {value:?}: leading `-` reads as an option"),
                        ),
                    }));
                }
                filters.push(value.to_owned());
            }
        }
        if let Some(author) = filter.author.as_deref().filter(|value| !value.is_empty()) {
            filters.push(format!("--author={author}"));
        }
        if let Some(grep) = filter.grep.as_deref().filter(|value| !value.is_empty()) {
            filters.push(format!("--grep={grep}"));
        }
        if let Some(text) = filter.pickaxe.as_deref().filter(|value| !value.is_empty()) {
            filters.push(format!("-S{text}"));
        }
        if let Some(since) = filter.since.as_deref().filter(|value| !value.is_empty()) {
            filters.push(format!("--since={since}"));
        }
        if let Some(until) = filter.until.as_deref().filter(|value| !value.is_empty()) {
            filters.push(format!("--until={until}"));
        }
        if let Some(path) = filter.path.as_deref().filter(|value| !value.is_empty()) {
            filters.push("--".to_owned());
            filters.push(path.to_owned());
        }
        args.extend(filters.iter().map(String::as_str));

        let output = self.git().run_ok(&args)?;
        let mut commits = parse(&output.stdout).map_err(|err| failure(err, &args))?;
        let has_more = commits.len() > count;
        commits.truncate(count);
        Ok(Page { commits, has_more })
    }

    /// Full message plus per-file numstat for one commit, for the inspector.
    ///
    /// `oid` comes from a [`Commit`] and is placed after `--end-of-options`, so
    /// even a revision string starting with `-` is treated as a revision, never
    /// as an option.
    /// `git blame --line-porcelain`: who last touched each line of a file.
    ///
    /// `--line-porcelain` repeats the full metadata for every line, which is
    /// wasteful to read but trivial to parse — no state has to survive from one
    /// hunk to the next, so a line can never be attributed to the wrong commit.
    /// Latest commit messages, newest first, for the composer picker.
    pub fn recent_messages(&self, count: usize) -> Result<Vec<String>, RepoError> {
        if !self.head_exists()? {
            return Ok(Vec::new());
        }
        let format = "--format=%B%x1e";
        let max = format!("-n{}", count.max(1));
        let text = self.git().run_text(&["log", &max, "--no-color", format])?;
        Ok(text
            .split('\x1e')
            .map(str::trim)
            .filter(|message| !message.is_empty())
            .map(str::to_owned)
            .collect())
    }

    pub fn blame(&self, path: &str) -> Result<Vec<BlameLine>, RepoError> {
        let args = self.args_with_path(
            &[
                "-c",
                "core.quotePath=false",
                "blame",
                "--line-porcelain",
                "--",
            ],
            path,
        );
        let output = self.git().run_ok(&args)?;
        Ok(parse_blame(&String::from_utf8_lossy(&output.stdout)))
    }

    pub fn commit_detail(&self, oid: &str) -> Result<Detail, RepoError> {
        let args = [
            "-c",
            "core.quotePath=false",
            "show",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--numstat",
            "-M",
            "-z",
            FORMAT,
            "--end-of-options",
            oid,
        ];
        let output = self.git().run_ok(&args)?;
        let detail = parse_detail(&output.stdout).map_err(|err| failure(err, &args))?;
        if let Ok(mut map) = self.raw_paths.lock() {
            for file in &detail.files {
                if file.raw_path != file.path.as_bytes() {
                    map.insert(file.path.clone(), file.raw_path.clone());
                }
                if let (Some(old), Some(raw)) = (&file.old_path, &file.old_raw_path)
                    && raw != old.as_bytes()
                {
                    map.insert(old.clone(), raw.clone());
                }
            }
        }
        Ok(detail)
    }
}

/// One line of `git blame --line-porcelain`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameLine {
    pub oid: String,
    pub author: String,
    pub summary: String,
    /// 1-based line number in the blamed file.
    pub line: usize,
    pub text: String,
}

fn parse_blame(text: &str) -> Vec<BlameLine> {
    let mut lines: Vec<BlameLine> = Vec::new();
    let mut oid = String::new();
    let mut author = String::new();
    let mut summary = String::new();
    for raw in text.lines() {
        if let Some(content) = raw.strip_prefix('\t') {
            if !oid.is_empty() {
                lines.push(BlameLine {
                    oid: oid.clone(),
                    author: author.clone(),
                    summary: summary.clone(),
                    line: lines.len() + 1,
                    text: content.to_owned(),
                });
            }
            continue;
        }
        if let Some(rest) = raw.strip_prefix("author ") {
            author = rest.to_owned();
        } else if let Some(rest) = raw.strip_prefix("summary ") {
            summary = rest.to_owned();
        } else {
            let mut fields = raw.split_whitespace();
            if let Some(first) = fields.next()
                && (first.len() == 40 || first.len() == 64)
                && first.chars().all(|c| c.is_ascii_hexdigit())
                && fields.next().is_some()
            {
                oid = first.to_owned();
                author.clear();
                summary.clear();
            }
        }
    }
    lines
}

/// Report a parse failure through [`RepoError`].
///
/// `repo.rs`, which owns `RepoError`, has no log-specific variant and is not
/// this module's to edit, so — as `write.rs` does for filesystem errors — the
/// failure rides on the closest existing variant: a non-UTF-8 field is exactly
/// [`GitError::Utf8`], and a malformed record is a local "this output cannot be
/// used" error, expressed as an `InvalidData` spawn error (the same shape
/// `write.rs` gives an empty commit message).
fn failure(err: ParseError, args: &[&str]) -> RepoError {
    match err {
        ParseError::Utf8 => RepoError::Git(GitError::Utf8 { argv: argv(args) }),
        ParseError::BadRecord(reason) => RepoError::Git(GitError::Spawn {
            argv: argv(args),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("could not parse git's output: {reason}"),
            ),
        }),
    }
}

fn argv(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}

/// Drop the newline(s) and NULs that terminate a record.
fn trim_record_tail(record: &[u8]) -> &[u8] {
    let mut end = record.len();
    while end > 0 && matches!(record[end - 1], b'\n' | b'\r' | 0) {
        end -= 1;
    }
    &record[..end]
}

/// Parse the eight `\x1f`-separated fields of one header record.
fn parse_commit(record: &[u8]) -> Result<Commit, ParseError> {
    // `splitn` keeps an unexpected `\x1f` inside the last field rather than
    // silently shifting every field after it.
    let parts: Vec<&[u8]> = record.splitn(8, |byte| *byte == FIELD).collect();
    let [oid, parents, author, email, time, subject, body, refs] = parts.as_slice() else {
        return Err(ParseError::BadRecord("field separators"));
    };

    Ok(Commit {
        oid: text(oid)?.to_owned(),
        parents: text(parents)?
            .split(' ')
            .filter(|parent| !parent.is_empty())
            .map(str::to_owned)
            .collect(),
        author: text(author)?.to_owned(),
        email: text(email)?.to_owned(),
        time: text(time)?
            .trim()
            .parse()
            .map_err(|_| ParseError::BadRecord("time"))?,
        subject: text(subject)?.to_owned(),
        // `%b` carries the raw body, including any blank lines the author left
        // at the end; they are formatting, not content, so they are trimmed.
        body: text(body)?.trim_end_matches(['\n', '\r']).to_owned(),
        refs: parse_refs(text(refs)?),
    })
}

/// Split a `%D` decoration into individual refs.
fn parse_refs(decoration: &str) -> Vec<String> {
    decoration
        .split(", ")
        .map(str::trim)
        .filter(|reference| !reference.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Parse `git show --numstat -z --format=<header>` output for one commit.
fn parse_detail(raw: &[u8]) -> Result<Detail, ParseError> {
    let start = raw
        .iter()
        .position(|byte| *byte == RECORD)
        .ok_or(ParseError::BadRecord("record separator"))?;
    let rest = &raw[start + 1..];

    // With `-z`, the pretty header is NUL-terminated; prefer that so a body
    // containing newlines stays whole. Fall back to a newline only for output
    // that has no NUL at all.
    let end = rest
        .iter()
        .position(|byte| *byte == 0)
        .or_else(|| rest.iter().position(|byte| *byte == b'\n'))
        .unwrap_or(rest.len());
    let commit = parse_commit(&rest[..end])?;

    let mut tail = &rest[end..];
    while tail.first().is_some_and(|byte| matches!(*byte, 0 | b'\n')) {
        tail = &tail[1..];
    }

    let entries: Vec<&[u8]> = tail.split(|byte| *byte == 0).collect();
    let mut files = Vec::new();
    let mut insertions = 0u64;
    let mut deletions = 0u64;
    let mut index = 0;

    while index < entries.len() {
        let entry = entries[index];
        index += 1;
        if entry.is_empty() {
            // The trailing NUL leaves an empty chunk behind.
            continue;
        }

        let fields: Vec<&[u8]> = entry.splitn(3, |byte| *byte == b'\t').collect();
        let [ins, del, path] = fields.as_slice() else {
            return Err(ParseError::BadRecord("numstat fields"));
        };

        let binary = *ins == b"-" && *del == b"-";
        let added = if binary { 0 } else { count(ins)? };
        let removed = if binary { 0 } else { count(del)? };

        // Under `-z` a rename reports an empty path and puts the old and the
        // new path in the following two NUL-terminated chunks.
        let (path, raw_path, old_path, old_raw_path) = if path.is_empty() {
            let old = entries
                .get(index)
                .ok_or(ParseError::BadRecord("rename path"))?;
            let new = entries
                .get(index + 1)
                .ok_or(ParseError::BadRecord("rename path"))?;
            index += 2;
            (
                lossy(new),
                new.to_vec(),
                Some(lossy(old)),
                Some(old.to_vec()),
            )
        } else {
            (lossy(path), path.to_vec(), None, None)
        };

        insertions += added;
        deletions += removed;
        files.push(FileStat {
            path,
            raw_path,
            insertions: added,
            deletions: removed,
            binary,
            old_path,
            old_raw_path,
        });
    }

    Ok(Detail {
        commit,
        files,
        insertions,
        deletions,
    })
}

fn text(raw: &[u8]) -> Result<&str, ParseError> {
    std::str::from_utf8(raw).map_err(|_| ParseError::Utf8)
}

fn lossy(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw).into_owned()
}

fn count(raw: &[u8]) -> Result<u64, ParseError> {
    text(raw)?
        .trim()
        .parse()
        .map_err(|_| ParseError::BadRecord("numstat count"))
}
