//! PhotonBridge archive container ("PBAR"), pack side, standard library only.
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
//! | manifest           |  binary manifest, stored as is (header flag bit 0 = 0)
//! | chunk 0 .. n-1     |  solid content stream, cut into chunks; every chunk
//! |                    |  uses the "stored" method (0)
//! | SHA-256 (32)       |  digest of every preceding byte
//! +--------------------+
//! ```
//!
//! This is the same container as `photon_archive` writes, restricted to the
//! forms that need no compressor: the reference packer compresses the manifest
//! with Zstandard (flag bit 0 set) and each chunk only if that helps; this
//! packer clears the flag and stores everything. The reference `unpack` and
//! `read_manifest` accept both forms, and verify the container digest and
//! every file digest either way.

#![forbid(unsafe_code)]

mod manifest;
mod pack;

pub use manifest::{Entry, EntryKind, Manifest};
pub use pack::{pack, pack_memory, scan, PackOptions, PackStats, Packed, ScanSummary};

pub const MAGIC: [u8; 4] = *b"PBAR";
pub const FORMAT_VERSION: u16 = 1;
pub(crate) const HEADER_LEN: usize = 32;
pub(crate) const CHUNK_ENTRY_LEN: usize = 9;
pub(crate) const METHOD_RAW: u8 = 0;

/// Same variants as `photon_archive::ArchiveError`; the ones that only the
/// unpacker or a compressor can raise are kept so that code written against
/// the reference compiles unchanged.
#[derive(Debug)]
pub enum ArchiveError {
    Io { path: String, source: std::io::Error },
    BadMagic,
    Version(u16),
    Malformed(&'static str),
    ContainerDigest,
    FileDigest(String),
    UnsafePath(String),
    Compression(String),
    Empty(String),
    Duplicate(String),
    DestinationNotEmpty(String),
}

impl std::fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ArchiveError::Io { path, source } => write!(f, "i/o error on {path}: {source}"),
            ArchiveError::BadMagic => f.write_str("not a PhotonBridge archive"),
            ArchiveError::Version(v) => write!(f, "unsupported archive version {v}"),
            ArchiveError::Malformed(what) => write!(f, "archive is truncated or malformed: {what}"),
            ArchiveError::ContainerDigest => {
                f.write_str("archive SHA-256 mismatch: the reconstructed object is corrupt")
            }
            ArchiveError::FileDigest(p) => write!(f, "SHA-256 mismatch for file {p}"),
            ArchiveError::UnsafePath(p) => write!(f, "unsafe path in archive: {p}"),
            ArchiveError::Compression(e) => write!(f, "compression error: {e}"),
            ArchiveError::Empty(what) => write!(f, "nothing to send: {what}"),
            ArchiveError::Duplicate(name) => write!(f, "duplicate entry name {name}"),
            ArchiveError::DestinationNotEmpty(p) => {
                write!(f, "destination {p} already exists and is not empty")
            }
        }
    }
}

impl std::error::Error for ArchiveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ArchiveError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

pub(crate) fn io_err(path: &std::path::Path, source: std::io::Error) -> ArchiveError {
    ArchiveError::Io { path: path.display().to_string(), source }
}

/// SHA-256 of a byte slice.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    pb_base::sha256::sha256(data)
}

/// Lower-case hexadecimal rendering of a digest.
pub fn hex(bytes: &[u8]) -> String {
    pb_base::sha256::hex(bytes)
}
