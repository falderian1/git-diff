//! Screen frame: a two-line header, the worktree body, a one-line footer.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::app::App;
use crate::git::status::{Counts, Head};
use crate::ui::worktree;

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    let chunks = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .split(area);

    frame.render_widget(Paragraph::new(header_lines(app)), chunks[0]);
    worktree::draw(frame, chunks[1], app);
    frame.render_widget(Paragraph::new(footer_line(app)), chunks[2]);
}

fn header_lines(app: &App) -> Vec<Line<'static>> {
    let theme = &app.theme;

    let mut first = vec![
        Span::styled(
            app.repo_name.clone(),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::styled("  ", theme.dim),
    ];

    let head = match &app.snapshot.head {
        Head::Branch(name) => name.clone(),
        Head::Unborn(name) => format!("{name} (no commits)"),
        Head::Detached(_) => app.snapshot.head.to_string(),
    };
    first.push(Span::styled(head, theme.branch));

    if let Some(upstream) = &app.snapshot.upstream {
        first.push(Span::styled(format!("  {upstream}"), theme.dim));
        if app.snapshot.ahead > 0 {
            first.push(Span::styled(
                format!("  up {}", app.snapshot.ahead),
                theme.ahead,
            ));
        }
        if app.snapshot.behind > 0 {
            first.push(Span::styled(
                format!("  down {}", app.snapshot.behind),
                theme.behind,
            ));
        }
    }

    if let Some(operation) = app.operation {
        first.push(Span::raw("  "));
        first.push(Span::styled(
            format!(" {} ", operation.label()),
            Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD),
        ));
    }

    vec![Line::from(first), Line::from(second_header(app))]
}

fn second_header(app: &App) -> Vec<Span<'static>> {
    let theme = &app.theme;
    let counts: Counts = app.counts;
    let cells = [
        (counts.staged, "staged", theme.added),
        (counts.changes, "changes", theme.modified),
        (counts.conflicts, "conflicts", theme.conflict),
        (counts.untracked, "untracked", theme.untracked),
    ];

    let mut spans = Vec::new();
    for (index, (count, label, style)) in cells.into_iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled("  ", theme.dim));
        }
        spans.push(Span::styled(
            format!("{count} {label}"),
            if count == 0 { theme.dim } else { style },
        ));
    }

    if app.layout == crate::cli::Layout::Tree {
        spans.push(Span::styled("  [tree: M1]", theme.dim));
    }

    spans
}

fn footer_line(app: &App) -> Line<'static> {
    let theme = &app.theme;
    if let Some(notice) = &app.notice {
        return Line::from(Span::styled(notice.clone(), theme.modified));
    }

    if app.rows.is_empty() {
        // The body already says the tree is clean; the footer is only the hint.
        return Line::from(Span::styled("q quit  r refresh", theme.dim));
    }

    let path = app
        .selected_entry()
        .map(|entry| entry.path.clone())
        .unwrap_or_default();

    Line::from(vec![
        Span::styled(path, theme.path),
        Span::styled("   q quit  j/k move  r refresh  t tree", theme.dim),
    ])
}
