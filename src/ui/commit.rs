//! The commit composer: one subject, one body, two toggles and a hint line.
//!
//! The app owns a [`Composer`] and decides when it is open; everything here is
//! either a state transition ([`Composer::handle_key`]) or a pure paint
//! ([`draw`]), so the whole screen can be rendered headlessly.
//!
//! Editing is deliberately append-only — a TUI commit message is short and a
//! caret that can be moved into the middle of a line would need a horizontal
//! scroll for the subject, a row/column caret for the body and a full
//! grapheme-aware editor. Appending keeps the caret trivially at the end of the
//! active field, which is exactly what `git commit -m` composition feels like.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::term::theme::Theme;

/// Which field the keystrokes land in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Subject,
    Body,
}

/// What the app should do after a key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    Submit,
    Cancel,
}

/// Prefix of the active row: a marker that survives `Mono` terminals, where a
/// background highlight does not exist.
const ACTIVE_PREFIX: &str = "› ";
/// Prefix of every other row; same width so the text never shifts sideways
/// when the focus moves.
const IDLE_PREFIX: &str = "  ";

const HINTS: &str = "ctrl+enter commit  f5 works too  esc cancel  ctrl+s signoff";
const BUSY: &str = "(a write is running…)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Composer {
    pub subject: String,
    pub body: String,
    pub field: Field,
    pub signoff: bool,
    /// True when the composer is amending HEAD: the message was pre-filled and
    /// the commit will run with `--amend`.
    pub amend: bool,
}

impl Default for Composer {
    /// `#[derive(Default)]` would need [`Field`] to be `Default`, and it is part
    /// of the public API as specified, so the default is spelled out here.
    fn default() -> Self {
        Self::new()
    }
}

impl Composer {
    pub fn new() -> Self {
        Self {
            subject: String::new(),
            body: String::new(),
            field: Field::Subject,
            signoff: false,
            amend: false,
        }
    }

    /// Split a previous message: first line → subject, the rest (leading blank
    /// lines trimmed) → body. Used to pre-fill an amend.
    pub fn from_message(message: &str, amend: bool) -> Self {
        let (subject, body) = match message.split_once('\n') {
            Some((subject, body)) => (subject, body.trim_start_matches(['\n', '\r'])),
            None => (message.trim_end_matches('\r'), ""),
        };
        Self {
            subject: subject.trim_end_matches('\r').to_owned(),
            body: body.trim_end_matches(['\n', '\r']).to_owned(),
            field: Field::Subject,
            signoff: false,
            amend,
        }
    }

    /// The message that will be committed: subject, a blank line, body; trailing
    /// whitespace trimmed. Body empty → subject plus a single newline.
    pub fn message(&self) -> String {
        let subject = self.subject.trim_end();
        let body = self.body.trim_end();
        if body.is_empty() {
            // Git strips nothing here, but a `-m` style message without a body
            // still ends in a newline; keep the shape stable for the caller.
            format!("{subject}\n")
        } else {
            format!("{subject}\n\n{body}")
        }
    }

    /// A commit needs a subject; the app refuses to submit when this is true.
    pub fn is_empty(&self) -> bool {
        self.subject.trim().is_empty()
    }

