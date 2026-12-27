//! The history place: paged commit list, its graph column, and the inspector.
//!
//! Nothing here draws. The state is deliberately plain data so the frame
//! renderer stays a pure function of it, and so headless key replay can assert
//! on what a user would see after real git calls.

pub mod graph;

use crate::app::DiffState;
use crate::diff::view::Layout as DiffLayout;
use crate::git::log::{Commit, Detail, LogFilter, PAGE_SIZE};
use crate::git::repo::Repo;
use crate::syntax::SyntaxSource;

/// Which filter a prompt is editing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterKind {
    Message,
    Author,
    Path,
    /// The pickaxe: find commits by the code they added or removed.
    Pickaxe,
    Branch,
    Range,
    Since,
    Until,
}

impl FilterKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Message => "filter message",
            Self::Author => "filter author",
            Self::Path => "filter path",
            Self::Pickaxe => "search code",
            Self::Branch => "filter branch/ref",
            Self::Range => "filter range",
            Self::Since => "filter since date",
            Self::Until => "filter until date",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Message => " commit subjects containing this text",
            Self::Author => " author name or email",
            Self::Path => " commits touching this path",
            Self::Pickaxe => " text added or removed by the commit (-S)",
            Self::Branch => " branch, tag or ref (e.g. main, origin/main)",
            Self::Range => " revision range (e.g. main..feature)",
            Self::Since => " date or git date expression (e.g. 2.weeks.ago)",
            Self::Until => " date or git date expression (e.g. yesterday)",
        }
    }
}

/// The commit inspector: metadata, message, changed files, one patch.
pub struct Inspector {
    pub oid: String,
    pub detail: Option<Detail>,
    pub error: Option<String>,
    /// Cursor in `detail.files`.
    pub selected: usize,
    /// First visible file row.
    pub offset: usize,
    /// The selected file's patch, in whichever layout the diff pane last used.
    pub patch: Option<DiffState>,
}

/// The history list plus its inspector.
pub struct History {
    pub commits: Vec<Commit>,
    /// `(insertions, deletions)` per commit, same order as `commits`.
    pub stats: Vec<(u64, u64)>,
    pub graph: graph::Graph,
    /// Cursor in `commits`.
    pub selected: usize,
    /// First visible commit row.
    pub offset: usize,
    pub loading: bool,
    pub exhausted: bool,
    pub filter: LogFilter,
    /// Anchor commit index for a visual range selection (`V`).
    pub range_anchor: Option<usize>,
    pub inspector: Option<Inspector>,
    /// Last error from `git log`, shown instead of a list.
    pub error: Option<String>,
    /// A page load failed; do not retry on every cursor move until reload
    /// or a successful page load clears the latch.
    pub load_error_latch: bool,
    /// The patch layout the inspector opens with. It lives here so `|` can
    /// change it and the next file reopened in the inspector keeps it; reading
    /// it back off the open patch would freeze the first layout forever.
    pub layout: DiffLayout,
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

/// Local notion of "no filter". `LogFilter::is_empty` (in `git/log.rs`, owned
/// by another lane) does not consider `pickaxe`, so account for it here rather
/// than changing that type: a pickaxe-only search is still a filter.
fn filter_is_empty(filter: &LogFilter) -> bool {
    filter.is_empty() && filter.pickaxe.as_deref().is_none_or(str::is_empty)
}

/// Result of the first page of `git log`, fetched off the UI thread.
pub struct HistoryPage {
    pub commits: Vec<Commit>,
    pub stats: Vec<(u64, u64)>,
    pub has_more: bool,
    pub error: Option<String>,
}

impl History {
    /// Read the first page without touching the UI state, so it can run on a
    /// worker thread.
    pub fn fetch_page0(repo: &Repo, filter: &LogFilter) -> HistoryPage {
        match repo.log(0, PAGE_SIZE, filter) {
            Ok(page) => {
                let oids: Vec<String> = page
                    .commits
                    .iter()
                    .map(|commit| commit.oid.clone())
                    .collect();
                let stats = repo
                    .commit_stats(&oids)
                    .unwrap_or_else(|_| vec![(0, 0); page.commits.len()]);
                HistoryPage {
                    commits: page.commits,
                    stats,
                    has_more: page.has_more,
                    error: None,
                }
            }
            Err(err) => HistoryPage {
                commits: Vec::new(),
                stats: Vec::new(),
                has_more: false,
                error: Some(err.to_string()),
            },
        }
    }

