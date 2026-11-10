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
//! When two lanes wait for the same commit the right-hand one is dropped: one
//! commit is drawn once. On criss-cross history that can leave a merge line
//! ending a row before its commit — the price of a compact graph, and the same
//! compromise `git log --graph` makes when it collapses lanes.

/// A graph wider than this says less than it costs: the subject and the stats
/// columns are what a reader is looking for.
pub const MAX_LANES: usize = 8;

/// The glyph a commit itself occupies.
pub const NODE: char = '●';

/// One commit as the graph needs it: an id and the ids of its parents.
#[derive(Debug, Clone, Copy)]
pub struct Node<'a> {
    pub oid: &'a str,
    pub parents: &'a [&'a str],
}

/// The drawing for one commit row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    /// Column the commit glyph is in.
    pub lane: usize,
    /// Columns the parents were routed to, in parent order.
    pub parents: Vec<usize>,
    /// Lanes that already waited for a parent and receive it here.
    pub joins: Vec<usize>,
    /// Lanes opened on this row for parents.
    pub opens: Vec<usize>,
    /// One character per column; padding to the right is implicit.
    pub cells: Vec<char>,
}

impl Row {
    /// True when `column` is this commit's own glyph rather than plumbing.
    pub fn is_node(&self, column: usize) -> bool {
        column == self.lane && self.cells.get(column) == Some(&NODE)
    }
}

/// The whole list, one row per commit, plus the width to reserve.
#[derive(Debug, Clone, Default)]
pub struct Graph {
    pub rows: Vec<Row>,
    pub width: usize,
}

/// Lay out `nodes` newest first.
pub fn build(nodes: &[Node<'_>]) -> Graph {
    let mut lanes: Vec<Option<String>> = Vec::new();
    let mut rows = Vec::with_capacity(nodes.len());
    let mut width = 0;

    for node in nodes {
        // The lane already waiting for this commit, else a free one, else a new
        // one, else — at the cap — the last lane, which is the most recently
        // opened and so the least established line in the picture.
        let lane = match lanes
            .iter()
            .position(|slot| slot.as_deref() == Some(node.oid))
        {
            Some(index) => index,
            None => match lanes.iter().position(Option::is_none) {
                Some(index) => index,
                None if lanes.len() < MAX_LANES => {
                    lanes.push(None);
                    lanes.len() - 1
                }
                None => MAX_LANES - 1,
            },
        };
        while lanes.len() <= lane && lanes.len() < MAX_LANES {
            lanes.push(None);
        }
        // Reserve the lane while routing: it is this commit's, so it is neither
        // free for a parent nor waiting for one.
        lanes[lane] = Some(node.oid.to_owned());

        // The row starts as the plumbing that passes through it.
        let mut cells: Vec<char> = lanes
            .iter()
            .map(|slot| if slot.is_some() { '│' } else { ' ' })
            .collect();
        if cells.len() <= lane {
            cells.resize(lane + 1, ' ');
        }
        cells[lane] = NODE;

        // Route the parents before touching the lanes: each target is read from
        // the state the row above left behind.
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
            } else if lanes.len() < MAX_LANES {
                lanes.push(Some((*parent).to_owned()));
                opens.push(lanes.len() - 1);
                lanes.len() - 1
            } else {
                // No room: the parent is real but cannot be drawn without
                // widening the column past the cap.
                continue;
            };
            targets.push(target);
        }

        for target in &targets {
            let target = *target;
            if target == lane {
                continue;
            }
            if cells.len() <= target {
                cells.resize(target + 1, ' ');
            }
            let (from, to) = if target > lane {
                (lane + 1, target)
            } else {
                (target, lane)
            };
            for cell in cells.iter_mut().take(to).skip(from) {
                // A crossing keeps its vertical meaning readable while showing
                // that something runs through it.
                *cell = match *cell {
                    '│' => '┼',
                    ' ' => '─',
                    other => other,
                };
            }
            cells[target] = if target > lane { '╮' } else { '╯' };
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

        width = width.max(cells.len().min(MAX_LANES));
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
        assert_eq!(cells(&graph), vec!["●", "●", "●"]);
        assert!(graph.rows.iter().all(|row| row.lane == 0));
        assert!(graph.rows[2].parents.is_empty());
    }

    #[test]
    fn a_merge_opens_a_lane_and_joins_it_back() {
        let graph = graph(&[("a", &["b", "c"]), ("b", &["d"]), ("c", &["d"]), ("d", &[])]);
        assert_eq!(graph.width, 2);
        assert_eq!(cells(&graph), vec!["●╮", "●│", "╯●", "●"]);
        assert_eq!(graph.rows[0].opens, vec![1]);
        assert_eq!(graph.rows[2].joins, vec![0]);
        assert_eq!(graph.rows[2].lane, 1);
        // The commit row draws its own glyph, the plumbing rows do not.
        assert!(graph.rows[0].is_node(0) && !graph.rows[0].is_node(1));
        assert!(!graph.rows[2].is_node(0) && graph.rows[2].is_node(1));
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
        assert_eq!(cells(&graph)[0], "●╮╮");
        assert_eq!(graph.rows[1].lane, 0);
        assert_eq!(graph.rows[4].lane, 0);
    }

    #[test]
    fn criss_cross_history_stays_within_the_page_width() {
        let graph = graph(&[
            ("a", &["b", "c"]),
            ("b", &["d", "e"]),
            ("c", &["e", "d"]),
            ("d", &["f"]),
            ("e", &["f"]),
            ("f", &[]),
        ]);
        assert_eq!(graph.rows.len(), 6);
        assert_eq!(graph.width, 3);
        for row in &graph.rows {
            assert_eq!(
                row.cells.iter().filter(|cell| **cell == NODE).count(),
                1,
                "one commit per row: {:?}",
                row.cells
            );
            assert!(row.cells.len() <= MAX_LANES);
            assert!(row.lane < row.cells.len());
        }
        // Every routed parent has a corner glyph on its child's row, so no
        // line can end in mid-air.
        for row in &graph.rows {
            for target in &row.parents {
                if *target == row.lane {
                    continue;
                }
                assert!(
                    matches!(row.cells.get(*target), Some('╮') | Some('╯')),
                    "parent lane {target} has no corner in {:?}",
                    row.cells
                );
            }
        }
    }

    #[test]
    fn a_parent_outside_the_page_keeps_its_lane_open() {
        // A page that starts mid-history: `a`'s parent is older than the page.
        let graph = graph(&[("a", &["older"]), ("b", &["c"]), ("c", &[])]);
        assert_eq!(cells(&graph)[0], "●");
        assert_eq!(graph.rows[0].parents, vec![0]);
        // `older` never arrives, so lane 0 stays occupied and `b` starts a new
        // lane: exactly what a page boundary looks like — the line continues
        // off the page and the next commit is a separate one.
        assert_eq!(graph.rows[1].lane, 1);
        assert_eq!(cells(&graph)[1], "│●");
    }

    #[test]
    fn many_heads_are_capped_instead_of_widening_forever() {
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
        assert!(graph.width <= MAX_LANES);
        assert!(graph.rows.iter().all(|row| row.cells.len() <= MAX_LANES));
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
        assert_eq!(cells(&graph), vec!["●", "●"]);
    }
}