    /// Apply one key press, returning whether the app should submit or close.
    pub fn handle_key(&mut self, key: KeyEvent) -> Action {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc => Action::Cancel,
            // Inside a modal Esc is the cancel key. Ctrl+C also cancels because
            // it is what the app uses for "quit" everywhere else, and a write
            // that has not been submitted yet cannot be lost.
            KeyCode::Char('c' | 'C') if ctrl => Action::Cancel,
            // Legacy terminals cannot send Ctrl+Enter as a distinct key; F5
            // and Alt+Enter are the fallbacks that always arrive.
            KeyCode::Enter if ctrl || alt => Action::Submit,
            KeyCode::F(5) => Action::Submit,
            KeyCode::Enter => {
                // A subject must stay a single line, so Enter only ever changes
                // fields; the body is where newlines are allowed.
                self.field = match self.field {
                    Field::Subject => Field::Body,
                    Field::Body => {
                        self.body.push('\n');
                        Field::Body
                    }
                };
                Action::None
            }
            KeyCode::Char('s' | 'S') if ctrl => {
                self.signoff = !self.signoff;
                Action::None
            }
            KeyCode::Char('a' | 'A') if ctrl => {
                self.amend = !self.amend;
                Action::None
            }
            KeyCode::Backspace => {
                self.backspace();
                Action::None
            }
            KeyCode::Tab => {
                self.field = Field::Body;
                Action::None
            }
            KeyCode::BackTab => {
                self.field = Field::Subject;
                Action::None
            }
            KeyCode::Up | KeyCode::Down => {
                self.field = match self.field {
                    Field::Subject => Field::Body,
                    Field::Body => Field::Subject,
                };
                Action::None
            }
            // Printable characters only: a control character would arrive as a
            // `Char` on some terminals and must never end up in the message.
            KeyCode::Char(ch) if !ctrl && !ch.is_control() => {
                match self.field {
                    Field::Subject => self.subject.push(ch),
                    Field::Body => self.body.push(ch),
                }
                Action::None
            }
            _ => Action::None,
        }
    }

    fn backspace(&mut self) {
        let target = match self.field {
            Field::Subject => &mut self.subject,
            Field::Body if !self.body.is_empty() => &mut self.body,
            // An empty body delegates the key to the subject and moves the
            // focus with it, so the caret never points at a field that did not
            // just change.
            Field::Body => {
                self.field = Field::Subject;
                &mut self.subject
            }
        };
        target.pop();
    }

    /// The body line the caret sits on (always its last line, since editing is
    /// append-only).
    fn caret_line(&self) -> usize {
        self.body.matches('\n').count()
    }

    /// The last line of the body, i.e. the one the caret is on.
    fn caret_text(&self) -> &str {
        self.body.rsplit('\n').next().unwrap_or_default()
    }
}

/// Draw the composer into `area` (the app gives it almost the whole screen).
pub fn draw(
    frame: &mut Frame,
    composer: &Composer,
    theme: &Theme,
    area: Rect,
    busy: bool,
    summary: &str,
) {
    let mut title = if composer.amend {
        "Amend commit".to_owned()
    } else {
        "Commit".to_owned()
    };
    if !summary.is_empty() {
        title.push_str(&format!(" · {summary}"));
    }
    let block = Block::bordered().title(title).border_style(theme.dim);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width == 0 || inner.height == 0 {
        return;
    }

    draw_subject(frame, composer, theme, inner);

    // subject row, one blank row, then the body, then the footer.
    let footer_y = inner.y + inner.height.saturating_sub(1);
    let body_top = inner.y.saturating_add(2);
    let body_height = footer_y.saturating_sub(body_top);
    let body_area = Rect {
        y: body_top,
        height: body_height,
        ..inner
    };

    let caret_line = composer.caret_line();
    // Keep the caret row on screen: when the body is taller than the pane the
    // text scrolls up by exactly as many rows as the caret overflows.
    let scroll = caret_line.saturating_sub(body_height.saturating_sub(1) as usize);

    if body_height > 0 {
        let lines = body_lines(composer, theme, caret_line);
        // No `Wrap` on purpose: a commit message is displayed the way it will
        // be stored, so a long line is clipped instead of being re-flowed into
        // rows the author never typed.
        frame.render_widget(
            Paragraph::new(lines).scroll((u16::try_from(scroll).unwrap_or(u16::MAX), 0)),
            body_area,
        );
    }

    if inner.height >= 2 {
        let footer = Rect {
            y: footer_y,
            height: 1,
            ..inner
        };
        frame.render_widget(Paragraph::new(footer_line(composer, theme, busy)), footer);
    }

    place_caret(frame, composer, inner, body_top, body_height, scroll);
}

fn draw_subject(frame: &mut Frame, composer: &Composer, theme: &Theme, inner: Rect) {
    let active = composer.field == Field::Subject;
    let prefix = if active { ACTIVE_PREFIX } else { IDLE_PREFIX };
    let prefix_style = if active { theme.selected } else { theme.dim };
    let text_style = if active {
        theme.selected
    } else {
        Style::default()
    };
    let count = composer.subject.chars().count();
    let counter = format!("{count}/72");
    let counter_style = if count > 72 { theme.deleted } else { theme.dim };
    let width = inner.width as usize;
    let subject_room = width.saturating_sub(prefix.width() + counter.width() + 1);
    let subject = fit_width(&composer.subject, subject_room);
    let used = prefix.width() + subject.width();
    let gap = width.saturating_sub(used + counter.width());
    let mut spans = vec![
        Span::styled(prefix, prefix_style),
        Span::styled(subject, text_style),
    ];
    if gap > 0 {
        spans.push(Span::raw(" ".repeat(gap)));
    }
    spans.push(Span::styled(counter, counter_style));

    frame.render_widget(
        Paragraph::new(Line::from(spans)),
        Rect { height: 1, ..inner },
    );
}

