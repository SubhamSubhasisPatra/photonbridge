//! Operating-system layer. Both back ends export the same functions:
//!
//! ```text
//! window_size() -> Option<(cols, rows)>   None when stdout is not a terminal
//! write_stdout(&[u8]) -> io::Result<()>   unbuffered, whole buffer
//! enter() -> io::Result<()>               VT/UTF-8 output, signal handlers, key reading
//! leave()                                 undo `enter` (idempotent)
//! interrupted() -> bool                   Ctrl-C / termination was requested
//! poll_quit_key() -> bool                 `q` or Esc was typed (never blocks)
//! timer_begin() / timer_end()             1 ms sleep granularity (Windows)
//! ```

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(not(any(unix, windows)))]
compile_error!("pb-term supports Unix-like systems and Windows only");
