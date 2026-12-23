//! The branches place: local branches, remote-tracking branches and tags, one
//! section at a time, plus the fetch/push state in the header.
//!
//! Painted from [`crate::branches::Branches`]; nothing here calls git.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use crate::app::App;
use crate::branches::{Branches, Section};
use crate::history::short;
use crate::term::theme::Theme;

/// Width of the right-hand `↑2 ↓3` block.
const TRACK_WIDTH: usize = 12;

pub fn draw(frame: &mut Frame, app: &mut App, area: Rect) {
    let theme = &app.theme;
    let header = Rect { height: 1, ..area };
    let body = Rect {
        y: area.y + 1,
        height: area.height.saturating_sub(1),
        ..area
    };
    // The key handler has no terminal, so the renderer records its height.
    app.branches_height = body.height as usize;
    let branches = &app.branches;
    let mut section_hits = Vec::new();
    draw_header(frame, app, branches, theme, header, &mut section_hits);
    draw_body(frame, app, branches, theme, body);
    app.mouse_hits.extend(section_hits);
}

fn draw_header(
    frame: &mut Frame,
    app: &App,
    branches: &Branches,
    theme: &Theme,
    area: Rect,
    section_hits: &mut Vec<(Rect, crate::app::MouseAction)>,
) {
    let mut spans = Vec::new();
    let mut x = area.x;
    for section in Section::ALL {
        let count = match section {
            Section::Local => branches.refs.branches.len(),
            Section::Remotes => branches.refs.remotes.len(),
            Section::Tags => branches.refs.tags.len(),
        };
        let label = format!(" {}:{} ", section.title().to_lowercase(), count);
        let width = label.chars().count() as u16;
        section_hits.push((
            Rect {
                x,
                y: area.y,
                width: width.min(area.width.saturating_sub(x.saturating_sub(area.x))),
                height: 1,
            },
            crate::app::MouseAction::BranchSection(section),
        ));
        x += width;
        let style = if section == branches.section {
            theme.selected.add_modifier(Modifier::BOLD)
        } else {
            theme.dim
        };
        spans.push(Span::styled(label, style));
    }
    // The section tabs are visible above; spending 14 columns saying "tab
    // switches" would push the verbs off a 120-column footer.
    spans.push(Span::styled("", theme.dim));
    if branches.filtering_list() {
        spans.push(Span::styled(
            format!("  /{}", branches.filter),
            theme.modified,
        ));
    }

    if let Some(sync) = &app.sync {
        spans.push(Span::styled(
            format!("  ⟳ {}", sync.label()),
            theme.modified.add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled("  ctrl-k cancels", theme.dim));
    } else {
        let hint = match branches.section {
            Section::Local => {
                "  / filter  enter checkout  n new  R rename  d delete  u undo  U upstream  p push  P force  ?"
            }
            Section::Remotes => {
                "  / filter  f fetch  P prune  n add  R rename  U url  d remove  p push current  ?"
            }
            Section::Tags => "  / filter  n new tag  d delete  p push tag  enter explains  ?",
        };
        spans.push(Span::styled(hint, theme.dim));
    }
    let text: String = spans.iter().map(|span| span.content.as_ref()).collect();
    if let Some(byte) = text.find("/ filter") {
        let x = area.x + text[..byte].width() as u16;
        let phrase = "/ filter";
        let width = phrase.width() as u16;
        section_hits.push((
            Rect {
                x,
                y: area.y,
                width: width.min((area.x + area.width).saturating_sub(x)),
                height: 1,
            },
            crate::app::MouseAction::StartFilter,
        ));
    }
    frame.render_widget(Paragraph::new(vec![Line::from(spans)]), area);
}

fn draw_body(frame: &mut Frame, app: &App, branches: &Branches, theme: &Theme, area: Rect) {
    if let Some(error) = &branches.error {
        let message = Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled(format!("  {error}"), theme.deleted)),
            Line::from(Span::styled(
                "  r retries · esc goes back · run the git command in a terminal if it persists",
                theme.dim,
            )),
        ]);
        frame.render_widget(message, area);
        return;
    }
    if branches.is_empty() {
        let hint = match branches.section {
            Section::Local => "  no local branches — commit once and this one appears",
            Section::Remotes => "  no remote branches — add a remote with n, then fetch with f",
            Section::Tags => "  no tags — n creates one at the selected commit",
        };
        let message = Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled(hint, theme.dim)),
        ]);
        frame.render_widget(message, area);
        return;
    }

    let height = area.height as usize;
    let mut lines = Vec::with_capacity(height);
    for index in branches.offset..(branches.offset + height).min(branches.len()) {
        let selected = index == branches.selected;
        lines.push(row_line(app, branches, index, selected, area.width));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

fn row_line(
    app: &App,
    branches: &Branches,
    view: usize,
    selected: bool,
    width: u16,
) -> Line<'static> {
    let theme = &app.theme;
    let width = width.saturating_sub(2) as usize;
    // Rows are the filtered list; the cursor counts rows, the data does not.
    let Some(index) = branches.raw_index(view) else {
        return Line::default();
    };
    match branches.section {
        Section::Local => {
            let branch = &branches.refs.branches[index];
            let mut spans = vec![Span::styled(
                if branch.head {
                    format!(" ● {}", branch.name)
                } else {
                    format!("   {}", branch.name)
                },
                if branch.head {
                    theme.branch.add_modifier(Modifier::BOLD)
                } else {
                    theme.path
                },
            )];
            let tracking = if branch.gone {
                (" upstream gone", theme.conflict)
            } else if branch.upstream.is_some() && (branch.ahead > 0 || branch.behind > 0) {
                (
                    "",
                    if branch.behind > 0 {
                        theme.behind
                    } else {
                        theme.ahead
                    },
                )
            } else if branch.upstream.is_none() && !branch.head {
                (" not published", theme.dim)
            } else {
                ("", theme.dim)
            };
            if !tracking.0.is_empty() {
                spans.push(Span::styled(tracking.0.to_owned(), tracking.1));
            }
            let counts = if branch.ahead > 0 || branch.behind > 0 {
                format!(" ↑{} ↓{}", branch.ahead, branch.behind)
            } else {
                String::new()
            };
            spans.push(Span::styled(counts, theme.dim));
            spans.push(Span::styled(
                format!("  {:<sha$}", short(&branch.oid), sha = TRACK_WIDTH.min(7)),
                theme.dim,
            ));
            pad(spans, width, selected, theme)
        }
        Section::Remotes => {
            let remote = &branches.refs.remotes[index];
            let mut spans = vec![Span::styled(format!("   {}", remote.name), theme.path)];
            if remote.is_head {
                spans.push(Span::styled("  HEAD", theme.branch));
            }
            spans.push(Span::styled(
                if remote.tracked {
                    "  tracked".to_owned()
                } else {
                    "  no local branch".to_owned()
                },
                if remote.tracked {
                    theme.dim
                } else {
                    theme.untracked
                },
            ));
            spans.push(Span::styled(format!("  {}", short(&remote.oid)), theme.dim));
            pad(spans, width, selected, theme)
        }
        Section::Tags => {
            let tag = &branches.refs.tags[index];
            let mut spans = vec![Span::styled(format!("   {}", tag.name), theme.renamed)];
            spans.push(Span::styled(
                if tag.message.is_some() {
                    "  annotated".to_owned()
                } else {
                    "  lightweight".to_owned()
                },
                theme.dim,
            ));
            spans.push(Span::styled(format!("  {}", short(&tag.oid)), theme.dim));
            pad(spans, width, selected, theme)
        }
    }
}

