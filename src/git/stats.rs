//! Per-commit line counts for the history list.
//!
//! `git log --numstat` would interleave file rows with commit records and force
//! the log parser to understand both; `--shortstat` gives exactly the two numbers
//! the list draws, and one extra call per page keeps the parser single-purpose.

use crate::git::repo::{Repo, RepoError};

/// Insertions and deletions per commit, same order as the requested ids.
pub type Counts = (u64, u64);

impl Repo {
    /// Line counts for `oids`, in the order given. A commit missing from the
    /// output (a merge git does not diff by default) reports `(0, 0)`.
    pub fn commit_stats(&self, oids: &[String]) -> Result<Vec<Counts>, RepoError> {
        if oids.is_empty() {
            return Ok(Vec::new());
        }
        let mut args = vec![
            "-c",
            "core.quotePath=false",
            "log",
            "--no-walk=unsorted",
            "--no-color",
            "-M",
            "--format=\u{1e}%H",
            "--shortstat",
        ];
        args.extend(oids.iter().map(String::as_str));
        let raw = self.git().run_text(&args)?;
        Ok(align(&raw, oids))
    }
}

/// Map parsed counts back onto the requested ids, so a missing or reordered
/// record can never shift every label down by one.
fn align(raw: &str, oids: &[String]) -> Vec<Counts> {
    let parsed = parse(raw);
    oids.iter()
        .map(|oid| {
            parsed
                .iter()
                .find(|(id, _)| id == oid)
                .map(|(_, counts)| *counts)
                .unwrap_or((0, 0))
        })
        .collect()
}

fn parse(raw: &str) -> Vec<(String, Counts)> {
    let mut out = Vec::new();
    for record in raw.split('\u{1e}').skip(1) {
        let mut lines = record.lines();
        let Some(oid) = lines.next().map(str::trim) else {
            continue;
        };
        if oid.is_empty() {
            continue;
        }
        // `--shortstat` writes a blank line between the header and the summary,
        // and no summary at all for a commit that changed nothing.
        let summary = lines
            .find(|line| !line.trim().is_empty())
            .unwrap_or_default();
        out.push((oid.to_owned(), counts(summary)));
    }
    out
}

/// ` 2 files changed, 7 insertions(+), 1 deletion(-)` → `(7, 1)`.
fn counts(summary: &str) -> Counts {
    let mut numbers = Vec::new();
    let mut current = String::new();
    for word in summary.split([' ', ',']) {
        if word.is_empty() {
            continue;
        }
        if word.chars().all(|c| c.is_ascii_digit()) && !word.is_empty() {
            current.push_str(word);
            continue;
        }
        if !current.is_empty() {
            numbers.push(current.parse::<u64>().unwrap_or(0));
            current.clear();
        }
    }
    // The first number is the file count; insertions and deletions follow when
    // they are non-zero (git omits "0 insertions(+)" entirely).
    let insertions = summary
        .find("insertion")
        .and_then(|at| numbers.get(1).copied().filter(|_| at > 0))
        .unwrap_or(0);
    let deletions = if summary.contains("deletion") {
        *numbers.last().unwrap_or(&0)
    } else {
        0
    };
    (insertions, deletions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_skips_the_blank_line_git_prints() {
        let raw = "\u{1e}aaaa\n\n 1 file changed, 1 insertion(+)\n\u{1e}bbbb\n";
        let parsed = parse(raw);
        assert_eq!(
            parsed,
            vec![("aaaa".to_owned(), (1, 0)), ("bbbb".to_owned(), (0, 0))]
        );
    }

    #[test]
    fn reads_both_counts() {
        assert_eq!(
            counts(" 2 files changed, 7 insertions(+), 1 deletion(-)"),
            (7, 1)
        );
    }

    #[test]
    fn omits_a_zero_side() {
        assert_eq!(counts(" 1 file changed, 4 insertions(+)"), (4, 0));
        assert_eq!(counts(" 1 file changed, 4 deletions(-)"), (0, 4));
    }

    #[test]
    fn binary_only_change_has_no_counts() {
        assert_eq!(counts(" 1 file changed"), (0, 0));
        assert_eq!(counts(""), (0, 0));
    }

    #[test]
    fn singular_and_plural_phrases_agree() {
        assert_eq!(counts(" 1 file changed, 1 insertion(+)"), (1, 0));
        assert_eq!(counts(" 3 files changed, 10 deletions(-)"), (0, 10));
    }

    #[test]
    fn records_are_matched_by_id_not_by_order() {
        let raw = "\u{1e}bbbb\n 1 file changed, 2 insertions(+)\n\u{1e}aaaa\n 1 file changed, 1 deletion(-)\n";
        let parsed = parse(raw);
        assert_eq!(parsed.len(), 2);
        assert_eq!(
            align(raw, &["aaaa".to_owned(), "bbbb".to_owned()]),
            vec![(0, 1), (2, 0)]
        );
        assert_eq!(align(raw, &["cccc".to_owned()]), vec![(0, 0)]);
    }
}
