//! The conflict resolver: three columns, every block, one cursor.
//!
//! The panes are the three sides git kept in the index — ours (`:2:`), base
//! (`:1:`) and theirs (`:3:`) — in the order a merge reads: what this branch
//! has, what both started from, what is coming in.
//!
//! Which side a user is looking at is not a mode: the columns are always all
//! there, and the choice keys (`o`, `t`, `b`, `x`, `r`) act on the block under
//! the cursor. One keystroke per decision, and the block you just decided stays
//! on screen wearing its answer.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block as Widget, Borders, Paragraph};

use crate::app::Resolver;
use crate::merge::{Choice, Conflict, FineMerge, FineSource, ResultEditor};
use crate::term::theme::Theme;
use crate::ui::layout::{GUTTER, plain_divider as divider};

/// How many shared lines are drawn above a conflict. Three is enough to place
/// it in the function around it without pushing the next block off screen.
const CONTEXT_SHOWN: usize = 3;

/// One column: the title it shows and the side it reads.
#[derive(Clone, Copy)]
enum Side {
    Ours,
    Base,
    Theirs,
}

impl Side {
    fn title(self) -> &'static str {
        match self {
            Self::Ours => "ours (HEAD)",
            Self::Base => "base",
            Self::Theirs => "theirs",
        }
    }

    fn lines(self, conflict: &Conflict) -> &[String] {
        match self {
            Self::Ours => &conflict.ours,
            Self::Base => &conflict.base,
            Self::Theirs => &conflict.theirs,
        }
    }

    fn column(self) -> usize {
        match self {
            Self::Ours => 0,
            Self::Base => 1,
            Self::Theirs => 2,
        }
    }
}

pub fn draw(
    frame: &mut Frame,
    resolver: &Resolver,
    theme: &Theme,
    area: Rect,
    hits: &mut Vec<(Rect, crate::app::MouseAction)>,
) {
    let outer = Widget::default()
        .borders(Borders::ALL)
        .border_style(theme.dim)
        .title(Span::styled(resolver.title(), theme.path));
    let inner = outer.inner(area);
    frame.render_widget(outer, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let footer = inner.height.saturating_sub(1);
    let body = Rect {
        height: footer,
        ..inner
    };
    if let Some(editor) = &resolver.editor {
        draw_result_editor(frame, editor, theme, body);
        draw_inner_footer(
            frame,
            inner,
            footer,
            "type to edit  enter newline  ctrl+s / f5 apply  esc cancel",
            theme,
        );
        return;
    }
    if let Some(fine) = &resolver.fine {
        draw_fine_merge(frame, fine, theme, body);
        draw_inner_footer(
            frame,
            inner,
            footer,
            "j/k line  space pick  J/K order  o ours  t theirs  b both  r base  x clear  a all  enter apply  esc cancel",
            theme,
        );
        return;
    }
    // Below this width three columns of code are not columns, they are
    // confetti: the base pane folds away and the two sides share the screen.
    // The conflict itself is still readable, and the resolution keys are the
    // same ones.
    let sides: &[Side] = if body.width < 100 {
        &[Side::Ours, Side::Theirs]
    } else {
        &[Side::Ours, Side::Base, Side::Theirs]
    };
    let mut constraints = Vec::with_capacity(sides.len() * 2 - 1);
    for (index, _) in sides.iter().enumerate() {
        if index > 0 {
            constraints.push(Constraint::Length(GUTTER));
        }
        constraints.push(Constraint::Fill(1));
    }
    let columns = Layout::horizontal(constraints).split(body);
    let mut block_hits = Vec::new();
    let mut column = 0;
    for (index, side) in sides.iter().enumerate() {
        if index > 0 {
            divider(frame, columns[column], theme);
            column += 1;
        }
        draw_side(
            frame,
            columns[column],
            *side,
            resolver,
            theme,
            &mut block_hits,
        );
        column += 1;
    }
    for (rect, index) in block_hits {
        hits.push((rect, crate::app::MouseAction::MergeBlock(index)));
    }

    let keys = if resolver.unresolved() == 0 {
        "j/k block  v range  w words  o ours  t theirs  b both  x neither  r base  u undo  s save  m stage  f fine  E result  R recipe  A recipes  c continue  q quit"
    } else {
        "j/k block  v range  w words  o ours  t theirs  b both  x neither  r base  u undo  s save  m stage  f fine  E result  R recipe  A recipes  a abort  q quit"
    };
    draw_inner_footer(frame, inner, footer, keys, theme);
    let clickable: [(&str, crate::app::MouseAction); 10] = [
        ("o ours", crate::app::MouseAction::MergeChoice(Choice::Ours)),
        (
            "t theirs",
            crate::app::MouseAction::MergeChoice(Choice::Theirs),
        ),
        ("b both", crate::app::MouseAction::MergeChoice(Choice::Both)),
        (
            "x neither",
            crate::app::MouseAction::MergeChoice(Choice::Neither),
        ),
        ("r base", crate::app::MouseAction::MergeChoice(Choice::Base)),
        ("u undo", crate::app::MouseAction::MergeUndo),
        ("s save", crate::app::MouseAction::MergeSave),
        ("m save+stage", crate::app::MouseAction::MergeStage),
        ("c continue", crate::app::MouseAction::MergeContinue),
        ("a abort", crate::app::MouseAction::MergeAbort),
    ];
    for (label, action) in clickable {
        if let Some(offset) = keys.find(label) {
            let x = inner.x + offset as u16;
            if x < inner.x + inner.width {
                hits.push((
                    Rect {
                        x,
                        y: inner.y + footer,
                        width: (label.len() as u16).min(inner.x + inner.width - x),
                        height: 1,
                    },
                    action,
                ));
            }
        }
    }
}

/// The one-line hint inside the resolver border.
fn draw_inner_footer(frame: &mut Frame, inner: Rect, footer: u16, keys: &str, theme: &Theme) {
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(keys.to_owned(), theme.dim))),
        Rect {
            y: inner.y + footer,
            height: 1,
            ..inner
        },
    );
}

