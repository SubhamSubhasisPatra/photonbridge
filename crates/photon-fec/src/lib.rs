//! Forward error correction for PhotonBridge.
//!
//! Two codes with two different jobs (see `docs/research.md` for why exactly
//! these two and nothing else):
//!
//! * [`rs`] / [`tile`] – a byte-interleaved Reed-Solomon code over GF(2^8)
//!   that repairs *symbol errors* inside one tile (mis-read cells).
//! * [`fountain`] – RaptorQ (RFC 6330) across tiles, which repairs *erasures*
//!   (tiles that could not be read at all: torn frames, glare, dropped
//!   camera frames) without any feedback channel.
//!
//! [`lt`] contains a reference LT code used only by the benchmark suite to
//! compare reception overhead against RaptorQ.

pub mod fountain;
pub mod gf256;
pub mod lt;
pub mod rs;
pub mod tile;

pub use fountain::{FountainDecoder, FountainEncoder, FountainError};
pub use rs::{ReedSolomon, RsError};
pub use tile::TileFec;
