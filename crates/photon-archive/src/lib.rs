//! PhotonBridge archive container ("PBAR").
//!
//! One transfer session carries exactly one PBAR object. It bundles any
//! number of files, directories and (safe) symlinks together with a binary
//! manifest holding their relative paths, sizes, types, permissions,
//! modification times and SHA-256 digests.
//!
//! ```text
//! +--------------------+ 0
//! | fixed header (32)  |  magic "PBAR", version, flags, session id, lengths
//! | chunk table (9*n)  |  raw length, stored length, method per chunk
//! | manifest           |  zstd-compressed binary manifest
//! | chunk 0 .. n-1     |  solid content stream, cut into chunks; each chunk
//! |                    |  is zstd-compressed only if that actually helps
//! | SHA-256 (32)       |  digest of every preceding byte
//! +--------------------+
//! ```
//!
//! File contents are concatenated in manifest order into one solid stream
//! (so many small source files compress together, like `tar | zstd`), and the
//! stream is cut into fixed-size chunks that are compressed in parallel.
//! Chunks that do not shrink (JPEG, PDF, ZIP, already-compressed data) are
//! stored raw, so no CPU or bytes are wasted on them.
//!
//! Extraction is all-or-nothing: [`unpack`] reports success only if the
//! container digest and every single file digest verify.

mod manifest;
mod pack;
mod unpack;

pub use manifest::{Entry, EntryKind, Manifest};
pub use pack::{pack, pack_memory, scan, PackOptions, PackStats, Packed, ScanSummary};
pub use unpack::{read_manifest, unpack, UnpackReport};

use thiserror::Error;

pub const MAGIC: [u8; 4] = *b"PBAR";
pub const FORMAT_VERSION: u16 = 1;
pub(crate) const HEADER_LEN: usize = 32;
pub(crate) const CHUNK_ENTRY_LEN: usize = 9;
pub(crate) const DIGEST_LEN: usize = 32;
pub(crate) const METHOD_RAW: u8 = 0;
pub(crate) const METHOD_ZSTD: u8 = 1;
/// Largest manifest we are willing to decode.
pub(crate) const MAX_MANIFEST_LEN: usize = 512 << 20;

#[derive(Debug, Error)]
pub enum ArchiveError {
    #[error("i/o error on {path}: {source}")]
    Io { path: String, #[source] source: std::io::Error },
    #[error("not a PhotonBridge archive")]
    BadMagic,
    #[error("unsupported archive version {0}")]
    Version(u16),
    #[error("archive is truncated or malformed: {0}")]
    Malformed(&'static str),
    #[error("archive SHA-256 mismatch: the reconstructed object is corrupt")]
    ContainerDigest,
    #[error("SHA-256 mismatch for file {0}")]
    FileDigest(String),
    #[error("unsafe path in archive: {0}")]
    UnsafePath(String),
    #[error("compression error: {0}")]
    Compression(String),
    #[error("nothing to send: {0}")]
    Empty(String),
    #[error("duplicate entry name {0}")]
    Duplicate(String),
    #[error("destination {0} already exists and is not empty")]
    DestinationNotEmpty(String),
}

pub(crate) fn io_err(path: &std::path::Path, source: std::io::Error) -> ArchiveError {
    ArchiveError::Io { path: path.display().to_string(), source }
}

/// SHA-256 of a byte slice.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().into()
}

/// Lower-case hexadecimal rendering of a digest.
pub fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}
