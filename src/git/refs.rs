//! Local branches, remote-tracking branches, tags and remotes: the data the
//! branches pane draws, and the actions it drives.
//!
//! The rules of the neighbouring modules hold here too:
//!
//! * No shell: everything is an `argv` array, so a name that contains a space,
//!   a quote or `$(...)` is data rather than a command.
//! * A name from the screen may start with `-`, which git would read as an
//!   option: [`check_name`] rejects such names (and empty names, names with
//!   whitespace and names containing `..`) before they reach git.
//! * Revisions are resolved with `rev-parse --end-of-options` first, so the
//!   operation itself is handed an oid, never a string in option position.
//! * A merge or rebase must never stop on an editor prompt: `core.editor=true`
//!   and `sequence.editor=true` are forced for the length of the call.

use std::collections::BTreeSet;
use std::fmt;
use std::io;
use std::process::Output;

use super::exec::GitError;
use super::repo::{Repo, RepoError};

/// One local branch, with the facts the branches pane shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    /// Commit the branch points at (full oid).
    pub oid: String,
    /// `true` when this is the checked-out branch.
    pub head: bool,
    /// Upstream ref as git reports it (`origin/main`), or `None` when untracked.
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// The upstream ref no longer exists (git's `[gone]` marker).
    pub gone: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteBranch {
    /// Full ref, e.g. `origin/main` (no `refs/remotes/` prefix).
    pub name: String,
    pub remote: String,
    /// Branch part after `remote/`.
    pub branch: String,
    pub oid: String,
    /// `HEAD` symbolic ref of that remote (`origin/HEAD`), shown dim.
    pub is_head: bool,
    /// A local branch tracks this ref.
    pub tracked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    pub oid: String,
    /// `Some(tagger message)` for annotated tags, `None` for lightweight ones.
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    pub url: String,
    /// `(fetch, push)` when they differ from each other; `push` equal to `fetch` is
    /// normalised to `None`.
    pub push_url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Refs {
    /// Local branches, head first, then the rest in the order git printed them:
    /// `for-each-ref --sort=-committerdate`, so the most recently committed
    /// branch leads and ties fall back to refname order.
    pub branches: Vec<Branch>,
    /// Remote-tracking branches, `refs/remotes/*/HEAD` excluded; the entry a
    /// remote's `HEAD` points at carries `is_head`.
    pub remotes: Vec<RemoteBranch>,
    pub tags: Vec<Tag>,
    /// Names of the configured remotes, in `git remote` order.
    pub remote_names: Vec<String>,
}

impl Refs {
    pub fn head(&self) -> Option<&Branch> {
        self.branches.iter().find(|branch| branch.head)
    }

    /// `true` when the repository has at least one ref to show.
    pub fn has_any(&self) -> bool {
        !self.branches.is_empty() || !self.remotes.is_empty() || !self.tags.is_empty()
    }
}

/// One `for-each-ref` record, before it is split into branches/remotes/tags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefRecord {
    pub refname: String, // refs/heads/main, refs/remotes/origin/main, refs/tags/v1
    pub oid: String,
    pub upstream: String,    // "" when none
    pub track: String,       // "ahead 2, behind 1", "gone", "" — %(upstream:track)
    pub head: bool,          // "%(HEAD)" is "*"
    pub symref: String,      // "" or "refs/remotes/origin/main" for origin/HEAD
    pub subject: String,     // %(contents:subject) — an annotated tag's first line
    pub tag_message: String, // %(contents:body), newlines collapsed
    pub object_type: String, // "commit", "tag"
}

#[derive(Debug)]
pub enum ParseError {
    BadRecord(&'static str),
    Utf8,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadRecord(reason) => write!(f, "malformed ref record: {reason}"),
            Self::Utf8 => f.write_str("malformed ref record: field is not valid UTF-8"),
        }
    }
}

impl std::error::Error for ParseError {}

