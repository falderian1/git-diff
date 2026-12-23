//! `Ctrl+P`: fuzzy jump to a file, commit, branch, tag or command.
//!
//! Entries are read from the state the app already holds — snapshot files,
//! loaded history commits, refs, and the static command table — so the jump
//! list never invents a second data path.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::{
    text::{Line, Span},
};

use crate::app::App;
use crate::branches::Section;
use crate::ui::palette;

#[derive(Debug, Clone)]
pub enum Target {
    File(String),
    Commit(String),
    Branch(Section, String),
    Action(usize),
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub label: String,
    pub detail: String,
    pub target: Target,
    search: String,
}

impl Entry {
    fn new(label: String, detail: String, target: Target) -> Self {
        let search = format!("{label} {detail}").to_lowercase();
        Self {
            label,
            detail,
            target,
            search,
        }
    }
}

/// All jump targets in a stable order: changed files, loaded commits, refs,
/// then palette commands. Built on demand so it follows refreshes.
pub fn entries(app: &App) -> Vec<Entry> {
    let mut out = Vec::new();
    for entry in &app.snapshot.entries {
        out.push(Entry::new(
            entry.path.clone(),
            "file".to_owned(),
            Target::File(entry.path.clone()),
        ));
    }
    for commit in &app.history.commits {
        out.push(Entry::new(
            commit.subject.clone(),
            commit.short().to_owned(),
            Target::Commit(commit.oid.clone()),
        ));
    }
    for branch in &app.branches.refs.branches {
        out.push(Entry::new(
            branch.name.clone(),
            "branch".to_owned(),
            Target::Branch(Section::Local, branch.name.clone()),
        ));
    }
    for remote in &app.branches.refs.remotes {
        out.push(Entry::new(
            remote.name.clone(),
            "remote".to_owned(),
            Target::Branch(Section::Remotes, remote.name.clone()),
        ));
    }
    for tag in &app.branches.refs.tags {
        out.push(Entry::new(
            tag.name.clone(),
            "tag".to_owned(),
            Target::Branch(Section::Tags, tag.name.clone()),
        ));
    }
    for (index, command) in palette::COMMANDS.iter().enumerate() {
        out.push(Entry::new(
            command.label.to_owned(),
            command.shown.to_owned(),
            Target::Action(index),
        ));
    }
    out
}

pub fn matches(query: &str, entry: &Entry) -> bool {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    if entry.search.contains(&needle) {
        return true;
    }
    let mut chars = entry.search.chars();
    needle.chars().all(|want| chars.any(|have| have == want))
}

pub fn filtered(app: &App, query: &str) -> Vec<Entry> {
    entries(app)
        .into_iter()
        .filter(|entry| matches(query, entry))
        .collect()
}

fn truncate(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(width.saturating_sub(1)).collect();
    out.push('…');
    out
}

pub fn draw(frame: &mut Frame, app: &mut App, query: &str, selected: usize, area: Rect) {
    let theme = app.theme;
    let width = area.width.saturating_sub(6).min(78);
    let height = area.height.saturating_sub(6).min(20);
    let panel = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, panel);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.dim)
        .style(theme.panel)
        .title(Span::styled(" jump  ·  ctrl+p  ·  esc closes ", theme.path));
    let inner = block.inner(panel);
    frame.render_widget(block, panel);
    app.mouse_hits.push((
        Rect { height: 1, ..panel },
        crate::app::MouseAction::CloseOverlay,
    ));

    let found = filtered(app, query);
    let count = found.len();
    let shown = inner.height.saturating_sub(2) as usize;
    let start = selected.saturating_sub(shown.saturating_sub(1));
    let mut lines = Vec::with_capacity(shown + 1);
    lines.push(Line::from(vec![
        Span::styled("> ", theme.selected),
        Span::styled(query.to_owned(), theme.title),
        Span::styled("_", theme.dim),
    ]));
    let label_width = 48usize.min(inner.width.saturating_sub(14) as usize).max(12);
    for (offset, entry) in found.iter().skip(start).take(shown).enumerate() {
        let index = start + offset;
        let style = if index == selected {
            theme.selected
        } else {
            theme.dim
        };
        lines.push(Line::from(vec![
            Span::styled(
                format!(
                    "  {:<label_width$}",
                    truncate(&entry.label, label_width.saturating_sub(1))
                ),
                style,
            ),
            Span::raw(" "),
            Span::styled(truncate(&entry.detail, 10), theme.path),
        ]));
        app.mouse_hits.push((
            Rect {
                x: inner.x,
                y: inner.y + 1 + offset as u16,
                width: inner.width,
                height: 1,
            },
            crate::app::MouseAction::OverlayRow(index),
        ));
    }
    let list_area = Rect {
        height: inner.height.saturating_sub(1),
        ..inner
    };
    frame.render_widget(Paragraph::new(lines).style(theme.panel), list_area);

    let footer = format!(
        "  ↑↓ select  ·  enter jump  ·  {}/{}",
        if count == 0 {
            0
        } else {
            count.min(selected + 1)
        },
        count
    );
    let footer_area = Rect {
        x: inner.x,
        y: inner.y + inner.height.saturating_sub(1),
        width: inner.width,
        height: 1,
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            truncate(&footer, panel.width.saturating_sub(2) as usize),
            theme.dim,
        )))
        .style(theme.panel),
        footer_area,
    );
}
