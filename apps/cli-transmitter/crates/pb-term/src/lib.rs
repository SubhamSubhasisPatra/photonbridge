//! Terminal output for the PhotonBridge terminal transmitter, on nothing but
//! the standard library.
//!
//! * [`size`], [`Terminal`]: terminal size, VT output, alternate screen,
//!   Ctrl-C handling and restoration (`terminal.rs`, OS calls in `sys/`).
//! * [`place`], [`HalfBlockRenderer`], [`decode_for_test`]: a module frame as
//!   half-block characters, two stacked modules per character (`render.rs`).
//! * [`Pacer`]: a drift-free frame clock (`pacer.rs`).
//!
//! `unsafe` is confined to `sys/unix.rs` and `sys/windows.rs`.
#![deny(unsafe_code)]

mod pacer;
mod render;
mod sys;
mod terminal;

pub use pacer::{Clock, Pacer, SystemClock};
pub use render::{decode_for_test, decode_palette_for_test, place, HalfBlockRenderer, Placement};
pub use terminal::{size, TermSize, Terminal, SYNC_BEGIN, SYNC_END};
