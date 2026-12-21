//! The diff pane is meant to read like the VS Code diff editor, so the things
//! that make it recognisable are asserted against the rendered buffer rather
//! than against a text snapshot (which drops every style):
//!
//! * a changed row is washed edge to edge, not just coloured text;
//! * the words that changed carry a stronger wash than the rest of the row;
//! * an unchanged row is not washed at all;
//! * a row with no counterpart on one side is blank there, not a fake number;
//! * the change strip marks changed lines only.
//!
//! Colours are compared through the theme, so re-tuning the palette cannot
//! break this test while breaking the *look* still does.

use std::fs;
use std::path::Path;
use std::process::Command;

use git_diff::app::App;
use git_diff::cli::{Cli, ColorMode, Layout};
use git_diff::diff::view::Layout as DiffLayout;
use git_diff::git::Repo;
use git_diff::term::theme::{ColorDepth, Theme};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Color;

const WIDTH: u16 = 120;
const HEIGHT: u16 = 40;

fn git(cwd: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "git-diff tests")
        .env("GIT_AUTHOR_EMAIL", "tests@localhost")
        .env("GIT_COMMITTER_NAME", "git-diff tests")
        .env("GIT_COMMITTER_EMAIL", "tests@localhost")
        .env("LC_ALL", "C")
        .status()
        .expect("git should run");
    assert!(status.success(), "git {args:?} failed");
}

/// Three lines of dead code inserted between two lines of context, plus a
/// one-word edit — the two shapes the diff editor must handle.
fn fixture() -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("temp dir");
    let root = temp.path().join("repo");
    fs::create_dir_all(root.join("src")).expect("repo dir");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "git-diff tests"]);
    git(&root, &["config", "user.email", "tests@localhost"]);
    fs::write(
        root.join("src/main.rs"),
        "fn main() {\n    let total = 1;\n    println!(\"{total}\");\n}\n",
    )
    .expect("write");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "initial"]);
    fs::write(
        root.join("src/main.rs"),
        "fn main() {\n    let total = 2;\n    println!(\"{total}\");\n}\n",
    )
    .expect("write");
    temp
}

struct Cells {
    rows: Vec<Vec<(char, Color, Color)>>,
}

impl Cells {
    fn render(root: &Path, layout: DiffLayout) -> Cells {
        Self::render_with(root, layout, None)
    }

    fn render_with(root: &Path, layout: DiffLayout, keys: Option<&str>) -> Cells {
        let cli = Cli {
            path: root.to_path_buf(),
            frame: true,
            keys: keys.map(str::to_owned),
            layout: Some(Layout::Flat),
            color: Some(ColorMode::Always),
            no_syntax: true,
            config: None,
            no_config: true,
        };
        let repo = Repo::discover(root).expect("repository");
        let mut app = App::new(repo, &cli).expect("app");
        // These tests also exercise the overview ruler, which is opt-in now.
        app.config.minimap = true;
        // These tests pin the VS Code diff washes; the app default follows the
        // terminal palette, which has no guaranteed background colours.
        app.theme = Theme::with_theme(
            git_diff::term::theme::detect(ColorMode::Always),
            git_diff::term::theme::ThemeFamily::Gruvbox,
            git_diff::term::theme::ThemeMode::Dark,
        );
        if keys.is_none() {
            app.diff_layout = layout;
            app.load_diff("src/main.rs".to_owned(), false);
            // `load_diff` puts the keys in the patch, and a focused pane takes
            // the whole width. These tests look at the two panes side by side,
            // so the list keeps the keys.
            app.focus = git_diff::app::Focus::Worktree;
        }

        if let Some(keys) = keys {
            for token in git_diff::cli::Cli::split_keys(keys) {
                if let Some(key) = git_diff::term::input::key_from_token(&token) {
                    app.handle_key(key);
                }
            }
        }

        let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).expect("terminal");
        terminal
            .draw(|frame| git_diff::ui::layout::draw(frame, &mut app))
            .expect("draw");
        let buffer = terminal.backend().buffer();

