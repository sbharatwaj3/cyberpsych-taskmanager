//! Terminal setup and restoration. Used instead of `ratatui::init` because its panic hook
//! would tear the screen down when a *background* thread panics under a running UI.

use ratatui::DefaultTerminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::cursor::{Hide, Show};
use ratatui::crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use std::io::{self, IsTerminal, stdout};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// True while the screen is ours. Whoever flips it back restores, so that happens once.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Message of the latest background panic, held back while the screen is ours.
static BACKGROUND_PANIC: Mutex<Option<String>> = Mutex::new(None);

pub fn background_panic() -> Option<String> {
    BACKGROUND_PANIC.lock().ok()?.take()
}

/// Restores the terminal when dropped.
pub struct TerminalGuard {
    pub terminal: DefaultTerminal,
}

impl TerminalGuard {
    /// Leaves the terminal untouched if it is not interactive.
    pub fn enter() -> io::Result<Self> {
        if !io::stdin().is_terminal() || !stdout().is_terminal() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "cyberpsych needs an interactive terminal; run it directly, without pipes or redirection",
            ));
        }
        install_panic_hook();
        ACTIVE.store(true, Ordering::SeqCst);
        let setup = || {
            enable_raw_mode()?;
            execute!(stdout(), EnterAlternateScreen, EnableMouseCapture, Hide)?;
            ratatui::Terminal::new(CrosstermBackend::new(stdout()))
        };
        setup()
            .map(|terminal| Self { terminal })
            .inspect_err(|_| restore())
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore();
    }
}

fn restore() {
    if ACTIVE.swap(false, Ordering::SeqCst) {
        // Best effort: there is nowhere left to report a failure, and each step is independent.
        let _ = disable_raw_mode();
        let _ = execute!(stdout(), DisableMouseCapture, LeaveAlternateScreen, Show);
    }
}

fn install_panic_hook() {
    let ui_thread = std::thread::current().id();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().id() == ui_thread {
            restore();
        }
        // Printing while the UI is up would corrupt the screen.
        if !ACTIVE.load(Ordering::SeqCst) {
            previous(info);
        } else if let Ok(mut message) = BACKGROUND_PANIC.lock() {
            *message = Some(info.to_string());
        }
    }));
}
