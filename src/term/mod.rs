//! Terminal lifecycle: raw mode, alternate screen, and the guarantee that we
//! come back sane.
//!
//! Two independent safety nets, because a TUI that leaves the terminal in raw
//! mode is unusable:
//!
//! 1. [`TerminalGuard`] restores cooked mode and the main screen in `Drop`.
//! 2. A panic hook restores first, then delegates to the previously installed
//!    hook, so a panic message is not printed into a half-scrolled raw screen.
//! 3. SIGTERM/SIGHUP/SIGINT/SIGQUIT handlers restore the terminal with raw
//!    `write`/`tcsetattr`/`_exit` calls (async-signal-safe) before terminating,
//!    so killing the process from outside never leaves the shell in raw mode.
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
    /// Enter raw mode + alternate screen, installing the panic and signal
    /// handlers first so a failure between the steps still leaves a working
    /// terminal.
    pub fn enter() -> io::Result<Self> {
        install_panic_hook();
        install_signal_handlers();
        save_termios();
        enable_raw_mode()?;
        // Armed before the fallible screen setup: a signal here restores the
        // saved termios, and a setup error drops the guard which restores too.
        ACTIVE.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut guard = Self {
            active: true,
            enhanced: false,
        };
        let mut out = io::stdout();
        if let Err(err) = execute!(out, EnterAlternateScreen, Hide, EnableMouseCapture) {
            drop(guard);
            return Err(err);
        }
        guard.enhanced = push_enhancement(&mut out);
        Ok(guard)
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
        self.enhanced = false;
        execute!(out, DisableMouseCapture, LeaveAlternateScreen, Show)?;
        disable_raw_mode()?;
        ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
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
        ACTIVE.store(true, std::sync::atomic::Ordering::SeqCst);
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
    ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
    let mut out = io::stdout();
    if ENHANCED.swap(false, std::sync::atomic::Ordering::SeqCst) {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = disable_raw_mode();
    let mut out = io::stdout();
    let _ = execute!(out, DisableMouseCapture, LeaveAlternateScreen, Show);
    let _ = out.flush();
}

/// Whether the terminal is currently in the app's raw/alternate-screen mode.
static ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The terminal settings from before raw mode, for the signal handler.
static ORIGINAL_TERMIOS: std::sync::atomic::AtomicPtr<libc::termios> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
static SIGNALS_INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn save_termios() {
    if !ORIGINAL_TERMIOS
        .load(std::sync::atomic::Ordering::SeqCst)
        .is_null()
    {
        return;
    }
    let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
    let ok = unsafe { libc::tcgetattr(libc::STDIN_FILENO, termios.as_mut_ptr()) } == 0
        || unsafe { libc::tcgetattr(libc::STDOUT_FILENO, termios.as_mut_ptr()) } == 0;
    if ok {
        let termios = unsafe { termios.assume_init() };
        let ptr = Box::into_raw(Box::new(termios));
        ORIGINAL_TERMIOS.store(ptr, std::sync::atomic::Ordering::SeqCst);
    }
}

extern "C" fn handle_signal(signal: libc::c_int) {
    // Only async-signal-safe calls: raw write, tcsetattr and _exit.
    if ACTIVE.swap(false, std::sync::atomic::Ordering::SeqCst) {
        let ptr = ORIGINAL_TERMIOS.load(std::sync::atomic::Ordering::SeqCst);
        if !ptr.is_null() {
            unsafe {
                let termios = &*ptr;
                if libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, termios) != 0 {
                    let _ = libc::tcsetattr(libc::STDOUT_FILENO, libc::TCSANOW, termios);
                }
            }
        }
        if ENHANCED.swap(false, std::sync::atomic::Ordering::SeqCst) {
            write_stdout(b"\x1b[<1u");
        }
        // Disable mouse reporting, leave the alternate screen, show the cursor.
        write_stdout(
            b"\x1b[?1006l\x1b[?1015l\x1b[?1003l\x1b[?1002l\x1b[?1000l\x1b[?1049l\x1b[?25h",
        );
    }
    unsafe { libc::_exit(128 + signal) };
}

fn write_stdout(bytes: &[u8]) {
    unsafe {
        let _ = libc::write(libc::STDOUT_FILENO, bytes.as_ptr().cast(), bytes.len());
    }
}

fn install_signal_handlers() {
    if SIGNALS_INSTALLED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = handle_signal as *const () as usize;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        for signal in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT, libc::SIGQUIT] {
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

/// Whether the kitty keyboard protocol was pushed and still needs popping.
static ENHANCED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Ask for the kitty keyboard protocol so that `Ctrl+h`, `Ctrl+j`, `Ctrl+k` and
/// `Ctrl+l` arrive as themselves instead of as `Backspace` and `Enter`. Not
/// every terminal speaks it; when it does not, the keys still work as plain
/// `h`/`j`/`k`/`l` motions, and the app also accepts the bytes those terminals
/// send instead.
fn push_enhancement(out: &mut impl Write) -> bool {
    if !speaks_kitty_keys() {
        return false;
    }
    let ok = execute!(
        out,
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    )
    .is_ok();
    if ok {
        ENHANCED.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    ok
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
        ENHANCED.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        previous(info);
    }));
}