        let mut rows = Vec::new();
        for y in 0..HEIGHT {
            let mut row = Vec::new();
            for x in 0..WIDTH {
                let cell = buffer.cell((x, y)).expect("cell");
                let symbol = cell.symbol().chars().next().unwrap_or(' ');
                row.push((symbol, cell.fg, cell.bg));
            }
            rows.push(row);
        }
        Cells { rows }
    }

    fn text(&self, y: usize) -> String {
        self.rows[y].iter().map(|(symbol, _, _)| *symbol).collect()
    }

    /// Row index of the first line whose text contains `needle`.
    fn find(&self, needle: &str) -> usize {
        (0..self.rows.len())
            .find(|y| self.text(*y).contains(needle))
            .unwrap_or_else(|| panic!("no row contains {needle:?}:\n{}", self.dump()))
    }

    fn dump(&self) -> String {
        (0..self.rows.len())
            .map(|y| self.text(y))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Where the diff pane's cursor margin sits: one column before the first
    /// gutter number (a digit, its sign, one space) found on any row. The
    /// geometry is the same on every row — context rows carry a blank sign,
    /// so the margin is read off a changed row instead of the queried one.
    /// There is no divider glyph to anchor on any more: the tone step
    /// between sidebar and editor is the seam.
    fn pane_start(&self, _y: usize) -> usize {
        self.rows
            .iter()
            .find_map(|row| {
                (20..row.len().saturating_sub(2)).find(|x| {
                    row[*x].0.is_ascii_digit()
                        && matches!(row[x + 1].0, '+' | '-')
                        && row[x + 2].0 == ' '
                })
            })
            .map(|x| x - 1)
            .unwrap_or_else(|| panic!("no gutter on any row:\n{}", self.dump()))
    }

    /// First column at or after `from` where `needle` starts, matched cell by
    /// cell so wide glyphs cannot shift the index.
    fn find_from(&self, y: usize, from: usize, needle: &str) -> Option<usize> {
        let needle: Vec<char> = needle.chars().collect();
        let row = &self.rows[y];
        (from..row.len().saturating_sub(needle.len() - 1)).find(|start| {
            row[*start..*start + needle.len()]
                .iter()
                .zip(&needle)
                .all(|((ch, _, _), want)| ch == want)
        })
    }

    /// Column of `needle` searched from the pane, not from the sidebar.
    fn column(&self, y: usize, needle: &str) -> usize {
        self.find_from(y, self.pane_start(y), needle)
            .unwrap_or_else(|| panic!("row {y} has no {needle:?}: {}", self.text(y)))
    }

    fn background(&self, y: usize, x: usize) -> Color {
        self.rows[y][x].2
    }

    /// Column of the overview-ruler tick on this row, if it has one: the
    /// minimap's change tick (`█`) at the right edge, falling back to the
    /// one-column ruler the renderer itself draws there.
    fn ruler(&self, y: usize) -> Option<usize> {
        self.rows[y]
            .iter()
            .rposition(|(symbol, _, _)| *symbol == '█')
            .or_else(|| {
                self.rows[y]
                    .iter()
                    .rposition(|(symbol, _, _)| *symbol == '▌')
            })
    }
}

fn expected(style: ratatui::style::Style) -> Color {
    style.bg.expect("theme style should set a background")
}

#[test]
fn a_changed_row_is_washed_from_the_gutter_to_the_pane_edge() {
    let temp = fixture();
    let cells = Cells::render(temp.path().join("repo").as_path(), DiffLayout::Inline);
    let theme = Theme::new(ColorDepth::TrueColor);

    let line = cells.find("let total = 2;");
    let text = cells.text(line);
    let start = cells.column(line, "let total");
    // The wash starts where the text starts and runs to the ruler column. The
    // words that changed are washed harder, so both washes count as "on".
    let washes = [expected(theme.add_bg), expected(theme.add_word)];
    let ruler = cells.ruler(line).expect("ruler tick");
    // The minimap strip owns the last six columns now; the wash must reach
    // it, not run underneath it.
    let end = ruler.min(WIDTH as usize - 6);
    for x in start..end {
        let bg = cells.background(line, x);
        assert!(
            washes.contains(&bg),
            "column {x} of an added row is not washed:\n{text}"
        );
    }
}

#[test]
fn the_edited_word_is_washed_harder_than_the_row() {
    let temp = fixture();
    let cells = Cells::render(temp.path().join("repo").as_path(), DiffLayout::Inline);
    let theme = Theme::new(ColorDepth::TrueColor);

    let row = cells.find("let total = 2;");
    let text = cells.text(row);
    let value = cells.column(row, "= 2") + 2;
    assert_eq!(
        cells.background(row, value),
        expected(theme.add_word),
        "the changed digit should carry the emphasis wash:\n{text}"
    );
    let name = cells.column(row, "total");
    assert_eq!(
        cells.background(row, name),
        expected(theme.add_bg),
        "unchanged text keeps the row wash"
    );
}