/// The `for-each-ref` format, one field per NUL and a blank line between
/// records. `%(HEAD)` is `*` for the checked-out branch and a space otherwise;
/// `%(symref)` is what makes `origin/HEAD` recognisable.
const FORMAT: &str = "--format=%(refname)%00%(objectname)%00%(upstream)%00%(upstream:track)%00%(HEAD)%00%(symref)%00%(contents:subject)%00%(contents:body)%00%(objecttype)%00%00";

const REF_ARGS: [&str; 8] = [
    "-c",
    "core.quotePath=false",
    "for-each-ref",
    // Newest first, so the branch that was touched last is at the top of the
    // Local section. Ties fall back to refname order, which is also the order
    // git prints in.
    "--sort=-committerdate",
    FORMAT,
    "refs/heads",
    "refs/remotes",
    "refs/tags",
];

/// The fields of [`FORMAT`], in order, as the sentence to use when the record
/// stops early.
const MISSING: [&str; 9] = [
    "no refname field",
    "no objectname field",
    "no upstream field",
    "no upstream:track field",
    "no HEAD field",
    "no symref field",
    "no subject field",
    "no body field",
    "no objecttype field",
];

/// Split a `for-each-ref` stream into records.
///
/// The separator is the empty field pair `\0\0` plus the newline git appends
/// after every record. A double NUL on its own is *not* a separator: a branch
/// with no upstream has `upstream` and `upstream:track` both empty, so a run of
/// four NULs occurs in the middle of an ordinary record.
fn split_records(bytes: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut index = 0;

    while index + 2 <= bytes.len() {
        // `\0\0` followed by the line ending git appends; `\r\n` is tolerated
        // so a stream that went through a CRLF-aware pipe still parses.
        let terminator = if bytes[index] == 0 && bytes[index + 1] == 0 {
            match bytes.get(index + 2) {
                Some(b'\n') => Some(index + 3),
                Some(b'\r') if bytes.get(index + 3) == Some(&b'\n') => Some(index + 4),
                _ => None,
            }
        } else {
            None
        };

        if let Some(next) = terminator {
            out.push(&bytes[start..index]);
            start = next;
            index = next;
            continue;
        }
        index += 1;
    }

    // A stream without the final newline (or with a stray `\r`): keep whatever
    // is left once the terminator and the line ending are trimmed.
    let tail = &bytes[start..];
    let end = tail
        .iter()
        .rposition(|byte| *byte != 0 && *byte != b'\n' && *byte != b'\r')
        .map_or(0, |last| last + 1);
    if end > 0 {
        out.push(&tail[..end]);
    }
    out
}

/// Parse the body of `git for-each-ref` (see [`FORMAT`]) into records.
pub fn parse_refs(bytes: &[u8]) -> Result<Vec<RefRecord>, ParseError> {
    let mut records = Vec::new();
    for raw in split_records(bytes) {
        if raw.is_empty() {
            continue;
        }
        records.push(parse_record(raw)?);
    }
    Ok(records)
}

fn parse_record(raw: &[u8]) -> Result<RefRecord, ParseError> {
    let text = std::str::from_utf8(raw).map_err(|_| ParseError::Utf8)?;
    let fields: Vec<&str> = text.split('\0').map(str::trim).collect();

    if fields.len() < MISSING.len() {
        // The name of the first field git did not print.
        return Err(ParseError::BadRecord(MISSING[fields.len()]));
    }
    if fields.len() > MISSING.len() {
        return Err(ParseError::BadRecord("too many fields"));
    }

    Ok(RefRecord {
        refname: fields[0].to_owned(),
        oid: fields[1].to_owned(),
        upstream: fields[2].to_owned(),
        track: fields[3].to_owned(),
        head: fields[4] == "*",
        symref: fields[5].to_owned(),
        subject: fields[6].to_owned(),
        tag_message: collapse(fields[7]),
        object_type: fields[8].to_owned(),
    })
}

/// Join a multi-line value into one displayable line.
fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `refs/heads/main` → `main`, `refs/remotes/origin/main` → `origin/main`.
fn short_ref(refname: &str) -> &str {
    refname
        .strip_prefix("refs/remotes/")
        .or_else(|| refname.strip_prefix("refs/heads/"))
        .or_else(|| refname.strip_prefix("refs/tags/"))
        .unwrap_or(refname)
}

