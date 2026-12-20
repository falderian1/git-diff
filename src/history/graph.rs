//! Lane layout for the graph column.
//!
//! `git log --graph` prints artwork for a terminal, not data: it cannot say
//! which lane a commit is in, so a cursor cannot be drawn on top of it and a
//! ref pill cannot be placed after it. This module computes the same picture
//! from the parent list alone, so the renderer owns every cell.
//!
//! The model is one row per commit, newest first (the order `git log` gives).
//! A *lane* is a column waiting for a particular commit; when that commit
//! arrives it takes the lane, and its first parent inherits it. Extra parents
//! open lanes to the right, and a parent that another lane already waits for
//! merges into that lane.
//!
//! Lanes are drawn three columns apart (node, two strokes, next node), so the
//! dedicated Graph tab has room to breathe: a merge is `○──╮`, a join `├──○`,
//! a crossing `○──┼──╮`.
//!
//! When two lanes wait for the same commit the right-hand one is dropped: one
//! commit is drawn once, just as `git log --graph` collapses lanes.

/// The glyph a commit itself occupies.
pub const NODE: char = '○';

/// Visual columns per lane: the lane column plus two stroke columns before
/// the next lane starts.
pub const LANE_WIDTH: usize = 3;

/// One commit as the graph needs it: an id and the ids of its parents.
#[derive(Debug, Clone, Copy)]
pub struct Node<'a> {
    pub oid: &'a str,
    pub parents: &'a [&'a str],
}

/// The drawing for one commit row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    /// Logical lane the commit glyph is in (`node_column` is `lane * LANE_WIDTH`).
    pub lane: usize,
    /// Columns the parents were routed to, in parent order.
    pub parents: Vec<usize>,
    /// Lanes that already waited for a parent and receive it here.
    pub joins: Vec<usize>,
    /// Lanes opened on this row for parents.
    pub opens: Vec<usize>,
    /// One character per drawn cell, gaps between lanes included; padding to
    /// the right is implicit.
    pub cells: Vec<char>,
}

impl Row {
    /// Visual column of this row's commit dot.
    pub fn node_column(&self) -> usize {
        self.lane * LANE_WIDTH
    }

    /// True when `column` is this commit's own glyph rather than plumbing.
    pub fn is_node(&self, column: usize) -> bool {
        column == self.node_column() && self.cells.get(column) == Some(&NODE)
    }
}

/// The whole list, one row per commit, plus the width to reserve.
#[derive(Debug, Clone, Default)]
pub struct Graph {
    pub rows: Vec<Row>,
    pub width: usize,
}

const UP: u8 = 1;
const DOWN: u8 = 2;
const LEFT: u8 = 4;
const RIGHT: u8 = 8;

/// Box-drawing glyph for a cell's connections. A dangling half-line still gets
/// a full stroke, so a lane crossing the page edge never looks broken.
fn glyph(bits: u8) -> char {
    let up = bits & UP != 0;
    let down = bits & DOWN != 0;
    let left = bits & LEFT != 0;
    let right = bits & RIGHT != 0;
    match (up, down, left, right) {
        (false, false, false, false) => ' ',
        (true, false, false, false) | (false, true, false, false) | (true, true, false, false) => {
            '│'
        }
        (false, false, true, false) | (false, false, false, true) | (false, false, true, true) => {
            '─'
        }
        (true, false, false, true) => '╰',
        (true, false, true, false) => '╯',
        (false, true, false, true) => '╭',
        (false, true, true, false) => '╮',
        (true, true, false, true) => '├',
        (true, true, true, false) => '┤',
        (false, true, true, true) => '┬',
        (true, false, true, true) => '┴',
        (true, true, true, true) => '┼',
    }
}

