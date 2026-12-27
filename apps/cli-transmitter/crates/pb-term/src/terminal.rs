//! Terminal size and the RAII [`Terminal`] guard.

use std::cell::Cell;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Once;

use crate::sys;

/// Begin / end of a synchronised update (DEC private mode 2026): the terminal
/// shows the frame in one step. Terminals that do not know the mode ignore it.
pub const SYNC_BEGIN: &[u8] = b"\x1b[?2026h";
pub const SYNC_END: &[u8] = b"\x1b[?2026l";

/// Alternate screen, save title, hide cursor, no line wrap, white on black, clear, home.
const ENTER: &[u8] = b"\x1b[?1049h\x1b[22;0t\x1b[?25l\x1b[?7l\x1b[0;97;40m\x1b[2J\x1b[H";
/// End any open update, default colours, wrap on, show cursor, restore title, main screen.
const LEAVE: &[u8] = b"\x1b[?2026l\x1b[0m\x1b[?7h\x1b[?25h\x1b[23;0t\x1b[?1049l";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TermSize {
    pub cols: u16,
    pub rows: u16,
}

/// Size of the terminal window in characters; `None` when stdout is not a terminal.
pub fn size() -> Option<TermSize> {
    sys::window_size().map(|(cols, rows)| TermSize { cols, rows })
}

/// True between `Terminal::enter` and the restoration.
static ACTIVE: AtomicBool = AtomicBool::new(false);
static PANIC_HOOK: Once = Once::new();

fn restore() {
    if ACTIVE.swap(false, Ordering::SeqCst) {
        let _ = sys::write_stdout(LEAVE);
        sys::leave();
    }
}

/// The terminal in "picture" mode. Dropping it (or a panic) restores the
/// terminal: cursor, line wrap, colours, main screen, console mode.
pub struct Terminal {
    scratch: Vec<u8>,
    title: String,
    quit_key: Cell<bool>,
}

impl Terminal {
    pub fn enter() -> io::Result<Terminal> {
        if ACTIVE.swap(true, Ordering::SeqCst) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "the terminal is already in picture mode"));
        }
        // The release profile aborts on panic, so Drop alone is not enough.
        PANIC_HOOK.call_once(|| {
            let previous = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                restore();
                previous(info);
            }));
        });
        if let Err(e) = sys::enter() {
            ACTIVE.store(false, Ordering::SeqCst);
            sys::leave();
            return Err(e);
        }
        if let Err(e) = sys::write_stdout(ENTER) {
            restore();
            return Err(e);
        }
        Ok(Terminal { scratch: Vec::new(), title: String::new(), quit_key: Cell::new(false) })
    }

    /// Ctrl-C (or a termination signal) arrived, or `q` / Esc was typed.
    /// Sticky: once true it stays true.
    pub fn interrupted(&self) -> bool {
        if !self.quit_key.get() && (sys::interrupted() || sys::poll_quit_key()) {
            self.quit_key.set(true);
        }
        self.quit_key.get()
    }

    /// Window title (OSC 0). Status goes here, never into the picture.
    pub fn set_title(&mut self, text: &str) {
        if text == self.title {
            return;
        }
        self.title.clear();
        self.title.extend(text.chars().filter(|c| !c.is_control()).take(200));
        self.scratch.clear();
        self.scratch.extend_from_slice(b"\x1b]0;");
        self.scratch.extend_from_slice(self.title.as_bytes());
        self.scratch.push(0x07);
        let _ = sys::write_stdout(&self.scratch);
    }

    /// Show one frame: a single write, wrapped in a synchronised update.
    pub fn present(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.scratch.clear();
        self.scratch.reserve(bytes.len() + SYNC_BEGIN.len() + SYNC_END.len());
        self.scratch.extend_from_slice(SYNC_BEGIN);
        self.scratch.extend_from_slice(bytes);
        self.scratch.extend_from_slice(SYNC_END);
        sys::write_stdout(&self.scratch)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        restore();
    }
}