/// Trim `text` to `width` columns, marking the cut with an ellipsis.
fn fit_width(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = ch.width().unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        used += w;
        out.push(ch);
    }
    if used < width {
        out.push('…');
    }
    out
}

fn body_lines(composer: &Composer, theme: &Theme, caret_line: usize) -> Vec<Line<'static>> {
    let active = composer.field == Field::Body;
    composer
        .body
        .split('\n')
        .enumerate()
        .map(|(index, text)| {
            // Only the caret row gets the marker, so the active field is visible
            // without painting a background over the whole pane.
            let marked = active && index == caret_line;
            let prefix = if marked { ACTIVE_PREFIX } else { IDLE_PREFIX };
            let style = if marked {
                theme.selected
            } else {
                Style::default()
            };
            Line::from(vec![
                Span::styled(prefix, if marked { theme.selected } else { theme.dim }),
                Span::styled(text.to_owned(), style),
            ])
        })
        .collect()
}

fn footer_line(composer: &Composer, theme: &Theme, busy: bool) -> Line<'static> {
    let signoff = if composer.signoff { "on" } else { "off" };
    let amend = if composer.amend { "yes" } else { "no" };
    // One column of padding so the footer does not touch the border.
    let mut spans = vec![
        Span::styled(" ", theme.dim),
        Span::styled(format!("signoff: {signoff}"), theme.dim),
        Span::styled("  ", theme.dim),
        Span::styled(format!("amend: {amend}"), theme.dim),
        Span::styled("  ", theme.dim),
    ];
    if busy {
        // Same style the screen footer gives a notice, so "something is
        // running" reads as a status rather than as another hint.
        spans.push(Span::styled(BUSY, theme.modified));
    } else {
        spans.push(Span::styled(HINTS, theme.dim));
    }
    Line::from(spans)
}