/// Split `ahead 2, behind 1` (either part may be absent) into its numbers, and
/// report git's `[gone]` marker. The field arrives bracketed, hence the strip.
fn parse_track(track: &str) -> (u32, u32, bool) {
    let track = track.trim();
    let track = track
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(track);

    if track == "gone" {
        return (0, 0, true);
    }

    let mut ahead = 0;
    let mut behind = 0;
    for part in track.split(',') {
        let part = part.trim();
        if let Some(count) = part.strip_prefix("ahead ") {
            ahead = count.trim().parse().unwrap_or(0);
        } else if let Some(count) = part.strip_prefix("behind ") {
            behind = count.trim().parse().unwrap_or(0);
        }
    }
    (ahead, behind, false)
}

/// Turn one `for-each-ref` pass into the pane's three lists.
fn build(records: Vec<RefRecord>, remote_names: Vec<String>) -> Refs {
    // A branch's upstream is the full remote ref, while `Refs::remotes` names
    // remote-tracking branches without the `refs/remotes/` prefix.
    let tracked: BTreeSet<String> = records
        .iter()
        .filter(|record| record.refname.starts_with("refs/heads/"))
        .filter(|record| !record.upstream.is_empty())
        .map(|record| short_ref(&record.upstream).to_owned())
        .collect();

    // `refs/remotes/<remote>/HEAD` is a symbolic ref to the remote's default
    // branch. It is dropped from the list, but its target is remembered so the
    // default branch can be marked.
    let default_heads: BTreeSet<String> = records
        .iter()
        .filter(|record| record.refname.starts_with("refs/remotes/"))
        .filter(|record| record.refname.ends_with("/HEAD"))
        .filter(|record| record.symref.starts_with("refs/remotes/"))
        .map(|record| short_ref(&record.symref).to_owned())
        .collect();

    let mut branches = Vec::new();
    let mut remotes = Vec::new();
    let mut tags = Vec::new();

    for record in &records {
        if let Some(name) = record.refname.strip_prefix("refs/heads/") {
            let (ahead, behind, gone) = parse_track(&record.track);
            branches.push(Branch {
                name: name.to_owned(),
                oid: record.oid.clone(),
                head: record.head,
                upstream: if record.upstream.is_empty() {
                    None
                } else {
                    Some(short_ref(&record.upstream).to_owned())
                },
                ahead,
                behind,
                gone,
            });
        } else if let Some(name) = record.refname.strip_prefix("refs/remotes/") {
            let Some((remote, branch)) = name.split_once('/') else {
                continue;
            };
            // The symbolic `HEAD` entry is not a branch of its own.
            if branch == "HEAD" {
                continue;
            }
            remotes.push(RemoteBranch {
                name: name.to_owned(),
                remote: remote.to_owned(),
                branch: branch.to_owned(),
                oid: record.oid.clone(),
                is_head: default_heads.contains(name),
                tracked: tracked.contains(name),
            });
        } else if let Some(name) = record.refname.strip_prefix("refs/tags/") {
            tags.push(Tag {
                name: name.to_owned(),
                oid: record.oid.clone(),
                message: tag_message(record),
            });
        }
    }

    // Git sorted by committer date; the head belongs on top regardless, and the
    // sort is stable so the date order survives underneath.
    branches.sort_by_key(|branch| !branch.head);

    Refs {
        branches,
        remotes,
        tags,
        remote_names,
    }
}

/// An annotated tag's tagger message; a lightweight tag has none (its `subject`
/// is the subject of the commit it points at, not a message).
fn tag_message(record: &RefRecord) -> Option<String> {
    if record.object_type != "tag" {
        return None;
    }
    Some(
        match (record.subject.is_empty(), record.tag_message.is_empty()) {
            (false, false) => format!("{}\n{}", record.subject, record.tag_message),
            (false, true) => record.subject.clone(),
            (true, false) => record.tag_message.clone(),
            (true, true) => String::new(),
        },
    )
}

