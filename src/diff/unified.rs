//! Parser for `git diff` output.
//!
//! Only the pieces the viewer needs are modelled: file identity, hunk geometry
//! and line classification. Rendering decides how to lay them out; nothing here
//! knows about widgets or colours.
//!
//! The input is `git diff --no-color --no-ext-diff -M -U<context> -- <path>`
//! with `core.quotePath=false`, so paths arrive unquoted. Parsing is total: a
//! patch we do not understand yields `PatchError` with the offending line
//! instead of a wrong picture.

use std::fmt;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Add,
    Del,
    /// `\ No newline at end of file` — a marker, not content.
    NoNewline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: LineKind,
    /// Text without the leading `+`/`-`/space marker.
    ///
    /// Shared rather than owned: a split or aligned view puts the same context
    /// line on both sides, so one allocation backs both references.
    pub text: Arc<str>,
    /// 1-based number in the old file; `None` for added lines.
    pub old_no: Option<u32>,
    /// 1-based number in the new file; `None` for deleted lines.
    pub new_no: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: u32,
    pub old_len: u32,
    pub new_start: u32,
    pub new_len: u32,
    /// The `@@ … @@` trailer, usually the enclosing function signature.
    pub section: String,
    pub lines: Vec<Line>,
}

impl Hunk {
    /// One-line description for the gutter band: `@@ -12,7 +12,9 @@ fn main`.
    pub fn header(&self) -> String {
        let mut text = format!(
            "@@ -{},{} +{},{} @@",
            self.old_start, self.old_len, self.new_start, self.new_len
        );
        if !self.section.is_empty() {
            text.push(' ');
            text.push_str(&self.section);
        }
        text
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Modified,
    Added,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FilePatch {
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub change: Option<Change>,
    /// The mode a brand-new file is created with (`new file mode 100755`), so a
    /// replayed patch creates an executable or a symlink with the mode git
    /// chose rather than guessing 100644.
    pub mode: Option<String>,
    pub binary: bool,
    /// Set when the raw diff exceeded the 2 MB / 200k-line guard and was cut
    /// on a line boundary before parsing.
    pub truncated: bool,
    pub hunks: Vec<Hunk>,
}

impl FilePatch {
    /// The path to show: the new one, except for deletions.
    pub fn display_path(&self) -> &str {
        match (&self.new_path, &self.old_path) {
            (Some(new), _) => new,
            (None, Some(old)) => old,
            (None, None) => "",
        }
    }

    /// `(insertions, deletions)` for a file's hunks, ignoring the `NoNewline`
    /// markers git appends after a final line without a trailing newline.
    pub fn counts(&self) -> (u64, u64) {
        let mut insertions = 0;
        let mut deletions = 0;
        for hunk in &self.hunks {
            for line in &hunk.lines {
                match line.kind {
                    LineKind::Add => insertions += 1,
                    LineKind::Del => deletions += 1,
                    LineKind::Context | LineKind::NoNewline => {}
                }
            }
        }
        (insertions, deletions)
    }

    pub fn line_count(&self) -> usize {
        self.hunks.iter().map(|hunk| hunk.lines.len()).sum()
    }

    /// Extensions or file name the syntax highlighter should use.
    pub fn syntax_path(&self) -> &str {
        self.display_path()
    }

    /// Rebuild a unified diff for copying to the clipboard or a patch file.
    pub fn render(&self) -> String {
        let mut out = String::new();
        let old = self.old_path.as_deref().unwrap_or(self.display_path());
        let new = self.new_path.as_deref().unwrap_or(self.display_path());
        out.push_str(&format!("diff --git a/{old} b/{new}\n"));
        if self.binary {
            out.push_str(&format!("Binary files a/{old} and b/{new} differ\n"));
            return out;
        }
        out.push_str(&format!("--- a/{old}\n+++ b/{new}\n"));
        for hunk in &self.hunks {
            out.push_str(&hunk.header());
            out.push('\n');
            for line in &hunk.lines {
                match line.kind {
                    LineKind::Add => out.push('+'),
                    LineKind::Del => out.push('-'),
                    LineKind::Context => out.push(' '),
                    LineKind::NoNewline => {
                        out.push_str("\\ No newline at end of file\n");
                        continue;
                    }
                }
                out.push_str(&line.text);
                out.push('\n');
            }
        }
        out
    }

    /// Rebuild just one hunk as a standalone patch, for copying the block
    /// under the diff cursor.
    pub fn render_hunk(&self, index: usize) -> Option<String> {
        let hunk = self.hunks.get(index)?;
        let old = self.old_path.as_deref().unwrap_or(self.display_path());
        let new = self.new_path.as_deref().unwrap_or(self.display_path());
        let mut out = String::new();
        out.push_str(&format!("diff --git a/{old} b/{new}\n"));
        out.push_str(&format!("--- a/{old}\n+++ b/{new}\n"));
        out.push_str(&hunk.header());
        out.push('\n');
        for line in &hunk.lines {
            match line.kind {
                LineKind::Add => out.push('+'),
                LineKind::Del => out.push('-'),
                LineKind::Context => out.push(' '),
                LineKind::NoNewline => {
                    out.push_str("\\ No newline at end of file\n");
                    continue;
                }
            }
            out.push_str(&line.text);
            out.push('\n');
        }
        Some(out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchError {
    pub line: String,
    pub reason: &'static str,
}

impl fmt::Display for PatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: `{}`", self.reason, self.line)
    }
}

impl std::error::Error for PatchError {}

fn bad(line: &str, reason: &'static str) -> PatchError {
    PatchError {
        line: line.to_owned(),
        reason,
    }
}

fn strip_path_prefix(raw: &str, prefix: &str) -> String {
    let path = unquote(raw);
    path.strip_prefix(prefix).unwrap_or(&path).to_owned()
}

/// Undo the quoting git applies to paths that contain a tab, a quote or a byte
/// that is not printable ASCII: `"a\tb"` becomes a tab, `"a\\b"` one backslash.
/// Unquoted input is returned untouched, because a path may legally contain
/// spaces or quotes that git chose not to escape.
fn unquote(raw: &str) -> String {
    let Some(inner) = raw
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    else {
        return raw.to_owned();
    };

    let mut out = Vec::with_capacity(inner.len());
    let mut chars = inner.bytes();
    while let Some(byte) = chars.next() {
        if byte != b'\\' {
            out.push(byte);
            continue;
        }
        match chars.next() {
            Some(b'a') => out.push(0x07),
            Some(b'b') => out.push(0x08),
            Some(b'f') => out.push(0x0c),
            Some(b'n') => out.push(b'\n'),
            Some(b'r') => out.push(b'\r'),
            Some(b't') => out.push(b'\t'),
            Some(b'v') => out.push(0x0b),
            Some(b'\\') => out.push(b'\\'),
            Some(b'"') => out.push(b'"'),
            // Octal escape, one to three digits, as git writes non-ASCII bytes.
            Some(digit @ b'0'..=b'7') => {
                let mut value = u32::from(digit - b'0');
                for _ in 0..2 {
                    match chars.clone().next() {
                        Some(next @ b'0'..=b'7') => {
                            value = value * 8 + u32::from(next - b'0');
                            chars.next();
                        }
                        _ => break,
                    }
                }
                out.push(value as u8);
            }
            Some(other) => {
                out.push(b'\\');
                out.push(other);
            }
            None => out.push(b'\\'),
        }
    }

    String::from_utf8_lossy(&out).into_owned()
}

/// Parse a whole patch into file sections.
pub fn parse(patch: &str) -> Result<Vec<FilePatch>, PatchError> {
    let mut files: Vec<FilePatch> = Vec::new();
    let mut current: Option<FilePatch> = None;
    // Which hunk the upcoming content lines belong to, and the next line
    // numbers to hand out.
    let mut old_next = 0;
    let mut new_next = 0;

    for raw in patch.lines() {
        if let Some(rest) = raw.strip_prefix("diff --git ") {
            if let Some(done) = current.take() {
                files.push(done);
            }
            let (old, new) = split_diff_git_paths(rest)?;
            current = Some(FilePatch {
                old_path: Some(old),
                new_path: Some(new),
                change: Some(Change::Modified),
                ..FilePatch::default()
            });
            continue;
        }

        let Some(file) = current.as_mut() else {
            // Anything before the first `diff --git` is not part of a patch.
            if raw.trim().is_empty() {
                continue;
            }
            return Err(bad(raw, "content before the first `diff --git` header"));
        };

        if let Some(rest) = raw.strip_prefix("@@ ") {
            let hunk = parse_hunk_header(rest, raw)?;
            old_next = hunk.old_start;
            new_next = hunk.new_start;
            file.hunks.push(hunk);
            continue;
        }

        if file.hunks.is_empty() {
            parse_file_header(raw, file);
            continue;
        }

        let Some(hunk) = file.hunks.last_mut() else {
            unreachable!("hunks is non-empty");
        };
        let line = match raw.chars().next() {
            None => Line {
                kind: LineKind::Context,
                text: Arc::from(""),
                old_no: Some(old_next),
                new_no: Some(new_next),
            },
            Some(' ') => Line {
                kind: LineKind::Context,
                text: Arc::from(&raw[1..]),
                old_no: Some(old_next),
                new_no: Some(new_next),
            },
            Some('+') => Line {
                kind: LineKind::Add,
                text: Arc::from(&raw[1..]),
                old_no: None,
                new_no: Some(new_next),
            },
            Some('-') => Line {
                kind: LineKind::Del,
                text: Arc::from(&raw[1..]),
                old_no: Some(old_next),
                new_no: None,
            },
            Some('\\') => Line {
                kind: LineKind::NoNewline,
                text: Arc::from(raw[1..].trim_start()),
                old_no: None,
                new_no: None,
            },
            Some(_) => return Err(bad(raw, "unprefixed line inside a hunk")),
        };

        match line.kind {
            LineKind::Context => {
                old_next += 1;
                new_next += 1;
            }
            LineKind::Add => new_next += 1,
            LineKind::Del => old_next += 1,
            LineKind::NoNewline => {}
        }
        hunk.lines.push(line);
    }

    if let Some(done) = current.take() {
        files.push(done);
    }
    Ok(files)
}

/// `a/src/x.rs b/src/x.rs` — both sides may contain spaces, so split on the
/// ` b/` boundary that separates them.
fn split_diff_git_paths(rest: &str) -> Result<(String, String), PatchError> {
    // Either path can be quoted on its own — git quotes only the name that
    // needs it, and a rename can therefore have one quoted and one plain.
    let (old, new) = if rest.starts_with('"') {
        let end = closing_quote(rest)
            .ok_or_else(|| bad(rest, "unterminated quoted path in `diff --git` header"))?;
        let (old, tail) = rest.split_at(end + 1);
        let new = tail.trim_start();
        if new.is_empty() {
            return Err(bad(rest, "`diff --git` header with only one path"));
        }
        (old, new)
    } else if let Some(stripped) = rest.strip_prefix("a/") {
        // The old path itself can contain " b/" — search only after its
        // `a/` prefix so the boundary found is the real separator.
        if let Some(index) = stripped.find(" b/") {
            (&rest[..index + 2], &stripped[index + 1..])
        } else if let Some(index) = rest.find(" \"b/") {
            (&rest[..index], &rest[index + 1..])
        } else {
            return Err(bad(rest, "`diff --git` header without a second path"));
        }
    } else if let Some(index) = rest.find(" \"b/") {
        (&rest[..index], &rest[index + 1..])
    } else {
        return Err(bad(rest, "`diff --git` header without a second path"));
    };

    Ok((strip_path_prefix(old, "a/"), strip_path_prefix(new, "b/")))
}

/// Byte index of the quote that closes a quoted path, honouring `\\"` escapes.
fn closing_quote(raw: &str) -> Option<usize> {
    let mut escaped = false;
    for (index, character) in raw.char_indices().skip(1) {
        match character {
            '"' if !escaped => return Some(index),
            '\\' if !escaped => escaped = true,
            _ => escaped = false,
        }
    }
    None
}

fn parse_file_header(raw: &str, file: &mut FilePatch) {
    let trimmed = raw.trim_end();
    if let Some(path) = trimmed.strip_prefix("--- ") {
        if path != "/dev/null" {
            file.old_path = Some(strip_path_prefix(path, "a/"));
        } else {
            file.change = Some(Change::Added);
        }
    } else if let Some(path) = trimmed.strip_prefix("+++ ") {
        if path != "/dev/null" {
            file.new_path = Some(strip_path_prefix(path, "b/"));
        } else {
            file.change = Some(Change::Deleted);
        }
    } else if let Some(mode) = trimmed.strip_prefix("new file mode ") {
        file.change = Some(Change::Added);
        file.mode = Some(mode.trim().to_owned());
    } else if trimmed.starts_with("deleted file mode") {
        file.change = Some(Change::Deleted);
    } else if let Some(path) = trimmed.strip_prefix("rename from ") {
        file.old_path = Some(unquote(path));
    } else if let Some(path) = trimmed.strip_prefix("rename to ") {
        file.new_path = Some(unquote(path));
    } else if trimmed.starts_with("Binary files ") || trimmed == "GIT binary patch" {
        file.binary = true;
    }
}

fn parse_hunk_header(rest: &str, raw: &str) -> Result<Hunk, PatchError> {
    // `-old[,len] +new[,len] @@ section`
    let mut parts = rest.splitn(3, ' ');
    let old = parts
        .next()
        .ok_or_else(|| bad(raw, "hunk header without old range"))?;
    let new = parts
        .next()
        .ok_or_else(|| bad(raw, "hunk header without new range"))?;
    let tail = parts.next().unwrap_or("");

    let (old_start, old_len) = parse_range(old).ok_or_else(|| bad(raw, "bad old range"))?;
    let (new_start, new_len) = parse_range(new).ok_or_else(|| bad(raw, "bad new range"))?;

    // The section text sits between the closing `@@` and the end of the line.
    let section = match tail.strip_prefix("@@") {
        Some(rest) => rest.trim_start().to_owned(),
        None => String::new(),
    };

    Ok(Hunk {
        old_start,
        old_len,
        new_start,
        new_len,
        section,
        lines: Vec::new(),
    })
}

fn parse_range(raw: &str) -> Option<(u32, u32)> {
    let rest = raw.strip_prefix(['-', '+'])?;
    match rest.split_once(',') {
        Some((start, len)) => Some((start.parse().ok()?, len.parse().ok()?)),
        None => Some((rest.parse().ok()?, 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODIFIED: &str = "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,4 @@
 fn main() {
-    println!(\"hello\");
+    println!(\"hello\");
+    println!(\"world\");
 }
";

    #[test]
    fn parses_a_modified_file() {
        let files = parse(MODIFIED).expect("should parse");
        assert_eq!(files.len(), 1);
        let file = &files[0];
        assert_eq!(file.display_path(), "src/lib.rs");
        assert_eq!(file.change, Some(Change::Modified));
        assert!(!file.binary);

        let hunk = &file.hunks[0];
        assert_eq!((hunk.old_start, hunk.old_len), (1, 3));
        assert_eq!((hunk.new_start, hunk.new_len), (1, 4));

        let kinds: Vec<LineKind> = hunk.lines.iter().map(|line| line.kind).collect();
        assert_eq!(
            kinds,
            vec![
                LineKind::Context,
                LineKind::Del,
                LineKind::Add,
                LineKind::Add,
                LineKind::Context
            ]
        );
        assert_eq!(hunk.lines[1].old_no, Some(2));
        assert_eq!(hunk.lines[2].new_no, Some(2));
        assert_eq!(hunk.lines[3].new_no, Some(3));
        assert_eq!(hunk.lines[4].old_no, Some(3));
        assert_eq!(hunk.lines[4].new_no, Some(4));
    }

    #[test]
    fn parses_added_and_deleted_files() {
        let patch = "\
diff --git a/new.txt b/new.txt
new file mode 100644
--- /dev/null
+++ b/new.txt
@@ -0,0 +1,2 @@
+one
+two
diff --git a/gone.txt b/gone.txt
deleted file mode 100644
--- a/gone.txt
+++ /dev/null
@@ -1,1 +0,0 @@
-bye
";
        let files = parse(patch).expect("should parse");
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].change, Some(Change::Added));
        assert_eq!(files[0].display_path(), "new.txt");
        assert_eq!(files[0].hunks[0].lines.len(), 2);
        assert_eq!(files[1].change, Some(Change::Deleted));
        assert_eq!(files[1].display_path(), "gone.txt");
        assert_eq!(files[1].hunks[0].lines[0].old_no, Some(1));
    }

    #[test]
    fn parses_binary_and_rename_headers() {
        let patch = "\
diff --git a/old.rs b/new.rs
similarity index 100%
rename from old.rs
rename to new.rs
diff --git a/logo.png b/logo.png
index 1111111..2222222 100644
Binary files a/logo.png and b/logo.png differ
";
        let files = parse(patch).expect("should parse");
        assert_eq!(files[0].old_path.as_deref(), Some("old.rs"));
        assert_eq!(files[0].new_path.as_deref(), Some("new.rs"));
        assert!(files[1].binary);
        assert!(files[1].hunks.is_empty());
    }

    #[test]
    fn unquotes_escaped_paths() {
        // git quotes a path containing a tab as "a/tab\there.txt" and a byte
        // that is not printable ASCII as an octal escape.
        let patch = "\
diff --git \"a/tab\\there.txt\" \"b/tab\\there.txt\"
--- \"a/tab\\there.txt\"
+++ \"b/tab\\there.txt\"
@@ -1 +1 @@
-old
+new
diff --git \"a/caf\\303\\251.txt\" \"b/caf\\303\\251.txt\"
rename from \"caf\\303\\251.txt\"
rename to \"caf\\303\\251.txt\"
";
        let files = parse(patch).expect("should parse");
        assert_eq!(files[0].new_path.as_deref(), Some("tab\there.txt"));
        assert_eq!(files[1].new_path.as_deref(), Some("caf\u{e9}.txt"));
    }

    #[test]
    fn keeps_the_mode_of_a_new_file() {
        let patch = "\
diff --git a/run.sh b/run.sh
new file mode 100755
index 0000000..1111111
--- /dev/null
+++ b/run.sh
@@ -0,0 +1 @@
+#!/bin/sh
";
        let files = parse(patch).expect("should parse");
        assert_eq!(files[0].change, Some(Change::Added));
        assert_eq!(files[0].mode.as_deref(), Some("100755"));
    }

    #[test]
    fn parses_no_newline_marker() {
        let patch = "\
diff --git a/x.txt b/x.txt
--- a/x.txt
+++ b/x.txt
@@ -1 +1 @@
-a
\\ No newline at end of file
+b
\\ No newline at end of file
";
        let files = parse(patch).expect("should parse");
        let hunk = &files[0].hunks[0];
        assert_eq!(hunk.lines.len(), 4);
        assert_eq!(hunk.lines[1].kind, LineKind::NoNewline);
        assert_eq!(hunk.old_len, 1);
    }

    #[test]
    fn keeps_spaces_and_tabs_in_content() {
        let patch = "\
diff --git a/x.rs b/x.rs
--- a/x.rs
+++ b/x.rs
@@ -1 +1 @@
-    let x = 1;
+    let x  =  1;
";
        let files = parse(patch).expect("should parse");
        assert_eq!(&*files[0].hunks[0].lines[0].text, "    let x = 1;");
        assert_eq!(&*files[0].hunks[0].lines[1].text, "    let x  =  1;");
    }

    #[test]
    fn empty_patch_is_an_empty_vec() {
        assert!(parse("").expect("empty is valid").is_empty());
    }

    #[test]
    fn unprefixed_line_in_a_hunk_is_an_error() {
        let patch = "\
diff --git a/x b/x
--- a/x
+++ b/x
@@ -1 +1 @@
oops
";
        assert!(parse(patch).is_err());
    }

    #[test]
    fn hunk_header_renders_back() {
        let files = parse(MODIFIED).unwrap();
        assert_eq!(files[0].hunks[0].header(), "@@ -1,3 +1,4 @@");
    }
}