/// Right-pad and highlight. The style is applied to padding too, so a selected
/// row reads as one block instead of a strobe, and the cursor bar goes in the
/// margin so the row is findable at a glance.
fn pad(
    mut spans: Vec<Span<'static>>,
    width: usize,
    selected: bool,
    theme: &Theme,
) -> Line<'static> {
    spans.insert(
        0,
        if selected {
            Span::styled("▌", theme.cursor_bar)
        } else {
            Span::raw(" ")
        },
    );
    if selected {
        for span in &mut spans {
            if span.style == theme.cursor_bar {
                continue;
            }
            let style = span.style.patch(theme.selected);
            *span = Span::styled(span.content.clone(), style);
        }
    }
    let used: usize = spans
        .iter()
        .map(|span| unicode_width::UnicodeWidthStr::width(span.content.as_ref()))
        .sum();
    let padding = width.saturating_sub(used);
    spans.push(Span::styled(" ".repeat(padding), Style::default()));
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::theme::ColorDepth;

    #[test]
    fn short_sha_is_seven_characters() {
        assert_eq!(short("0123456789abcdef"), "0123456");
    }

    #[test]
    fn the_tracking_column_fits_a_short_sha() {
        let short = "0123456";
        assert_eq!(short.len(), 7);
        assert!(TRACK_WIDTH >= short.len());
    }

    #[test]
    fn every_row_kind_has_a_style() {
        let theme = Theme::new(ColorDepth::TrueColor);
        // A head, a tracking branch, a tag and a remote row each reach for a
        // different field; touching them keeps the theme honest.
        let _ = (theme.branch, theme.path, theme.renamed, theme.dim);
    }
}