impl Repo {
    /// One `for-each-ref` pass over heads/remotes/tags, plus `git remote -v`.
    pub fn refs(&self) -> Result<Refs, RepoError> {
        let output = self.git().run_ok(&REF_ARGS)?;
        let records =
            parse_refs(&output.stdout).map_err(|err| refused(&REF_ARGS, err.to_string()))?;
        Ok(build(records, self.remote_names()?))
    }

    /// The current branch, or `None` when `HEAD` is detached or unborn.
    ///
    /// `symbolic-ref` answers for an unborn branch too (git keeps `HEAD` on
    /// `refs/heads/main` before the first commit), so the name is only accepted
    /// when `HEAD` also resolves; otherwise the pane would offer to check out a
    /// branch that has no commits.
    pub fn current_branch(&self) -> Result<Option<String>, RepoError> {
        let symbol = self.git().run(&["symbolic-ref", "--short", "-q", "HEAD"])?;
        if !symbol.status.success() {
            return Ok(None);
        }
        let name = String::from_utf8_lossy(&symbol.stdout).trim().to_owned();
        if name.is_empty() {
            return Ok(None);
        }

        let resolved = self
            .git()
            .run(&["rev-parse", "--verify", "--quiet", "HEAD"])?;
        if !resolved.status.success() {
            return Ok(None);
        }
        Ok(Some(name))
    }

    /// Switch to an existing local branch. Never forced: a checkout that would
    /// lose work must be refused by the caller (see
    /// [`Repo::blockers_for_checkout`]).
    pub fn checkout(&self, branch: &str) -> Result<String, RepoError> {
        check_name("branch name", branch)?;
        // `git switch` has no `--` that also accepts a branch name, which is
        // why the leading `-` guard in `check_name` matters here.
        self.git().run_ok(&["switch", branch])?;
        Ok(format!("switched to {branch}"))
    }

    /// Create a branch at `at` without switching to it.
    pub fn create_branch_at(&self, name: &str, at: &str) -> Result<String, RepoError> {
        check_name("branch name", name)?;
        // Resolving first keeps `at` out of option position (`git branch x -x`
        // would read the revision as a flag).
        let oid = self.resolve_oid(at)?;
        self.git().run_ok(&["branch", "--", name, &oid])?;
        Ok(format!("created branch {name} at {}", short_oid(&oid)))
    }

    /// Rename a branch, current or not.
    pub fn rename_branch(&self, from: &str, to: &str) -> Result<String, RepoError> {
        check_name("branch name", from)?;
        check_name("branch name", to)?;
        // `git branch -m` says "refname not found" in a way that reads like an
        // internal error; check first so the caller gets a sentence.
        if self.current_branch()?.as_deref() != Some(from) && !self.branch_exists(from)? {
            return Err(refused(
                &["branch", "-m", from, to],
                format!("no branch named {from:?}"),
            ));
        }
        self.git().run_ok(&["branch", "-m", "--", from, to])?;
        Ok(format!("renamed branch {from} to {to}"))
    }

    /// Delete a branch. `force` maps to `-D`, which also drops unmerged work.
    pub fn delete_branch(&self, name: &str, force: bool) -> Result<String, RepoError> {
        check_name("branch name", name)?;
        let flag = if force { "-D" } else { "-d" };
        self.git().run_ok(&["branch", flag, "--", name])?;
        Ok(format!("deleted branch {name}"))
    }

    /// Put a deleted branch's name back on the commit it pointed at.
    ///
    /// `git branch -d` removes a pointer, not commits, so naming the commit
    /// again is the whole restore — and the caller still holds the oid it read
    /// before the delete.
    pub fn restore_branch(&self, name: &str, oid: &str) -> Result<String, RepoError> {
        check_name("branch name", name)?;
        if self.branch_exists(name)? {
            return Err(refused(
                &["branch", name, oid],
                format!("there is already a branch named {name:?}"),
            ));
        }
        self.git().run_ok(&["branch", "--", name, oid])?;
        Ok(format!("restored the branch {name}"))
    }

