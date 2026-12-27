//! Building blocks of the terminal transmitter, written against the Rust
//! standard library only.
//!
//! | Module | Mirrors |
//! |---|---|
//! | [`sha256`] | the `sha2` crate (FIPS 180-4 SHA-256) |
//! | [`crc32`] | `crc32fast::hash` (IEEE 802.3 CRC-32) |
//! | [`gf256`], [`rs`], [`tile`] | `photon_fec::{gf256, rs, tile}` |
//! | [`protocol`] | `photon_protocol` (PB/1 wire structures) |
//!
//! Every item keeps the public name and signature of the reference item it
//! mirrors; `tests/cli-compat/base` at the repository root compares the two
//! byte for byte.

#![forbid(unsafe_code)]

pub mod crc32;
pub mod gf256;
pub mod protocol;
pub mod rs;
pub mod sha256;
pub mod tile;

pub use rs::{ReedSolomon, RsError};
pub use tile::TileFec;
