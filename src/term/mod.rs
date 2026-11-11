//! Terminal lifecycle: raw mode, alternate screen, and the guarantee that we
//! come back sane.
//!
//! Two independent safety nets, because a TUI that leaves the terminal in raw
//! mode is unusable:
//!
//! 1. [`TerminalGuard`] restores cooked mode and the main screen in `Drop`.
//! 2. A panic hook restores first, then delegates to the previously installed
//!    hook, so a panic message is not printed into a half-scrolled raw screen.
//!
//! This is also why the release profile keeps unwinding: with `panic = "abort"`
//! the `Drop` impl never runs. See `Cargo.toml`.

pub mod input;
pub mod theme;

use std::io::{self, Write};

use crossterm::cursor::{Hide, Show};
use crossterm::event::{
    DisableMouseCapture, EnableMouseCapture, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};

/// Owns the terminal's "application mode" for as long as it is active.
pub struct TerminalGuard {
    active: bool,
    /// The terminal understood the kitty keyboard protocol, so `Ctrl+h` is not
    /// the same byte as `Backspace` and `Ctrl+j` is not `Enter`.
    enhanced: bool,
}

impl TerminalGuard {
    /// Enter raw mode + alternate screen, installing the panic hook first so a
    /// failure between the two still leaves a working terminal.
    pub fn enter() -> io::Result<Self> {
        install_panic_hook();
        enable_raw_mode()?;
        let mut out = io::stdout();
        execute!(out, EnterAlternateScreen, Hide, EnableMouseCapture)?;
        let enhanced = push_enhancement(&mut out);
        Ok(Self {
            active: true,
            enhanced,
        })
    }

    /// Hand the terminal back to a child process (editor, pager, `git diff`).
    ///
    /// Restoring *before* spawning is required: the child assumes cooked mode
    /// and a normal screen. Idempotent.
    pub fn suspend(&mut self) -> io::Result<()> {
        if !self.active {
            return Ok(());
        }
        let mut out = io::stdout();
        pop_enhancement(&mut out, self.enhanced);
        execute!(out, DisableMouseCapture, LeaveAlternateScreen, Show)?;
        disable_raw_mode()?;
        self.active = false;
        Ok(())
    }

    /// Re-enter raw mode + alternate screen after [`Self::suspend`].
    pub fn resume(&mut self) -> io::Result<()> {
        if self.active {
            return Ok(());
        }
        enable_raw_mode()?;
        let mut out = io::stdout();
        execute!(out, EnterAlternateScreen, Hide, EnableMouseCapture)?;
        self.enhanced = push_enhancement(&mut out);
        self.active = true;
        Ok(())
    }

    pub fn is_active(&self) -> bool {
        self.active
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore();
    }
}

/// Best-effort restore. Never panics: it runs from `Drop`, where a panic would
/// abort the process and skip the rest of the unwinding.
fn restore() {
    let mut out = io::stdout();
    let _ = execute!(out, PopKeyboardEnhancementFlags);
    let _ = disable_raw_mode();
    let mut out = io::stdout();
    let _ = execute!(out, DisableMouseCapture, LeaveAlternateScreen, Show);
    let _ = out.flush();
}

/// Ask for the kitty keyboard protocol so that `Ctrl+h`, `Ctrl+j`, `Ctrl+k` and
/// `Ctrl+l` arrive as themselves instead of as `Backspace` and `Enter`. Not
/// every terminal speaks it; when it does not, the keys still work as plain
/// `h`/`j`/`k`/`l` motions, and the app also accepts the bytes those terminals
/// send instead.
fn push_enhancement(out: &mut impl Write) -> bool {
    if !speaks_kitty_keys() {
        return false;
    }
    execute!(
        out,
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    )
    .is_ok()
}

/// crossterm 0.29 has no capability query for this, and pushing the sequence at
/// a terminal that does not understand it would print an escape code into the
/// UI, so the check is by identity: the terminals that implement the protocol
/// all advertise themselves in the environment.
fn speaks_kitty_keys() -> bool {
    const MARKERS: &[&str] = &[
        "KITTY_WINDOW_ID",
        "GHOSTTY_RESOURCES_DIR",
        "WEZTERM_EXECUTABLE",
        "ALACRITTY_WINDOW_ID",
        "ALACRITTY_SOCKET",
    ];
    if MARKERS
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
    {
        return true;
    }
    std::env::var_os("TERM").is_some_and(|term| term.to_string_lossy().contains("kitty"))
        || std::env::var_os("TERM_PROGRAM")
            .is_some_and(|program| program.to_string_lossy().eq_ignore_ascii_case("wezterm"))
}

fn pop_enhancement(out: &mut impl Write, enhanced: bool) {
    if enhanced {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        previous(info);
    }));
}