    /// Install a first page fetched on a worker thread, keeping the cursor on
    /// the same commit when it survived.
    pub fn apply_page0(&mut self, page: HistoryPage, anchor: Option<String>) {
        self.commits = page.commits;
        self.stats = page.stats;
        self.selected = 0;
        self.offset = 0;
        self.exhausted = !page.has_more;
        self.loading = false;
        self.error = page.error;
        self.load_error_latch = self.error.is_some();
        self.rebuild_graph();
        if let Some(oid) = anchor
            && let Some(index) = self.commits.iter().position(|commit| commit.oid == oid)
        {
            self.selected = index;
        }
        self.ensure_visible(1);
    }

    /// Anchor commit for a reload, captured before the worker starts.
    pub fn reload_anchor(&self) -> Option<String> {
        self.selected_commit().map(|commit| commit.oid.clone())
    }

    /// Forget everything and load the first page again. The cursor stays on the
    /// same commit when it is still in the list, so a refresh does not move the
    /// selection out from under the reader.
    pub fn reload(&mut self, repo: &Repo) {
        let anchor = self.reload_anchor();
        self.commits.clear();
        self.stats.clear();
        self.selected = 0;
        self.offset = 0;
        self.exhausted = false;
        self.loading = false;
        self.error = None;
        self.load_error_latch = false;
        let page = Self::fetch_page0(repo, &self.filter);
        self.apply_page0(page, anchor);
    }

    pub fn new() -> Self {
        Self {
            commits: Vec::new(),
            stats: Vec::new(),
            graph: graph::build(&[]),
            selected: 0,
            offset: 0,
            loading: false,
            exhausted: false,
            filter: LogFilter::default(),
            range_anchor: None,
            inspector: None,
            error: None,
            load_error_latch: false,
            layout: DiffLayout::Inline,
        }
    }

    /// True when a filter is narrowing the list.
    ///
    /// `LogFilter::is_empty` predates the pickaxe and ignores it, so check
    /// that field here: a code-only search must still count as an active
    /// filter, which is what makes `esc` clear it and the hint name it.
    pub fn filtered(&self) -> bool {
        !filter_is_empty(&self.filter)
    }

    pub fn is_empty(&self) -> bool {
        self.commits.is_empty()
    }

    pub fn selected_commit(&self) -> Option<&Commit> {
        self.commits.get(self.selected)
    }

    /// Append the next page. Called when the cursor approaches the end of what
    /// is loaded, which is what makes scrolling paged rather than a full read.
    pub fn load_more(&mut self, repo: &Repo) {
        if self.loading || self.exhausted || self.load_error_latch {
            return;
        }
        let skip = self.commits.len();
        self.load_page(repo, skip);
        self.rebuild_graph();
    }

    fn load_page(&mut self, repo: &Repo, skip: usize) {
        if self.loading {
            return;
        }
        self.loading = true;
        match repo.log(skip, PAGE_SIZE, &self.filter) {
            Ok(page) => {
                self.error = None;
                self.load_error_latch = false;
                self.exhausted = !page.has_more;
                let oids: Vec<String> = page
                    .commits
                    .iter()
                    .map(|commit| commit.oid.clone())
                    .collect();
                match repo.commit_stats(&oids) {
                    Ok(stats) => self.stats.extend(stats),
                    Err(_) => self
                        .stats
                        .extend(std::iter::repeat_n((0, 0), page.commits.len())),
                }
                self.commits.extend(page.commits);
                if skip == 0 {
                    self.selected = self.selected.min(self.commits.len().saturating_sub(1));
                }
            }
            Err(err) => {
                self.error = Some(err.to_string());
                self.load_error_latch = true;
            }
        }
        self.loading = false;
        self.rebuild_graph();
    }

    fn rebuild_graph(&mut self) {
        let parents: Vec<Vec<&str>> = self
            .commits
            .iter()
            .map(|commit| commit.parents.iter().map(String::as_str).collect())
            .collect();
        let nodes: Vec<graph::Node<'_>> = self
            .commits
            .iter()
            .zip(&parents)
            .map(|(commit, parents)| graph::Node {
                oid: &commit.oid,
                parents,
            })
            .collect();
        self.graph = graph::build(&nodes);
    }