    /// Make `branch` track `upstream` (e.g. `origin/main`).
    pub fn set_upstream(&self, branch: &str, upstream: &str) -> Result<String, RepoError> {
        check_name("branch name", branch)?;
        check_name("upstream name", upstream)?;
        let flag = format!("--set-upstream-to={upstream}");
        self.git().run_ok(&["branch", &flag, "--", branch])?;
        Ok(format!("branch {branch} now tracks {upstream}"))
    }

    /// Drop the tracking relationship of `branch`.
    pub fn unset_upstream(&self, branch: &str) -> Result<String, RepoError> {
        check_name("branch name", branch)?;
        self.git()
            .run_ok(&["branch", "--unset-upstream", "--", branch])?;
        Ok(format!("branch {branch} no longer tracks an upstream"))
    }

    /// Paths that make a non-forced checkout unsafe: everything the index or the
    /// working tree changed. Read-only — refusing is the caller's decision.
    pub fn blockers_for_checkout(&self, branch: &str) -> Result<Vec<String>, RepoError> {
        // The target is validated (and nothing more: the blocker list is the
        // same dirty set whichever branch would be checked out).
        check_name("branch name", branch)?;

        let mut paths = BTreeSet::new();
        for extra in [None, Some("--cached")] {
            let mut args = vec!["-c", "core.quotePath=false", "diff", "--name-only", "-z"];
            if let Some(extra) = extra {
                args.push(extra);
            }
            let output = self.git().run_ok(&args)?;
            paths.extend(z_paths(&output.stdout));
        }
        Ok(paths.into_iter().collect())
    }

    /// Merge `rev` into the current branch.
    ///
    /// On a conflict the repository is left mid-merge (`MERGE_HEAD`); the error
    /// says how many files conflict so the caller can offer resolve/abort.
    pub fn merge(&self, rev: &str) -> Result<String, RepoError> {
        let oid = self.resolve_oid(rev)?;
        let args = [
            "-c",
            "core.editor=true",
            "-c",
            "sequence.editor=true",
            "merge",
            "--no-edit",
            &oid,
        ];
        let output = self.git().run(&args)?;
        if !output.status.success() {
            return Err(self
                .conflict_stop("merge", &args)?
                .unwrap_or_else(|| git_exit(&args, &output)));
        }
        let branch = self.current_branch()?.unwrap_or_else(|| "HEAD".to_owned());
        Ok(format!("merged {} into {branch}", short_oid(&oid)))
    }

    /// Rebase the current branch onto `rev`.
    ///
    /// As with [`Repo::merge`], a conflict is an error sentence naming the file
    /// count, and the rebase state (`rebase-merge/`) is left in place.
    pub fn rebase(&self, rev: &str) -> Result<String, RepoError> {
        let oid = self.resolve_oid(rev)?;
        let args = [
            "-c",
            "core.editor=true",
            "-c",
            "sequence.editor=true",
            "rebase",
            &oid,
        ];
        let output = self.git().run(&args)?;
        if !output.status.success() {
            return Err(self
                .conflict_stop("rebase", &args)?
                .unwrap_or_else(|| git_exit(&args, &output)));
        }
        let branch = self.current_branch()?.unwrap_or_else(|| "HEAD".to_owned());
        Ok(format!("rebased {branch} onto {}", short_oid(&oid)))
    }

    pub fn delete_tag(&self, name: &str) -> Result<String, RepoError> {
        check_name("tag name", name)?;
        self.git().run_ok(&["tag", "-d", "--", name])?;
        Ok(format!("deleted tag {name}"))
    }

    /// Push one tag to `remote`, by full ref so a branch of the same name is
    /// never pushed by accident.
    pub fn push_tag(&self, remote: &str, tag: &str) -> Result<String, RepoError> {
        check_name("remote name", remote)?;
        check_name("tag name", tag)?;
        let reference = format!("refs/tags/{tag}");
        self.git().run_ok(&["push", "--", remote, &reference])?;
        Ok(format!("pushed tag {tag} to {remote}"))
    }

    /// Configured remotes, in `git remote -v` order.
    /// HTTPS web base URL of the origin (or first) remote, for commit/MR links.
    pub fn web_base(&self) -> Option<String> {
        let remotes = self.remotes().ok()?;
        let remote = remotes
            .iter()
            .find(|remote| remote.name == "origin")
            .or_else(|| remotes.first())?;
        Some(normalise_remote_url(&remote.url))
    }