#[test]
fn a_removed_row_is_washed_red_and_an_unchanged_row_is_not_washed() {
    let temp = fixture();
    let cells = Cells::render(temp.path().join("repo").as_path(), DiffLayout::Inline);
    let theme = Theme::new(ColorDepth::TrueColor);

    let removed = cells.find("let total = 1;");
    let start = cells.column(removed, "total");
    assert_eq!(
        cells.background(removed, start),
        expected(theme.del_bg),
        "a removed row should be washed red"
    );

    let context = cells.find("println!");
    let start = cells.column(context, "println!");
    assert_eq!(
        cells.background(context, start),
        expected(theme.editor_bg),
        "an unchanged row carries no diff wash (only the editor surface)"
    );
}

#[test]
fn the_cursor_bar_follows_the_keys() {
    let temp = fixture();
    let root = temp.path().join("repo");
    let bars = |keys: Option<&str>| -> Vec<usize> {
        let cells = Cells::render_with(&root, DiffLayout::Inline, keys);
        // The margin is one column right of the sidebar divider; find it on the
        // first patch row and then scan the whole column.
        let row = cells.find("let total =");
        let margin = cells.pane_start(row);
        // The pane strip opens with the same glyph, so it is not a cursor bar.
        let strip = cells.find("(Working Tree)");
        (0..cells.rows.len())
            .filter(|y| *y != strip && cells.rows[*y][margin].0 == '▌')
            .collect()
    };

    let first = bars(Some("l"));
    assert_eq!(first.len(), 1, "one bar: {first:?}");
    let next = bars(Some("l,j"));
    assert_eq!(next.len(), 1, "still one bar: {next:?}");
    assert_eq!(
        next[0],
        first[0] + 1,
        "`j` moves the bar down one row: {first:?} → {next:?}"
    );
}

#[test]
fn the_cursor_gutter_stays_visible_on_a_washed_row() {
    let temp = fixture();
    let root = temp.path().join("repo");
    // Opening lands on the first changed row (`let total = 1;`), whose text
    // carries the red wash.
    let cells = Cells::render_with(&root, DiffLayout::Inline, Some("l"));
    let row = cells.find("let total = 1;");
    let margin = cells.pane_start(row);
    let number = cells.rows[row][margin + 1];
    let neighbour = cells.rows[row + 1][margin + 1];
    let theme = Theme::new(ColorDepth::TrueColor);

    assert_eq!(
        number.1,
        theme.cursor.fg.expect("cursor ink"),
        "the cursor line's number uses the bright cursor ink: {:?}",
        number
    );
    assert_ne!(
        number.1, neighbour.1,
        "and it differs from the rows above and below"
    );
    // The row keeps its wash: only the number brightens, not a solid block.
    assert_eq!(
        number.2,
        theme.editor_bg.bg.expect("editor surface"),
        "no solid gutter background on a washed row"
    );
    assert_eq!(
        cells.rows[row][margin + 4].2,
        theme.del_bg.bg.expect("removed row wash"),
        "the wash survives"
    );
}

#[test]
fn the_gutter_is_numbers_and_signs_like_the_editor() {
    let temp = fixture();
    let cells = Cells::render(temp.path().join("repo").as_path(), DiffLayout::Inline);
    let theme = Theme::new(ColorDepth::TrueColor);

    let row = cells.find("let total = 2;");
    // `▌2+ ` — the cursor margin, the number, the sign, one space, then the
    // text. No strip column in the gutter itself.
    let margin = cells.pane_start(row);
    assert!(
        matches!(cells.rows[row][margin].0, ' ' | '▌'),
        "the margin holds only the cursor bar: {}",
        cells.text(row)
    );
    // Exactly one row carries the bar, and it is the cursor's row.
    let bars: Vec<usize> = (0..cells.rows.len())
        .filter(|y| cells.rows[*y][margin].0 == '▌')
        .collect();
    assert_eq!(bars.len(), 1, "one cursor bar: {:?}", bars);
    let pane = margin + 1;
    assert_eq!(cells.rows[row][pane].0, '2', "{}", cells.text(row));
    assert_eq!(cells.rows[row][pane + 1].0, '+');
    assert_eq!(cells.rows[row][pane + 2].0, ' ');
    // The gutter itself is not washed; only the text area is. (The editor
    // surface shows through, which is the same statement in the new frame.)
    assert_eq!(cells.background(row, pane), expected(theme.editor_bg));

    let removed = cells.find("let total = 1;");
    let pane = cells.pane_start(removed) + 1;
    assert_eq!(cells.rows[removed][pane].0, '2');
    assert_eq!(cells.rows[removed][pane + 1].0, '-');

    // The overview ruler marks the change at the right edge.
    let ruler = cells.ruler(row).expect("ruler tick");
    assert!(ruler >= WIDTH as usize - 3, "ruler sits at the right edge");
    assert_eq!(cells.rows[row][ruler].1, theme.bar_add.fg.expect("bar"));
}