    pub fn ensure_visible(&mut self, height: usize) {
        if height == 0 {
            return;
        }
        if self.selected < self.offset {
            self.offset = self.selected;
        } else if self.selected >= self.offset + height {
            self.offset = self.selected + 1 - height;
        }
        self.offset = self.offset.min(self.commits.len().saturating_sub(height));
    }

    pub fn move_selection(&mut self, delta: isize, height: usize) {
        if self.commits.is_empty() {
            return;
        }
        let last = self.commits.len() - 1;
        let next = (self.selected as isize + delta).clamp(0, last as isize);
        self.selected = next as usize;
        self.ensure_visible(height);
    }

    /// A whole page of rows, the way `Ctrl+F` moves in a pager: the window
    /// steps too, so the screen visibly changes instead of the cursor walking
    /// silently inside a tall viewport.
    pub fn page_selection(&mut self, pages: isize, height: usize) {
        if self.is_empty() || height == 0 {
            return;
        }
        let step = ((height - 1).max(1) as isize) * pages;
        self.move_selection(step, height);
        let max_offset = self.commits.len().saturating_sub(height) as isize;
        self.offset = (self.offset as isize + step).clamp(0, max_offset.max(0)) as usize;
        self.offset = self.offset.min(self.selected);
    }

    pub fn select_edge(&mut self, end: bool, height: usize) {
        if self.commits.is_empty() {
            return;
        }
        self.selected = if end { self.commits.len() - 1 } else { 0 };
        self.ensure_visible(height);
    }

    pub fn set_filter(&mut self, kind: FilterKind, value: &str, repo: &Repo) {
        let value = value.trim();
        let slot = match kind {
            FilterKind::Message => &mut self.filter.grep,
            FilterKind::Author => &mut self.filter.author,
            FilterKind::Path => &mut self.filter.path,
            FilterKind::Pickaxe => &mut self.filter.pickaxe,
            FilterKind::Branch => &mut self.filter.branch,
            FilterKind::Range => &mut self.filter.range,
            FilterKind::Since => &mut self.filter.since,
            FilterKind::Until => &mut self.filter.until,
        };
        *slot = if value.is_empty() {
            None
        } else {
            Some(value.to_owned())
        };
        self.reload(repo);
    }

    pub fn clear_filters(&mut self, repo: &Repo) {
        self.filter = LogFilter::default();
        self.range_anchor = None;
        self.reload(repo);
    }

    /// Selected commit index range `(oldest, newest)` while `V` is active.
    pub fn selected_range(&self) -> Option<(usize, usize)> {
        let anchor = self.range_anchor?;
        Some((anchor.min(self.selected), anchor.max(self.selected)))
    }

    pub fn open_inspector(&mut self, repo: &Repo, layout: DiffLayout) {
        let Some(oid) = self.selected_commit().map(|commit| commit.oid.clone()) else {
            return;
        };
        self.open_inspector_oid(repo, &oid, layout);
    }

    /// Open a commit by object id even when it is not on the loaded page (used
    /// when jumping from a blame line).
    pub fn open_inspector_oid(&mut self, repo: &Repo, oid: &str, layout: DiffLayout) {
        self.layout = layout;
        let mut inspector = Inspector {
            oid: oid.to_owned(),
            detail: None,
            error: None,
            selected: 0,
            offset: 0,
            patch: None,
        };
        match repo.commit_detail(oid) {
            Ok(detail) => inspector.detail = Some(detail),
            Err(err) => inspector.error = Some(err.to_string()),
        }
        self.inspector = Some(inspector);
        self.open_file(repo, false);
    }

    pub fn close_inspector(&mut self) {
        self.inspector = None;
    }