/// Lay out `nodes` newest first.
pub fn build(nodes: &[Node<'_>]) -> Graph {
    let mut lanes: Vec<Option<String>> = Vec::new();
    let mut rows = Vec::with_capacity(nodes.len());
    let mut width = 0usize;

    for node in nodes {
        // Which lanes carry a line down from the row above, before this commit
        // reserves its own.
        let before: Vec<bool> = lanes.iter().map(Option::is_some).collect();

        let lane = match lanes
            .iter()
            .position(|slot| slot.as_deref() == Some(node.oid))
        {
            Some(index) => index,
            None => match lanes.iter().position(Option::is_none) {
                Some(index) => index,
                None => {
                    lanes.push(None);
                    lanes.len() - 1
                }
            },
        };
        // Reserve the lane while routing: it is this commit's, so it is neither
        // free for a parent nor waiting for one.
        lanes[lane] = Some(node.oid.to_owned());

        let mut targets = Vec::with_capacity(node.parents.len());
        let mut joins = Vec::new();
        let mut opens = Vec::new();
        let mut inherits = false;
        for parent in node.parents {
            if *parent == node.oid {
                // A commit cannot be its own parent; a graft or a broken
                // repository would otherwise draw a loop.
                continue;
            }
            let awaited = lanes
                .iter()
                .position(|slot| slot.as_deref() == Some(*parent))
                .filter(|existing| *existing != lane);
            let target = if let Some(existing) = awaited {
                // Another lane is already waiting for this commit: the line
                // bends into it instead of opening a second one.
                joins.push(existing);
                if targets.is_empty() {
                    inherits = false;
                }
                existing
            } else if targets.is_empty() {
                // The first parent inherits the lane, which is what makes a
                // linear history a single column.
                inherits = true;
                lane
            } else if let Some(free) = lanes.iter().position(Option::is_none) {
                lanes[free] = Some((*parent).to_owned());
                opens.push(free);
                free
            } else {
                lanes.push(Some((*parent).to_owned()));
                opens.push(lanes.len() - 1);
                lanes.len() - 1
            };
            targets.push(target);
        }

        let first_parent = node
            .parents
            .iter()
            .find(|parent| **parent != node.oid)
            .map(|parent| (*parent).to_owned());
        lanes[lane] = if inherits { first_parent } else { None };
        // Two lanes waiting for the same commit would both be drawn until it
        // arrives and then both claim it: keep the leftmost, free the rest.
        for index in 0..lanes.len() {
            let Some(oid) = lanes[index].clone() else {
                continue;
            };
            if lanes[..index]
                .iter()
                .any(|slot| slot.as_deref() == Some(&oid))
            {
                lanes[index] = None;
            }
        }
        while lanes.last().is_some_and(Option::is_none) {
            lanes.pop();
        }

        let lane_count = lanes
            .len()
            .max(before.len())
            .max(lane + 1)
            .max(targets.iter().map(|target| target + 1).max().unwrap_or(0));
        let columns = (lane_count - 1) * LANE_WIDTH + 1;
        let node_column = lane * LANE_WIDTH;
        let mut bits = vec![0u8; columns];

        // Lanes passing through this row keep their vertical stroke.
        for index in 0..lane_count {
            if index == lane {
                continue;
            }
            let column = index * LANE_WIDTH;
            if column >= columns {
                continue;
            }
            let up = before.get(index).copied().unwrap_or(false);
            let down = lanes.get(index).is_some_and(Option::is_some);
            if up && down {
                bits[column] |= UP | DOWN;
            } else if up {
                bits[column] |= UP;
            } else if down {
                bits[column] |= DOWN;
            }
        }

        // Horizontal arms from the commit dot to every routed parent lane.
        for &target in &targets {
            if target == lane {
                continue;
            }
            let target_column = target * LANE_WIDTH;
            let (left, right) = if node_column < target_column {
                (node_column, target_column)
            } else {
                (target_column, node_column)
            };
            for cell in bits.iter_mut().take(right).skip(left + 1) {
                *cell |= LEFT | RIGHT;
            }
            if target_column > node_column {
                bits[target_column] |= LEFT;
                bits[node_column] |= RIGHT;
            } else {
                bits[target_column] |= RIGHT;
                bits[node_column] |= LEFT;
            }
        }

        let mut cells: Vec<char> = (0..columns)
            .map(|column| {
                if column == node_column {
                    NODE
                } else {
                    glyph(bits[column])
                }
            })
            .collect();
        // Trailing empty cells are the renderer's padding, not part of the row.
        while cells.last() == Some(&' ') {
            cells.pop();
        }
        if cells.is_empty() {
            cells.push(NODE);
        }
        width = width.max(cells.len());

        rows.push(Row {
            lane,
            parents: targets,
            joins,
            opens,
            cells,
        });
    }

    Graph { rows, width }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(rows: &[(&str, &[&str])]) -> Graph {
        let parents: Vec<Vec<&str>> = rows.iter().map(|(_, parents)| parents.to_vec()).collect();
        let nodes: Vec<Node<'_>> = rows
            .iter()
            .zip(&parents)
            .map(|((oid, _), parents)| Node { oid, parents })
            .collect();
        build(&nodes)
    }

    fn cells(graph: &Graph) -> Vec<String> {
        graph
            .rows
            .iter()
            .map(|row| row.cells.iter().collect())
            .collect()
    }

    #[test]
    fn a_linear_history_is_one_lane() {
        let graph = graph(&[("a", &["b"]), ("b", &["c"]), ("c", &[])]);
        assert_eq!(graph.width, 1);
        assert_eq!(cells(&graph), vec!["○", "○", "○"]);
        assert!(graph.rows.iter().all(|row| row.lane == 0));
        assert!(graph.rows[2].parents.is_empty());
    }

    #[test]
    fn a_merge_opens_a_lane_and_joins_it_back() {
        let graph = graph(&[("a", &["b", "c"]), ("b", &["d"]), ("c", &["d"]), ("d", &[])]);
        assert_eq!(graph.width, 4);
        assert_eq!(cells(&graph), vec!["○──╮", "○  │", "├──○", "○"]);
        assert_eq!(graph.rows[0].opens, vec![1]);
        assert_eq!(graph.rows[2].joins, vec![0]);
        assert_eq!(graph.rows[2].lane, 1);
        // The commit row draws its own glyph, the plumbing rows do not.
        assert!(graph.rows[0].is_node(0) && !graph.rows[0].is_node(3));
        assert!(!graph.rows[2].is_node(0) && graph.rows[2].is_node(3));
    }

    #[test]
    fn an_octopus_merge_opens_one_lane_per_extra_parent() {
        let graph = graph(&[
            ("a", &["b", "c", "d"]),
            ("b", &["e"]),
            ("c", &["e"]),
            ("d", &["e"]),
            ("e", &[]),
        ]);
        assert_eq!(graph.rows[0].parents, vec![0, 1, 2]);
        assert_eq!(cells(&graph)[0], "○──┬──╮");
        assert_eq!(cells(&graph)[1], "○  │  │");
        assert_eq!(cells(&graph)[2], "├──○  │");
        assert_eq!(cells(&graph)[3], "├─────○");
        assert_eq!(graph.rows[1].lane, 0);
        assert_eq!(graph.rows[4].lane, 0);
    }

    #[test]
    fn criss_cross_history_keeps_one_commit_per_row() {
        let graph = graph(&[
            ("a", &["b", "c"]),
            ("b", &["d", "e"]),
            ("c", &["e", "d"]),
            ("d", &["f"]),
            ("e", &["f"]),
            ("f", &[]),
        ]);
        assert_eq!(graph.rows.len(), 6);
        assert_eq!(graph.width, 7);
        for row in &graph.rows {
            assert_eq!(
                row.cells.iter().filter(|cell| **cell == NODE).count(),
                1,
                "one commit per row: {:?}",
                row.cells
            );
            assert!(row.is_node(row.node_column()));
        }
        // Every routed parent has a stroke on its target column, so no line
        // can end in mid-air.
        for row in &graph.rows {
            for target in &row.parents {
                if *target == row.lane {
                    continue;
                }
                assert!(
                    matches!(
                        row.cells.get(target * LANE_WIDTH),
                        Some('╮' | '╭' | '├' | '┤' | '┼' | '┬' | '┴')
                    ),
                    "parent lane {target} has no junction in {:?}",
                    row.cells
                );
            }
        }
    }

    #[test]
    fn a_parent_outside_the_page_keeps_its_lane_open() {
        // A page that starts mid-history: `a`'s parent is older than the page.
        let graph = graph(&[("a", &["older"]), ("b", &["c"]), ("c", &[])]);
        assert_eq!(cells(&graph)[0], "○");
        assert_eq!(graph.rows[0].parents, vec![0]);
        // `older` never arrives, so lane 0 stays occupied and `b` starts a new
        // lane: exactly what a page boundary looks like — the line continues
        // off the page and the next commit is a separate one.
        assert_eq!(graph.rows[1].lane, 1);
        assert_eq!(cells(&graph)[1], "│  ○");
    }

    #[test]
    fn many_heads_keep_distinct_lanes_instead_of_overwriting_one() {
        let mut rows: Vec<(String, Vec<String>)> = Vec::new();
        for index in 0..12 {
            rows.push((
                format!("head{index}"),
                vec!["shared".to_owned(), format!("p{index}")],
            ));
        }
        rows.push(("shared".to_owned(), Vec::new()));
        let owned: Vec<(String, Vec<String>)> = rows;
        let parents: Vec<Vec<&str>> = owned
            .iter()
            .map(|(_, parents)| parents.iter().map(String::as_str).collect())
            .collect();
        let nodes: Vec<Node<'_>> = owned
            .iter()
            .zip(&parents)
            .map(|((oid, _), parents)| Node { oid, parents })
            .collect();
        let graph = build(&nodes);
        // The old cap forced new commits into the last lane and silently
        // dropped parent edges; every lane now has its own column.
        assert_eq!(graph.rows.len(), 13);
        assert!(graph.width >= 15);
        assert!(graph.rows.iter().all(|row| row.is_node(row.node_column())));
    }

    #[test]
    fn an_empty_log_has_no_rows_and_no_width() {
        let graph = build(&[]);
        assert!(graph.rows.is_empty());
        assert_eq!(graph.width, 0);
    }

    #[test]
    fn a_self_parent_does_not_loop() {
        let graph = graph(&[("a", &["a", "b"]), ("b", &[])]);
        // The self-parent is dropped, so `b` becomes the first parent and
        // inherits the lane; the loop this guards against is a lane pointing
        // back at the row above it.
        assert_eq!(graph.rows[0].parents, vec![0]);
        assert_eq!(cells(&graph), vec!["○", "○"]);
    }
}