/// Full-width line picker: every candidate line from the three sides, with a
/// checkbox or its 1-based result position, and the cursor on the current row.
fn draw_fine_merge(frame: &mut Frame, fine: &FineMerge, theme: &Theme, area: Rect) {
    let mut lines: Vec<Line> = Vec::new();
    let mut selected_top = 0usize;
    for (index, line) in fine.lines.iter().enumerate() {
        let selected = index == fine.cursor;
        if selected {
            selected_top = lines.len();
        }
        let prefix = if selected { "▌ " } else { "  " };
        let check = match fine.order_position(index) {
            Some(position) => format!("[{position}] "),
            None => "[ ] ".to_owned(),
        };
        let source = format!("{:<7}", line.source.label());
        let source_style = match line.source {
            FineSource::Ours => theme.added,
            FineSource::Base => theme.dim,
            FineSource::Theirs => theme.modified,
        };
        let mut spans = vec![
            Span::styled(prefix, if selected { theme.selected } else { theme.dim }),
            Span::styled(
                check,
                if fine.order_position(index).is_some() {
                    theme.title
                } else {
                    theme.dim
                },
            ),
            Span::styled(source, source_style),
            Span::styled(line.text.clone(), Style::default()),
        ];
        if selected {
            for span in &mut spans {
                span.style = theme.selected;
            }
        }
        lines.push(Line::from(spans));
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            "  (no lines on any side — enter resolves to neither)",
            theme.dim,
        )));
    }
    let height = area.height as usize;
    let scroll = selected_top.saturating_sub(height.saturating_sub(1) / 2);
    frame.render_widget(
        Paragraph::new(lines).scroll((scroll.min(u16::MAX as usize) as u16, 0)),
        area,
    );
}