#[test]
fn split_view_shows_the_same_gutter_on_both_sides() {
    let temp = fixture();
    let cells = Cells::render(temp.path().join("repo").as_path(), DiffLayout::Split);
    let theme = Theme::new(ColorDepth::TrueColor);

    let row = cells.find("let total = 2;");
    // Two panes, each with its own gutter and sign.
    let left = cells.pane_start(row) + 1;
    let divider = cells
        .find_from(row, left, "│")
        .expect("divider between the panes");
    let right = divider + 2;

    assert_eq!(
        cells.find_from(row, left, "2-"),
        Some(left),
        "the left pane starts at its own number"
    );
    assert_eq!(
        cells.find_from(row, right, "2+"),
        Some(right),
        "the right pane numbers its own side"
    );
    // The wash covers the text area on each side.
    // Unchanged text keeps the line wash; the changed token gets the stronger one.
    let name = cells.column(row, "let");
    assert_eq!(
        cells.background(row, name),
        expected(theme.del_bg),
        "the left pane is washed red"
    );
    let right_name = cells.find_from(row, right, "let").expect("right text");
    assert_eq!(
        cells.background(row, right_name),
        expected(theme.add_bg),
        "the right pane is washed green"
    );
    // The overview ruler is a single column at the far right.
    assert!(cells.ruler(row).is_some_and(|x| x >= WIDTH as usize - 3));
    assert!(left < divider && divider < right);
}

#[test]
fn a_pure_insertion_leaves_the_other_pane_blank() {
    let temp = fixture();
    // Second commit adds a line, so one side has no line for it at all.
    let root = temp.path().join("repo");
    let mut content = fs::read_to_string(root.join("src/main.rs")).expect("read");
    content.push_str("// trailing note\n");
    fs::write(root.join("src/main.rs"), content).expect("write");

    let cells = Cells::render(&root, DiffLayout::Split);
    let row = cells.find("trailing note");
    let text = cells.text(row);
    // The left pane is blank on this row, so its margin is read off a normal
    // row (same geometry); the divider search starts there.
    let margin = cells.pane_start(cells.find("let total = 2;"));
    let divider = cells
        .find_from(row, margin, "│")
        .expect("divider between the panes");
    let left: String = text.chars().skip(margin).take(divider - margin).collect();
    let right: String = text.chars().skip(divider).collect();
    let left = left.as_str();
    let right = right.as_str();
    assert!(
        !left.contains('+') && !left.contains("trailing"),
        "the left pane should have no line for a pure insertion:\n{text}"
    );
    assert!(
        right.contains("trailing note") && right.contains('+'),
        "the added line should be on the right:\n{text}"
    );
    // The empty counterpart must not invent a line number there either.
    assert!(
        !left.chars().any(|ch| ch.is_ascii_digit()),
        "a filler row must not carry a number:\n{text}"
    );
}

#[test]
fn the_settings_popup_is_opaque() {
    // A popup that lets the list show through its own blank cells is unreadable,
    // so every cell of the panel must carry a background — including the empty
    // padding after a label.
    let temp = fixture();
    let root = temp.path().join("repo");
    let cells = Cells::render_with(&root, DiffLayout::Split, Some("f1"));

    let mut seen_panel = 0;
    for y in 0..HEIGHT as usize {
        let text = cells.text(y);
        if !text.contains("settings") {
            continue;
        }
        for (x, (_, _, bg)) in cells.rows[y].iter().enumerate() {
            if *bg != Color::Reset && x > 0 {
                seen_panel += 1;
            }
        }
    }
    assert!(
        seen_panel > 40,
        "the panel should paint its own background, saw {seen_panel} cells"
    );

    // Outside the popup the screen is still the normal list, not a dimmed layer.
    let top = cells.text(0);
    assert!(
        top.contains("watched") && top.contains("repo"),
        "the title bar must still be there: {top}"
    );
}
