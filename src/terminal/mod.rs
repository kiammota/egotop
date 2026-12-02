pub mod diagnostics;
pub mod input;
pub mod renderer;

pub use diagnostics::{CheckSeverity, ColorCapability, DiagnosticFinding, TerminalDiagnostics};

use crossterm::{
    cursor,
    event::{
        DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute,
    style::ResetColor,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend};
use std::io::{self, Stdout};
use std::sync::atomic::{AtomicBool, Ordering};

static TERMINAL_ACTIVE: AtomicBool = AtomicBool::new(false);
static KITTY_KEYBOARD_ACTIVE: AtomicBool = AtomicBool::new(false);
static TERMINATION_REQUESTED: AtomicBool = AtomicBool::new(false);
#[cfg(unix)]
static SIGNAL_HANDLERS_INSTALLED: AtomicBool = AtomicBool::new(false);

pub struct TerminalGuard {
    pub terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl TerminalGuard {
    pub fn enter() -> io::Result<Self> {
        install_panic_hook();
        TERMINATION_REQUESTED.store(false, Ordering::SeqCst);
        install_termination_handlers();
        enable_raw_mode()?;
        // Mark the terminal active immediately so every partial setup failure can
        // restore raw mode, the cursor, mouse capture, and the alternate screen.
        TERMINAL_ACTIVE.store(true, Ordering::SeqCst);

        let mut stdout = io::stdout();
        if let Err(error) = execute!(
            stdout,
            EnterAlternateScreen,
            EnableMouseCapture,
            EnableBracketedPaste,
            cursor::Hide
        ) {
            let _ = restore_terminal();
            return Err(error);
        }

        if crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false) {
            if execute!(
                stdout,
                PushKeyboardEnhancementFlags(
                    KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                        | KeyboardEnhancementFlags::REPORT_EVENT_TYPES
                )
            )
            .is_ok()
            {
                KITTY_KEYBOARD_ACTIVE.store(true, Ordering::SeqCst);
            }
        }

        let backend = CrosstermBackend::new(stdout);
        let mut terminal = match Terminal::new(backend) {
            Ok(terminal) => terminal,
            Err(error) => {
                let _ = restore_terminal();
                return Err(error);
            }
        };
        if let Err(error) = terminal.clear() {
            let _ = restore_terminal();
            return Err(error);
        }
        Ok(Self { terminal })
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = restore_terminal();
    }
}

/// Returns true after the process receives a graceful termination signal. The app
/// checks this in its main loop so `Drop` can restore raw mode and the alternate screen.
pub fn termination_requested() -> bool {
    TERMINATION_REQUESTED.load(Ordering::Relaxed)
}

#[cfg(unix)]
extern "C" fn request_termination(_: libc::c_int) {
    // AtomicBool::store is lock-free on supported Unix targets and performs no I/O.
    TERMINATION_REQUESTED.store(true, Ordering::Relaxed);
}

fn install_termination_handlers() {
    #[cfg(unix)]
    if !SIGNAL_HANDLERS_INSTALLED.swap(true, Ordering::SeqCst) {
        // A terminal emulator typically sends SIGHUP when its window closes. Catch
        // it (and SIGTERM) so the event loop can leave the TUI and run TerminalGuard::drop.
        unsafe {
            libc::signal(
                libc::SIGHUP,
                request_termination as *const () as libc::sighandler_t,
            );
            libc::signal(
                libc::SIGTERM,
                request_termination as *const () as libc::sighandler_t,
            );
            libc::signal(
                libc::SIGINT,
                request_termination as *const () as libc::sighandler_t,
            );
        }
    }
}

pub fn restore_terminal() -> io::Result<()> {
    if TERMINAL_ACTIVE.swap(false, Ordering::SeqCst) {
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        if KITTY_KEYBOARD_ACTIVE.swap(false, Ordering::SeqCst) {
            let _ = execute!(stdout, PopKeyboardEnhancementFlags);
        }
        let _ = execute!(
            stdout,
            DisableBracketedPaste,
            DisableMouseCapture,
            ResetColor,
            cursor::Show,
            LeaveAlternateScreen
        );
    }
    Ok(())
}

fn install_panic_hook() {
    static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
    if HOOK_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = restore_terminal();
        default_hook(info);
    }));
}