fn place_caret(
    frame: &mut Frame,
    composer: &Composer,
    inner: Rect,
    body_top: u16,
    body_height: u16,
    scroll: usize,
) {
    // Text starts after the two-column marker, so the caret does too. The
    // width (not the byte length) matters: the marker is a multi-byte glyph.
    let base_x = inner.x.saturating_add(ACTIVE_PREFIX.width() as u16);
    let (x, y) = match composer.field {
        Field::Subject => (
            base_x.saturating_add(composer.subject.width() as u16),
            inner.y,
        ),
        Field::Body => {
            if body_height == 0 {
                // No room to show the caret row; leaving it hidden beats
                // clamping it onto the footer.
                return;
            }
            let row = composer.caret_line().saturating_sub(scroll);
            (
                base_x.saturating_add(composer.caret_text().width() as u16),
                body_top.saturating_add(u16::try_from(row).unwrap_or(u16::MAX)),
            )
        }
    };

    // A subject longer than the pane is clipped, so pin the caret to the last
    // column rather than letting it run outside the block.
    let x = x.min(inner.right().saturating_sub(1));
    let y = y.min(inner.y + inner.height.saturating_sub(1));
    frame.set_cursor_position(Position { x, y });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::theme::ColorDepth;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    fn typed(composer: &mut Composer, text: &str) {
        for ch in text.chars() {
            composer.handle_key(key(KeyCode::Char(ch), KeyModifiers::NONE));
        }
    }

    #[test]
    fn from_message_splits_a_subject_and_body() {
        let composer = Composer::from_message("fix the parser\n\nsecond line\nthird", true);
        assert_eq!(composer.subject, "fix the parser");
        assert_eq!(composer.body, "second line\nthird");
        assert!(composer.amend);
        assert_eq!(composer.field, Field::Subject);
    }

    #[test]
    fn from_message_without_a_body_keeps_the_subject_whole() {
        let composer = Composer::from_message("only a subject", false);
        assert_eq!(composer.subject, "only a subject");
        assert!(composer.body.is_empty());
        assert!(!composer.amend);
    }

    #[test]
    fn message_puts_exactly_one_blank_line_between_subject_and_body() {
        let composer = Composer {
            subject: "subject".to_owned(),
            body: "line one\nline two".to_owned(),
            ..Composer::new()
        };
        assert_eq!(composer.message(), "subject\n\nline one\nline two");
        assert_eq!(Composer::from_message(&composer.message(), false), composer);
    }

    #[test]
    fn message_without_a_body_ends_after_the_subject() {
        let composer = Composer {
            subject: "subject".to_owned(),
            ..Composer::new()
        };
        assert_eq!(composer.message(), "subject\n");
    }

    #[test]
    fn typing_goes_to_the_active_field() {
        let mut composer = Composer::new();
        typed(&mut composer, "sub");
        assert_eq!(composer.subject, "sub");
        assert!(composer.body.is_empty());

        composer.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(composer.field, Field::Body);
        typed(&mut composer, "body");
        assert_eq!(composer.body, "body");
        assert_eq!(composer.subject, "sub");
    }

    #[test]
    fn enter_never_inserts_a_newline_into_the_subject() {
        let mut composer = Composer::new();
        typed(&mut composer, "subject");
        composer.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(composer.subject, "subject");
        assert_eq!(composer.field, Field::Body);

        // Back to the subject, then Enter again: still no newline.
        composer.handle_key(key(KeyCode::BackTab, KeyModifiers::NONE));
        assert_eq!(composer.field, Field::Subject);
        composer.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
        assert!(!composer.subject.contains('\n'));
        assert!(!composer.body.contains('\n'));
    }

    #[test]
    fn enter_in_the_body_inserts_a_newline() {
        let mut composer = Composer {
            body: "one".to_owned(),
            field: Field::Body,
            ..Composer::new()
        };
        composer.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
        typed(&mut composer, "two");
        assert_eq!(composer.body, "one\ntwo");
    }

    #[test]
    fn backspace_walks_back_from_an_empty_body_to_the_subject() {
        let mut composer = Composer {
            subject: "ab".to_owned(),
            field: Field::Body,
            ..Composer::new()
        };
        composer.handle_key(key(KeyCode::Backspace, KeyModifiers::NONE));
        assert_eq!(composer.field, Field::Subject);
        assert_eq!(composer.subject, "a");
        composer.handle_key(key(KeyCode::Backspace, KeyModifiers::NONE));
        assert_eq!(composer.subject, "");
        // Nothing left: further presses are harmless.
        composer.handle_key(key(KeyCode::Backspace, KeyModifiers::NONE));
        assert!(composer.subject.is_empty());
    }

    #[test]
    fn tab_and_arrows_switch_fields() {
        let mut composer = Composer::new();
        composer.handle_key(key(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(composer.field, Field::Body);
        composer.handle_key(key(KeyCode::BackTab, KeyModifiers::NONE));
        assert_eq!(composer.field, Field::Subject);
        composer.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(composer.field, Field::Body);
        composer.handle_key(key(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(composer.field, Field::Subject);
    }

    #[test]
    fn esc_and_ctrl_c_cancel() {
        let mut composer = Composer::new();
        assert_eq!(
            composer.handle_key(key(KeyCode::Esc, KeyModifiers::NONE)),
            Action::Cancel
        );
        assert_eq!(
            composer.handle_key(key(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Action::Cancel
        );
        // Plain `c` is just a letter.
        assert_eq!(
            composer.handle_key(key(KeyCode::Char('c'), KeyModifiers::NONE)),
            Action::None
        );
        assert_eq!(composer.subject, "c");
    }

    #[test]
    fn ctrl_enter_submits() {
        let mut composer = Composer::new();
        assert_eq!(
            composer.handle_key(key(KeyCode::Enter, KeyModifiers::CONTROL)),
            Action::Submit
        );
    }

    #[test]
    fn ctrl_s_toggles_signoff_without_typing() {
        let mut composer = Composer::new();
        composer.handle_key(key(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert!(composer.signoff);
        assert!(composer.subject.is_empty());
        composer.handle_key(key(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert!(!composer.signoff);
    }

    #[test]
    fn ctrl_a_toggles_amend() {
        let mut composer = Composer::new();
        composer.handle_key(key(KeyCode::Char('a'), KeyModifiers::CONTROL));
        assert!(composer.amend);
        assert!(composer.subject.is_empty());
    }

    #[test]
    fn is_empty_ignores_whitespace() {
        let mut composer = Composer::new();
        assert!(composer.is_empty());
        typed(&mut composer, "   ");
        assert!(composer.is_empty());
        typed(&mut composer, "x");
        assert!(!composer.is_empty());
    }

    #[test]
    fn draw_titles_and_footer_follow_the_state() {
        let theme = Theme::new(ColorDepth::Mono);
        let mut composer = Composer {
            subject: "subject".to_owned(),
            body: "body line".to_owned(),
            ..Composer::new()
        };
        composer.signoff = true;

        let mut terminal = Terminal::new(TestBackend::new(60, 8)).expect("test terminal");
        terminal
            .draw(|frame| draw(frame, &composer, &theme, frame.area(), false, ""))
            .expect("draw");
        let text = buffer_text(terminal.backend().buffer());
        assert!(text.contains("Commit"), "{text}");
        assert!(!text.contains("Amend commit"), "{text}");
        assert!(text.contains("signoff: on"), "{text}");
        assert!(text.contains("amend: no"), "{text}");
        assert!(text.contains("ctrl+enter commit"), "{text}");
        assert!(text.contains("subject"), "{text}");
        assert!(text.contains("body line"), "{text}");

        composer.amend = true;
        terminal
            .draw(|frame| draw(frame, &composer, &theme, frame.area(), true, ""))
            .expect("draw");
        let text = buffer_text(terminal.backend().buffer());
        assert!(text.contains("Amend commit"), "{text}");
        assert!(text.contains(BUSY), "{text}");
        assert!(!text.contains("ctrl+enter commit"), "{text}");
    }

    #[test]
    fn caret_sits_after_the_last_typed_character() {
        let theme = Theme::new(ColorDepth::Mono);
        let mut terminal = Terminal::new(TestBackend::new(40, 8)).expect("test terminal");

        // Border at x=0, then the two-column marker, then three characters.
        let mut composer = Composer::new();
        typed(&mut composer, "abc");
        terminal
            .draw(|frame| draw(frame, &composer, &theme, frame.area(), false, ""))
            .expect("draw");
        assert_eq!(
            terminal.backend().cursor_position(),
            Position { x: 6, y: 1 }
        );

        // Body: inner top is row 1, the body starts two rows below it, and the
        // caret is on the body's second line.
        let mut composer = Composer {
            body: "one\ntwo".to_owned(),
            field: Field::Body,
            ..Composer::new()
        };
        terminal
            .draw(|frame| draw(frame, &composer, &theme, frame.area(), false, ""))
            .expect("draw");
        assert_eq!(
            terminal.backend().cursor_position(),
            Position { x: 6, y: 4 }
        );

        // Wide glyphs occupy two columns, so the caret lands after them.
        composer.field = Field::Subject;
        composer.subject = "日".to_owned();
        terminal
            .draw(|frame| draw(frame, &composer, &theme, frame.area(), false, ""))
            .expect("draw");
        assert_eq!(
            terminal.backend().cursor_position(),
            Position { x: 5, y: 1 }
        );
    }

    #[test]
    fn draw_keeps_the_caret_line_visible() {
        let theme = Theme::new(ColorDepth::Mono);
        let body = (0..30)
            .map(|index| format!("line {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let composer = Composer {
            subject: "subject".to_owned(),
            body,
            field: Field::Body,
            ..Composer::new()
        };

        // Height 8 → 5 body rows inside the block (4 after the footer row is
        // taken): the last line must be on screen, the first one must not.
        let mut terminal = Terminal::new(TestBackend::new(24, 8)).expect("test terminal");
        terminal
            .draw(|frame| draw(frame, &composer, &theme, frame.area(), false, ""))
            .expect("draw");
        let text = buffer_text(terminal.backend().buffer());
        assert!(text.contains("line 29"), "{text}");
        assert!(!text.contains("line 0\n"), "{text}");
    }

    fn buffer_text(buffer: &ratatui::buffer::Buffer) -> String {
        let area = buffer.area;
        let mut text = String::new();
        for y in 0..area.height {
            for x in 0..area.width {
                if let Some(cell) = buffer.cell((x, y)) {
                    text.push_str(cell.symbol());
                }
            }
            text.push('\n');
        }
        text
    }
}
