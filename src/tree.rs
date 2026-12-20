//! Directory grouping for the worktree list.
//!
//! The list a user sees in the sidebar is either flat (git's own order, grouped
//! by stage) or a tree, where every directory is one collapsible row and the
//! rows beneath it are the files it holds. A directory row is not decoration:
//! staging, discarding and marking it apply to every file underneath, which is
//! the whole reason to group them.
//!
//! This module is only the shape of that list. It takes `(index, path)` pairs
//! and the set of collapsed directories, and returns the rows that are visible —
//! no git, no ratatui, no `App`, so the ordering rules can be tested on their own.

use std::collections::{BTreeMap, BTreeSet};

/// One visible line of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    /// A directory row. `count` is the number of files anywhere beneath it, so
    /// a collapsed directory still says how much it is hiding.
    Dir {
        path: String,
        depth: usize,
        count: usize,
        open: bool,
    },
    /// A file row; `index` points into the snapshot's entry list.
    File { index: usize, depth: usize },
}

/// Build the visible rows for one group.
///
/// `entries` are `(index into the snapshot, path)`; `collapsed` holds directory
/// paths (without a group) that the user has closed. Directories come before
/// files at every level, each sorted case-insensitively, because that is the
/// order a file manager uses and the one people scan fastest.
pub fn build(entries: &[(usize, String)], collapsed: &BTreeSet<String>) -> Vec<Node> {
    let mut root = Dir::default();
    for (index, path) in entries {
        let mut parts: Vec<&str> = path.split('/').collect();
        let name = parts.pop().unwrap_or_default();
        let mut node = &mut root;
        for part in parts {
            node = node.dirs.entry(part.to_owned()).or_default();
        }
        node.files.push((*index, name.to_owned()));
    }

    let mut rows = Vec::new();
    walk(&mut root, "", 0, collapsed, &mut rows);
    rows
}

/// A directory while the tree is being built.
#[derive(Default)]
struct Dir {
    dirs: BTreeMap<String, Dir>,
    files: Vec<(usize, String)>,
}

impl Dir {
    fn count(&self) -> usize {
        self.files.len() + self.dirs.values().map(Dir::count).sum::<usize>()
    }

    fn sort(&mut self) {
        self.files.sort_by(|left, right| compare(&left.1, &right.1));
    }
}

fn compare(left: &str, right: &str) -> std::cmp::Ordering {
    left.to_lowercase()
        .cmp(&right.to_lowercase())
        .then_with(|| left.cmp(right))
}

fn walk(
    node: &mut Dir,
    prefix: &str,
    depth: usize,
    collapsed: &BTreeSet<String>,
    rows: &mut Vec<Node>,
) {
    node.sort();
    // BTreeMap iterates in byte order, so uppercase names would always come
    // first. Match the case-insensitive order files use.
    let mut names: Vec<String> = node.dirs.keys().cloned().collect();
    names.sort_by(|left, right| compare(left, right));
    for name in names {
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let open = !collapsed.contains(&path);
        let child = node.dirs.get_mut(&name).expect("directory vanished");
        rows.push(Node::Dir {
            path: path.clone(),
            depth,
            count: child.count(),
            open,
        });
        if open {
            walk(child, &path, depth + 1, collapsed, rows);
        }
    }
    for (index, _) in &node.files {
        rows.push(Node::File {
            index: *index,
            depth,
        });
    }
}

/// The directory a row's path lives in, if any: `src/diff/view.rs` →
/// `src/diff`. Used to keep the cursor on the same directory when the tree is
/// rebuilt under it.
pub fn parent(path: &str) -> Option<&str> {
    path.rfind('/').map(|index| &path[..index])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(paths: &[&str]) -> Vec<(usize, String)> {
        paths
            .iter()
            .enumerate()
            .map(|(index, path)| (index, (*path).to_owned()))
            .collect()
    }

    fn names(rows: &[Node]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Node::Dir { path, open, .. } => {
                    format!("{path}/{}", if *open { "" } else { " closed" })
                }
                Node::File { index, .. } => format!("file{index}"),
            })
            .collect()
    }

    #[test]
    fn a_flat_repo_has_no_directory_rows() {
        let rows = build(&entries(&["a.txt", "b.txt"]), &BTreeSet::new());
        assert_eq!(
            rows,
            vec![
                Node::File { index: 0, depth: 0 },
                Node::File { index: 1, depth: 0 }
            ]
        );
    }

    #[test]
    fn directories_come_before_files() {
        let rows = build(&entries(&["zzz.txt", "src/main.rs"]), &BTreeSet::new());
        assert_eq!(
            rows,
            vec![
                Node::Dir {
                    path: "src".to_owned(),
                    depth: 0,
                    count: 1,
                    open: true
                },
                Node::File { index: 1, depth: 1 },
                Node::File { index: 0, depth: 0 },
            ]
        );
    }

    #[test]
    fn nesting_grows_depth_and_counts_the_leaves() {
        let rows = build(
            &entries(&["src/diff/view.rs", "src/diff/word.rs", "src/main.rs"]),
            &BTreeSet::new(),
        );
        let dirs: Vec<_> = rows
            .iter()
            .filter_map(|row| match row {
                Node::Dir {
                    path, depth, count, ..
                } => Some((path.as_str(), *depth, *count)),
                Node::File { .. } => None,
            })
            .collect();
        assert_eq!(dirs, vec![("src", 0, 3), ("src/diff", 1, 2)]);
        // Depth is what the renderer indents by, so a nested file must not sit
        // at the same depth as its directory.
        assert_eq!(
            rows.iter()
                .filter_map(|row| match row {
                    Node::File { depth, .. } => Some(*depth),
                    Node::Dir { .. } => None,
                })
                .collect::<Vec<_>>(),
            vec![2, 2, 1]
        );
    }

    #[test]
    fn a_collapsed_directory_hides_its_subtree_but_keeps_its_count() {
        let collapsed: BTreeSet<String> = ["src".to_owned()].into();
        let rows = build(
            &entries(&["src/diff/view.rs", "src/main.rs", "top.txt"]),
            &collapsed,
        );
        assert_eq!(
            rows,
            vec![
                Node::Dir {
                    path: "src".to_owned(),
                    depth: 0,
                    count: 2,
                    open: false
                },
                Node::File { index: 2, depth: 0 },
            ]
        );
    }

    #[test]
    fn sorting_is_case_insensitive_and_directories_win_ties() {
        let rows = build(
            &entries(&["Readme.md", "app.rs", "App/x.rs"]),
            &BTreeSet::new(),
        );
        let order = names(&rows);
        assert_eq!(order[0], "App/");
        assert_eq!(order[1], "file2");
        assert_eq!(order[2], "file1");
        assert_eq!(order[3], "file0");
    }

    #[test]
    fn a_deeper_collapse_does_not_close_its_parent() {
        let collapsed: BTreeSet<String> = ["src/diff".to_owned()].into();
        let rows = build(&entries(&["src/diff/view.rs", "src/main.rs"]), &collapsed);
        assert!(matches!(&rows[0], Node::Dir { path, open: true, .. } if path == "src"));
        assert!(matches!(&rows[1], Node::Dir { path, open: false, .. } if path == "src/diff"));
        assert!(matches!(rows[2], Node::File { index: 1, .. }));
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn parent_is_the_directory_of_a_path() {
        assert_eq!(parent("src/diff/view.rs"), Some("src/diff"));
        assert_eq!(parent("top.txt"), None);
    }
}