    pub fn inspector_select(&mut self, delta: isize, height: usize) {
        let Some(inspector) = self.inspector.as_mut() else {
            return;
        };
        let count = inspector
            .detail
            .as_ref()
            .map_or(0, |detail| detail.files.len());
        if count == 0 {
            return;
        }
        let last = count - 1;
        inspector.selected = (inspector.selected as isize + delta).clamp(0, last as isize) as usize;
        if height > 0 {
            if inspector.selected < inspector.offset {
                inspector.offset = inspector.selected;
            } else if inspector.selected >= inspector.offset + height {
                inspector.offset = inspector.selected + 1 - height;
            }
            inspector.offset = inspector.offset.min(count.saturating_sub(height));
        }
    }

    /// Select the first or last changed file of the open commit.
    pub fn inspector_edge(&mut self, end: bool, height: usize) {
        let Some(inspector) = self.inspector.as_mut() else {
            return;
        };
        let count = inspector
            .detail
            .as_ref()
            .map_or(0, |detail| detail.files.len());
        if count == 0 {
            return;
        }
        inspector.selected = if end { count - 1 } else { 0 };
        if height > 0 {
            if inspector.selected < inspector.offset {
                inspector.offset = inspector.selected;
            } else if inspector.selected >= inspector.offset + height {
                inspector.offset = inspector.selected + 1 - height;
            }
            inspector.offset = inspector.offset.min(count.saturating_sub(height));
        }
    }

    /// Load the patch of the file under the inspector cursor. `worktree` asks
    /// what applying this commit now would change instead of what it changed.
    pub fn open_file(&mut self, repo: &Repo, worktree: bool) {
        let layout = self.layout;
        let Some(inspector) = self.inspector.as_mut() else {
            return;
        };
        let Some(detail) = inspector.detail.as_ref() else {
            return;
        };
        let Some(file) = detail.files.get(inspector.selected) else {
            inspector.patch = None;
            return;
        };
        let path = file.path.clone();
        let oid = inspector.oid.clone();
        let result = if worktree {
            repo.diff_commit_worktree(&oid, Some(&path))
        } else {
            repo.diff_commit(&oid, Some(&path))
        };
        match result {
            Ok(patch) => {
                // History patches carry three lines of context, which are not a
                // file. Fetch the same patch with the whole file so syntect can
                // seed its state from lines the hunk never shows.
                let full = if worktree {
                    repo.diff_commit_worktree_full(&oid, &path)
                } else {
                    repo.diff_commit_full(&oid, &path)
                };
                let source = full
                    .map(|patch| SyntaxSource::from_patch(&patch))
                    .unwrap_or_else(|_| SyntaxSource::from_patch(&patch));
                let mut state = DiffState::with_source(path.clone(), false, patch, source, layout);
                let position = inspector.selected + 1;
                let total = detail.files.len();
                state.subtitle = Some(if worktree {
                    format!("{position}/{total}  ·  commit {} vs worktree", short(&oid))
                } else {
                    format!("{position}/{total}  ·  introduced by {}", short(&oid))
                });
                inspector.patch = Some(state);
            }
            Err(err) => {
                inspector.patch = None;
                inspector.error = Some(err.to_string());
            }
        }
    }

    pub fn short(oid: &str) -> String {
        short(oid)
    }
}

/// First seven characters of an object id, for labels.
pub fn short(oid: &str) -> String {
    oid.chars().take(7).collect()
}

/// Human date for a commit timestamp: `2026-11-10 09:52`.
///
/// Deliberately UTC and locale-independent: a `chrono`-free, dependency-free
/// conversion keeps the binary small, and git's own `%at` is already seconds.
pub fn timestamp(seconds: i64) -> String {
    let (year, month, day, hour, minute) = civil_from_unix(seconds);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

/// Relative age against `now`, in the same dependency-free spirit.
pub fn relative(seconds: i64, now: i64) -> String {
    let delta = now.saturating_sub(seconds).max(0);
    match delta {
        0..=59 => "just now".to_owned(),
        60..=3599 => format!("{}m ago", delta / 60),
        3600..=86_399 => format!("{}h ago", delta / 3600),
        86_400..=2_591_999 => format!("{}d ago", delta / 86_400),
        2_592_000..=31_535_999 => format!("{}mo ago", delta / 2_592_000),
        _ => format!("{}y ago", delta / 31_536_000),
    }
}

/// OSC 52 clipboard sequence: the terminal copies the text, so no clipboard
/// library, X server or platform-specific dependency is needed.
pub fn copy_sequence(text: &str) -> String {
    format!("\u{1b}]52;c;{}\u{7}", base64(text.as_bytes()))
}

/// Standard base64 with padding; 20 bytes in, 28 characters out for a sha.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let word = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(word >> 18) as usize & 0x3f] as char);
        out.push(ALPHABET[(word >> 12) as usize & 0x3f] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(word >> 6) as usize & 0x3f] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[word as usize & 0x3f] as char
        } else {
            '='
        });
    }
    out
}

