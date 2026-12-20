//! Input plumbing: crossterm events in, [`Input`] out.
//!
//! Key handling lives in `app.rs`; this module only normalises the event stream
//! and provides the token parser used by `--frame --keys`.

use std::io;
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent};

#[derive(Debug, Clone)]
pub enum Input {
    Key(KeyEvent),
    Mouse(MouseEvent),
    Resize(u16, u16),
}

/// Wait at most `timeout` for one input event.
///
/// `Ok(None)` means "timeout, nothing happened" — the caller then redraws. Key
/// *release* and *repeat* events are dropped: we act on press only, otherwise
/// terminals with `kitty` keyboard protocol deliver one action twice.
pub fn poll(timeout: Duration) -> io::Result<Option<Input>> {
    if !event::poll(timeout)? {
        return Ok(None);
    }
    match event::read()? {
        Event::Key(key) if key.kind == KeyEventKind::Press => Ok(Some(Input::Key(key))),
        Event::Mouse(mouse) => Ok(Some(Input::Mouse(mouse))),
        Event::Resize(width, height) => Ok(Some(Input::Resize(width, height))),
        _ => Ok(None),
    }
}

/// Parse one `--keys` token into a key press.
///
/// Grammatically: `ctrl-<token>` or `<token>` where `<token>` is a single
/// character or one of the named keys. Returns `None` for anything else, which
/// the caller reports and skips — a typo in a screenshot script should not
/// abort the render.
pub fn key_from_token(token: &str) -> Option<KeyEvent> {
    // Prefixes combine (`ctrl-shift-k`), so they are stripped in a loop rather
    // than matched once.
    let mut modifiers = KeyModifiers::NONE;
    let mut name = token;
    loop {
        if let Some(rest) = name.strip_prefix("ctrl-") {
            modifiers |= KeyModifiers::CONTROL;
            name = rest;
        } else if let Some(rest) = name.strip_prefix("shift-") {
            modifiers |= KeyModifiers::SHIFT;
            name = rest;
        } else if let Some(rest) = name.strip_prefix("alt-") {
            modifiers |= KeyModifiers::ALT;
            name = rest;
        } else {
            break;
        }
    }

    if let Some(number) = name.strip_prefix('f')
        && let Ok(number) = number.parse::<u8>()
        && (1..=12).contains(&number)
    {
        return Some(KeyEvent::new(KeyCode::F(number), modifiers));
    }

    let code = match name {
        "space" => KeyCode::Char(' '),
        "enter" | "return" => KeyCode::Enter,
        "esc" | "escape" => KeyCode::Esc,
        "tab" => KeyCode::Tab,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        // A bare `,` cannot be a token: `--keys` splits on commas.
        "comma" => KeyCode::Char(','),
        "colon" => KeyCode::Char(':'),
        "slash" => KeyCode::Char('/'),
        "question" => KeyCode::Char('?'),
        // `--keys` splits on commas, so the bracket motions need names.
        "bracketleft" => KeyCode::Char('['),
        "bracketright" => KeyCode::Char(']'),
        other => {
            let mut chars = other.chars();
            match (chars.next(), chars.next()) {
                // `shift-j` and `J` are the same key on a terminal, so the
                // modifier is folded into the character. Only when it is set:
                // `ctrl-z` must stay `z`.
                (Some(c), None) if modifiers.contains(KeyModifiers::SHIFT) => {
                    KeyCode::Char(c.to_ascii_uppercase())
                }
                (Some(c), None) => KeyCode::Char(c),
                _ => return None,
            }
        }
    };

    Some(KeyEvent::new(code, modifiers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_single_characters() {
        assert_eq!(
            key_from_token("j").map(|k| k.code),
            Some(KeyCode::Char('j'))
        );
        assert_eq!(
            key_from_token("space").map(|k| k.code),
            Some(KeyCode::Char(' '))
        );
    }

    #[test]
    fn parses_ctrl_prefix() {
        let key = key_from_token("ctrl-c").expect("ctrl-c should parse");
        assert_eq!(key.code, KeyCode::Char('c'));
        assert_eq!(key.modifiers, KeyModifiers::CONTROL);
    }

    #[test]
    fn rejects_unknown_tokens() {
        assert!(key_from_token("").is_none());
        assert!(key_from_token("jj").is_none());
        assert!(key_from_token("nope").is_none());
    }
}