    pub fn remotes(&self) -> Result<Vec<Remote>, RepoError> {
        let text = self.git().run_text(&["remote", "-v"])?;
        Ok(parse_remotes(&text))
    }

    pub fn add_remote(&self, name: &str, url: &str) -> Result<String, RepoError> {
        check_name("remote name", name)?;
        check_name("remote URL", url)?;
        self.git().run_ok(&["remote", "add", "--", name, url])?;
        Ok(format!("added remote {name}"))
    }

    pub fn rename_remote(&self, from: &str, to: &str) -> Result<String, RepoError> {
        check_name("remote name", from)?;
        check_name("remote name", to)?;
        self.git().run_ok(&["remote", "rename", "--", from, to])?;
        Ok(format!("renamed remote {from} to {to}"))
    }

    /// Set the fetch URL, or the push URL when `push` is set.
    pub fn set_remote_url(&self, name: &str, url: &str, push: bool) -> Result<String, RepoError> {
        check_name("remote name", name)?;
        check_name("remote URL", url)?;
        let mut args = vec!["remote", "set-url"];
        if push {
            args.push("--push");
        }
        args.push("--");
        args.push(name);
        args.push(url);
        self.git().run_ok(&args)?;
        let side = if push { "push URL" } else { "URL" };
        Ok(format!("set {side} of remote {name}"))
    }

    pub fn remove_remote(&self, name: &str) -> Result<String, RepoError> {
        check_name("remote name", name)?;
        self.git().run_ok(&["remote", "remove", "--", name])?;
        Ok(format!("removed remote {name}"))
    }

    /// Names of the configured remotes, in the order `git remote` lists them.
    fn remote_names(&self) -> Result<Vec<String>, RepoError> {
        let text = self.git().run_text(&["remote", "-v"])?;
        let mut names: Vec<String> = Vec::new();
        for (name, _, _) in remote_lines(&text) {
            if !names.iter().any(|known| known == name) {
                names.push(name.to_owned());
            }
        }
        Ok(names)
    }

    /// True when `refs/heads/<name>` exists.
    fn branch_exists(&self, name: &str) -> Result<bool, RepoError> {
        let reference = format!("refs/heads/{name}");
        let output = self.git().run(&[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &reference,
        ])?;
        Ok(output.status.success())
    }

    /// Full oid of `rev`, with the revision kept out of option position.
    fn resolve_oid(&self, rev: &str) -> Result<String, RepoError> {
        let args = ["rev-parse", "--verify", "--end-of-options", rev];
        let output = self.git().run(&args)?;
        let text = String::from_utf8_lossy(&output.stdout);
        let oid = text.trim();
        if !output.status.success() || oid.is_empty() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let detail = stderr.trim();
            let message = if detail.is_empty() {
                format!("could not resolve revision {rev:?}")
            } else {
                format!("could not resolve revision {rev:?}: {detail}")
            };
            return Err(refused(&args, message));
        }
        Ok(oid.to_owned())
    }

    /// If `HEAD` is stopped mid-merge/rebase, the sentence naming the conflict
    /// count; `None` when git simply refused the operation.
    fn conflict_stop(&self, what: &str, args: &[&str]) -> Result<Option<RepoError>, RepoError> {
        let mid_operation = self.git_dir().join("MERGE_HEAD").exists()
            || self.git_dir().join("rebase-merge").is_dir()
            || self.git_dir().join("rebase-apply").is_dir();
        if !mid_operation {
            return Ok(None);
        }

        let output = self.git().run_ok(&[
            "-c",
            "core.quotePath=false",
            "diff",
            "--name-only",
            "--diff-filter=U",
            "-z",
        ])?;
        let count = z_paths(&output.stdout).len();
        let file = if count == 1 { "file" } else { "files" };
        let resolve = if count == 1 { "it" } else { "them" };
        Ok(Some(refused(
            args,
            format!(
                "{what} stopped with {count} conflicting {file} — resolve {resolve}, then continue"
            ),
        )))
    }
}