/// Seconds since the Unix epoch, for the relative label. Reading the clock is
/// the one impure thing the frame renderer does, so it is passed in by callers
/// that care about reproducibility.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

/// Convert a Unix timestamp to a civil date, without a calendar crate.
///
/// Howard Hinnant's `civil_from_days` algorithm; it is exact for every date the
/// project can meet and needs no allocation.
fn civil_from_unix(seconds: i64) -> (i64, u32, u32, u32, u32) {
    let days = seconds.div_euclid(86_400);
    let rem = seconds.rem_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    let hour = (rem / 3600) as u32;
    let minute = ((rem % 3600) / 60) as u32;
    (year, m as u32, d as u32, hour, minute)
}

/// Web link for a commit (and its MR/PR when the message names one).
pub fn web_link(base: &str, commit: &Commit) -> String {
    let base = base.trim_end_matches('/');
    let message = format!("{} {}", commit.subject, commit.body);
    let lower = message.to_ascii_lowercase();
    if base.to_ascii_lowercase().contains("gitlab") || lower.contains("merge request") {
        if let Some(number) = token_number(&message, '!', "merge request") {
            return format!("{base}/-/merge_requests/{number}");
        }
        if base.to_ascii_lowercase().contains("gitlab") {
            return format!("{base}/-/commit/{}", commit.oid);
        }
    }
    if let Some(number) = pull_request_number(&message, &lower) {
        return format!("{base}/pull/{number}");
    }
    format!("{base}/commit/{}", commit.oid)
}

fn token_number(message: &str, sigil: char, context: &str) -> Option<String> {
    if !message.to_ascii_lowercase().contains(context) {
        return None;
    }
    for token in message.split_whitespace() {
        let token = token.trim_matches(|c: char| "()[],.;".contains(c));
        if let Some(digits) = token.strip_prefix(sigil)
            && !digits.is_empty()
            && digits.chars().all(|c| c.is_ascii_digit())
        {
            return Some(digits.to_owned());
        }
    }
    None
}

fn pull_request_number(message: &str, lower: &str) -> Option<String> {
    if !lower.contains("pull request") && !lower.contains("merge request") {
        return None;
    }
    for token in message.split_whitespace() {
        let token = token.trim_matches(|c: char| "()[],.;".contains(c));
        if let Some(digits) = token.strip_prefix('#')
            && !digits.is_empty()
            && digits.chars().all(|c| c.is_ascii_digit())
        {
            return Some(digits.to_owned());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_a_known_timestamp() {
        // 2021-01-01T00:00:00Z
        assert_eq!(timestamp(1_609_459_200), "2021-01-01 00:00");
        assert_eq!(timestamp(0), "1970-01-01 00:00");
    }

    #[test]
    fn relative_labels_cover_each_unit() {
        let now = 1_700_000_000;
        assert_eq!(relative(now, now), "just now");
        assert_eq!(relative(now - 90, now), "1m ago");
        assert_eq!(relative(now - 2 * 3600, now), "2h ago");
        assert_eq!(relative(now - 3 * 86_400, now), "3d ago");
        assert_eq!(relative(now - 70 * 86_400, now), "2mo ago");
        assert_eq!(relative(now - 800 * 86_400, now), "2y ago");
    }

    #[test]
    fn osc52_sequence_carries_the_id_as_base64() {
        assert_eq!(base64(b"abc"), "YWJj");
        assert_eq!(base64(b"ab"), "YWI=");
        assert_eq!(base64(b"a"), "YQ==");
        assert_eq!(copy_sequence("abc"), "\u{1b}]52;c;YWJj\u{7}");
    }

    #[test]
    fn short_ids_are_seven_characters() {
        assert_eq!(short("0123456789abcdef"), "0123456");
        assert_eq!(short("abc"), "abc");
    }
}