/// Full-width editable result with line numbers and a visible cursor cell.
fn draw_result_editor(frame: &mut Frame, editor: &ResultEditor, theme: &Theme, area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let height = area.height as usize;
    let scroll = editor.line.saturating_sub(height.saturating_sub(1));
    let number_width = (editor.lines.len().max(1).to_string().len() + 1) as u16;
    let text_width = area.width.saturating_sub(number_width).saturating_sub(1) as usize;
    let pan = if editor.col >= text_width && text_width > 0 {
        editor.col - text_width + 1
    } else {
        0
    };
    let mut lines: Vec<Line> = Vec::with_capacity(height);
    for (offset, text) in editor.lines.iter().skip(scroll).take(height).enumerate() {
        let number = scroll + offset + 1;
        let mut spans = vec![
            Span::styled(
                format!("{number:>width$} ", width = number_width as usize - 1),
                theme.dim,
            ),
            Span::raw(" "),
        ];
        let chars: Vec<char> = text.chars().collect();
        if number - 1 == editor.line {
            let cursor = editor.col.min(chars.len());
            let before: String = chars
                .iter()
                .skip(pan)
                .take(cursor.saturating_sub(pan))
                .collect();
            if !before.is_empty() {
                spans.push(Span::raw(before));
            }
            if cursor < chars.len() {
                spans.push(Span::styled(
                    chars[cursor].to_string(),
                    theme.selected.add_modifier(Modifier::REVERSED),
                ));
                let after: String = chars.iter().skip(cursor + 1).collect();
                if !after.is_empty() {
                    spans.push(Span::raw(after));
                }
            } else if text_width > 0 {
                spans.push(Span::styled(
                    " ",
                    theme.selected.add_modifier(Modifier::REVERSED),
                ));
            }
        } else {
            let visible: String = chars.iter().skip(pan).collect();
            spans.push(Span::raw(visible));
        }
        lines.push(Line::from(spans));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_side(
    frame: &mut Frame,
    area: Rect,
    side: Side,
    resolver: &Resolver,
    theme: &Theme,
    block_hits: &mut Vec<(Rect, usize)>,
) {
    let block = Widget::default()
        .borders(Borders::TOP)
        .border_style(theme.dim)
        .title(Span::styled(side.title(), theme.dim));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 {
        return;
    }

    let mut rendered: Vec<Line> = Vec::new();
    let mut selected_top = 0usize;
    let mut context: Vec<&String> = Vec::new();
    let mut position = 0usize;
    let mut ranges: Vec<(usize, usize, usize)> = Vec::new();
    for block in resolver.blocks() {
        match block {
            crate::merge::Block::Common(lines) => {
                // Only the two lines touching a conflict are worth showing: the
                // point is orientation, not a second copy of the file.
                context = lines.iter().rev().take(CONTEXT_SHOWN).rev().collect();
                continue;
            }
            crate::merge::Block::Conflict(conflict) => {
                for text in &context {
                    rendered.push(Line::from(Span::styled((*text).clone(), theme.dim)));
                }
                context.clear();
                if position > 0 {
                    rendered.push(Line::from(Span::styled(
                        format!("── block {} ──", position + 1),
                        theme.dim,
                    )));
                }
                if position == resolver.selected {
                    selected_top = rendered.len().saturating_sub(context.len());
                }
                let start_line = rendered.len();
                let chosen = wins(conflict.choice, side);
                // Only the block under the cursor is painted; the rest stay
                // readable but quiet, so a 20-block file is still scannable.
                let in_range = resolver
                    .selected_range()
                    .is_some_and(|(start, end)| position >= start && position <= end);
                let base = if position == resolver.selected || in_range {
                    Style::default().add_modifier(Modifier::BOLD)
                } else {
                    theme.dim
                };
                let style = if chosen {
                    Style::default().fg(theme.added.fg.unwrap_or_default())
                } else {
                    base
                };
                let lines = side.lines(conflict);
                if lines.is_empty() {
                    rendered.push(Line::from(Span::styled(
                        if side_is_missing(conflict, side) {
                            "(no such file on this side)"
                        } else {
                            "(no lines)"
                        },
                        theme.dim,
                    )));
                }
                for (line_index, text) in lines.iter().enumerate() {
                    if resolver.word_emphasis {
                        let (other, ranges) = match side {
                            Side::Ours => {
                                let other = conflict.theirs.get(line_index).map(String::as_str);
                                let regions = other
                                    .map(|other| {
                                        let (ours, _) = crate::diff::word::emphasis(text, other);
                                        ours
                                    })
                                    .unwrap_or_default();
                                (other, regions)
                            }
                            Side::Theirs => {
                                let other = conflict.ours.get(line_index).map(String::as_str);
                                let regions = other
                                    .map(|other| {
                                        let (_, theirs) = crate::diff::word::emphasis(other, text);
                                        theirs
                                    })
                                    .unwrap_or_default();
                                (other, regions)
                            }
                            Side::Base => {
                                let other = conflict.ours.get(line_index).map(String::as_str);
                                let regions = other
                                    .map(|other| {
                                        let (base, _) = crate::diff::word::emphasis(text, other);
                                        base
                                    })
                                    .unwrap_or_default();
                                (other, regions)
                            }
                        };
                        let _ = other;
                        rendered.push(Line::from(emphasized_spans(
                            text,
                            &ranges,
                            style,
                            theme,
                            line_index == 0 && chosen,
                        )));
                    } else {
                        rendered.push(Line::from(Span::styled(text.clone(), style)));
                    }
                }
                ranges.push((position, start_line, rendered.len()));
                position += 1;
            }
        }
    }

    // The common block after the last conflict is its trailing context.
    for text in &context {
        rendered.push(Line::from(Span::styled((*text).clone(), theme.dim)));
    }

    if rendered.is_empty() {
        rendered.push(Line::from(Span::styled("(no conflicts)", theme.dim)));
    }
    // Keep the block under the cursor visible without a scroll field: the
    // resolver has one cursor and the panes are read as one document.
    let height = inner.height as usize;
    let scroll = selected_top.saturating_sub(height.saturating_sub(1) / 2);
    for (index, start, end) in ranges {
        let top = area.y + start.saturating_sub(scroll) as u16;
        let bottom = area.y + end.saturating_sub(scroll) as u16;
        let top = top.max(inner.y);
        let bottom = bottom.min(inner.y + inner.height);
        if bottom > top {
            block_hits.push((
                Rect {
                    x: inner.x,
                    y: top,
                    width: inner.width,
                    height: bottom - top,
                },
                index,
            ));
        }
    }
    let paragraph = Paragraph::new(rendered).scroll((scroll.min(u16::MAX as usize) as u16, 0));
    frame.render_widget(paragraph, inner);
}

/// Split a line into spans, underlining/bolding the word-diff ranges.
fn emphasized_spans(
    text: &str,
    ranges: &[std::ops::Range<usize>],
    base: Style,
    theme: &Theme,
    strong: bool,
) -> Vec<Span<'static>> {
    if ranges.is_empty() {
        return vec![Span::styled(text.to_owned(), base)];
    }
    let mut spans = Vec::new();
    let mut cursor = 0usize;
    for range in ranges {
        if range.start > cursor {
            spans.push(Span::styled(text[cursor..range.start].to_owned(), base));
        }
        let end = range.end.min(text.len());
        if end > range.start {
            let mut style = base.add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
            if strong {
                style = style.fg(theme.modified.fg.unwrap_or_default());
            }
            spans.push(Span::styled(text[range.start..end].to_owned(), style));
        }
        cursor = cursor.max(end);
    }
    if cursor < text.len() {
        spans.push(Span::styled(text[cursor..].to_owned(), base));
    }
    spans
}

/// Did this block resolve to this side? `Both` keeps two columns lit because
/// both sides survive into the result.
fn wins(choice: Choice, side: Side) -> bool {
    match choice {
        Choice::Ours => side.column() == 0,
        Choice::Base => side.column() == 1,
        Choice::Theirs => side.column() == 2,
        Choice::Both => side.column() == 0 || side.column() == 2,
        Choice::Neither | Choice::Unresolved => false,
    }
}

fn side_is_missing(conflict: &Conflict, side: Side) -> bool {
    matches!(side, Side::Base) && !conflict.has_base
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::merge;

    fn conflict(choice: Choice) -> Conflict {
        match &merge::parse("<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> feature\n").blocks[0] {
            crate::merge::Block::Conflict(conflict) => {
                let mut conflict = conflict.clone();
                conflict.choice = choice;
                conflict
            }
            crate::merge::Block::Common(_) => unreachable!("fixture has a conflict"),
        }
    }

    #[test]
    fn only_the_side_that_survives_is_lit() {
        assert!(wins(Choice::Ours, Side::Ours));
        assert!(!wins(Choice::Ours, Side::Theirs));
        assert!(wins(Choice::Base, Side::Base));
        // Both keeps two sides: ours first, then theirs.
        assert!(wins(Choice::Both, Side::Ours));
        assert!(wins(Choice::Both, Side::Theirs));
        assert!(!wins(Choice::Both, Side::Base));
        // A block nobody decided lights nothing, which is what makes the
        // unresolved ones visible at a glance.
        assert!(!wins(Choice::Unresolved, Side::Ours));
        assert!(!wins(Choice::Neither, Side::Theirs));
    }

    #[test]
    fn a_two_way_conflict_has_no_base_side() {
        let conflict = conflict(Choice::Unresolved);
        assert!(side_is_missing(&conflict, Side::Base));
        assert!(!side_is_missing(&conflict, Side::Ours));
        assert!(!side_is_missing(&conflict, Side::Theirs));
    }

    #[test]
    fn each_side_reads_its_own_lines() {
        let conflict = conflict(Choice::Unresolved);
        assert_eq!(Side::Ours.lines(&conflict), ["ours"]);
        assert_eq!(Side::Theirs.lines(&conflict), ["theirs"]);
        assert!(Side::Base.lines(&conflict).is_empty());
    }
}