/// `git remote -v` lines as `(name, url, is_push)`.
fn remote_lines(text: &str) -> Vec<(&str, &str, bool)> {
    let mut lines = Vec::new();
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        // `<name>\t<url> (fetch)`; tabs are what git prints, but a URL never
        // contains a tab, so the fallback is only for hand-written input.
        let Some((name, rest)) = line.split_once('\t').or_else(|| line.split_once(' ')) else {
            continue;
        };
        let (url, push) = if let Some(url) = rest.strip_suffix(" (push)") {
            (url, true)
        } else if let Some(url) = rest.strip_suffix(" (fetch)") {
            (url, false)
        } else {
            (rest, false)
        };
        lines.push((name, url, push));
    }
    lines
}

fn parse_remotes(text: &str) -> Vec<Remote> {
    let mut out: Vec<Remote> = Vec::new();
    for (name, url, push) in remote_lines(text) {
        match out.iter_mut().find(|remote| remote.name == name) {
            Some(remote) if push => {
                if remote.url != url {
                    remote.push_url = Some(url.to_owned());
                }
            }
            Some(remote) => remote.url = url.to_owned(),
            None => out.push(Remote {
                name: name.to_owned(),
                url: url.to_owned(),
                push_url: if push { Some(url.to_owned()) } else { None },
            }),
        }
    }

    // A push URL identical to the fetch URL is not a second URL.
    for remote in &mut out {
        let same = remote.push_url.as_deref() == Some(remote.url.as_str());
        if same {
            remote.push_url = None;
        }
    }
    out
}

/// NUL-separated paths (`-z`) as plain strings.
fn z_paths(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| String::from_utf8_lossy(path).into_owned())
        .collect()
}

fn short_oid(oid: &str) -> String {
    oid.chars().take(7).collect()
}

/// Reject `name` unless it is safe to hand to git as a plain argument: empty,
/// starting with `-` (an option), containing whitespace (two arguments) or `..`
/// (a revision range) are all refused with a sentence.
fn check_name(kind: &str, name: &str) -> Result<(), RepoError> {
    let reason = if name.is_empty() {
        Some("it is empty".to_owned())
    } else if name.starts_with('-') {
        Some(format!(
            "{name:?} starts with `-`, which reads as an option"
        ))
    } else if name.chars().any(char::is_whitespace) {
        Some(format!("{name:?} contains whitespace"))
    } else if name.contains("..") {
        Some(format!("{name:?} contains `..`"))
    } else {
        None
    };

    match reason {
        Some(reason) => Err(refused(
            &["check-ref-format", "--branch", name],
            format!("not a {kind}: {reason}"),
        )),
        None => Ok(()),
    }
}

/// A rejected argument or a failed parse, as a [`RepoError`].
///
/// `RepoError` has no input variant and `repo.rs` is outside this module's
/// ownership; a spawn-shaped [`GitError`] is the variant that keeps the message
/// readable and the argv visible, exactly as `git/actions.rs` does for a
/// revision that does not resolve.
fn refused(args: &[&str], message: impl Into<String>) -> RepoError {
    RepoError::Git(GitError::Spawn {
        argv: args.iter().map(|arg| (*arg).to_owned()).collect(),
        source: io::Error::new(io::ErrorKind::InvalidInput, message.into()),
    })
}

/// A non-zero exit as the error git produced, for failures that are not a
/// stopped merge/rebase.
fn git_exit(args: &[&str], output: &Output) -> RepoError {
    RepoError::Git(GitError::Exit {
        argv: args.iter().map(|arg| (*arg).to_owned()).collect(),
        code: output.status.code(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

fn normalise_remote_url(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    if let Some(rest) = url.strip_prefix("git@")
        && let Some((host, path)) = rest.split_once(':')
    {
        return format!("https://{host}/{path}");
    }
    if let Some(rest) = url.strip_prefix("ssh://") {
        let rest = rest.split_once('@').map_or(rest, |(_, after)| after);
        if let Some((host, path)) = rest.split_once('/') {
            return format!("https://{host}/{path}");
        }
    }
    url.to_owned()
}
