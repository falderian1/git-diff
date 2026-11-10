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
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};

/// Owns the terminal's "application mode" for as long as it is active.
pub struct TerminalGuard {
    active: bool,
}

impl TerminalGuard {
    /// Enter raw mode + alternate screen, installing the panic hook first so a
    /// failure between the two still leaves a working terminal.
    pub fn enter() -> io::Result<Self> {
        install_panic_hook();
        enable_raw_mode()?;
        let mut out = io::stdout();
        execute!(out, EnterAlternateScreen, Hide)?;
        Ok(Self { active: true })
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
        execute!(out, LeaveAlternateScreen, Show)?;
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
        execute!(out, EnterAlternateScreen, Hide)?;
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
    let _ = disable_raw_mode();
    let mut out = io::stdout();
    let _ = execute!(out, LeaveAlternateScreen, Show);
    let _ = out.flush();
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        previous(info);
    }));
}
