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
use crate::merge::{Choice, Conflict};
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

pub fn draw(frame: &mut Frame, resolver: &Resolver, theme: &Theme, area: Rect) {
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
    let mut column = 0;
    for (index, side) in sides.iter().enumerate() {
        if index > 0 {
            divider(frame, columns[column], theme);
            column += 1;
        }
        draw_side(frame, columns[column], *side, resolver, theme);
        column += 1;
    }

    let keys = if resolver.unresolved() == 0 {
        "j/k block  o ours  t theirs  b both  x neither  r base  u undo  s save  m save+stage  c continue  q quit"
    } else {
        "j/k block  o ours  t theirs  b both  x neither  r base  u undo  s save  m save+stage  a abort  q quit"
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(keys, theme.dim))),
        Rect {
            y: inner.y + footer,
            height: 1,
            ..inner
        },
    );
}

fn draw_side(frame: &mut Frame, area: Rect, side: Side, resolver: &Resolver, theme: &Theme) {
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
                let chosen = wins(conflict.choice, side);
                // Only the block under the cursor is painted; the rest stay
                // readable but quiet, so a 20-block file is still scannable.
                let base = if position == resolver.selected {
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
                for text in lines {
                    rendered.push(Line::from(Span::styled(text.clone(), style)));
                }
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
    let paragraph = Paragraph::new(rendered).scroll((scroll.min(u16::MAX as usize) as u16, 0));
    frame.render_widget(paragraph, inner);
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
