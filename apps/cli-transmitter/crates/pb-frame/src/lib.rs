//! Transmit session for the terminal profile.
//!
//! A [`Session`] turns files into an endless sequence of PB/1 frames, each a
//! 320 x 180 grid of modules ([`ModuleFrame`]) with one data cell per module.
//! The frames are the reference implementation's frames for
//! `Profile::custom(3, 3, Modulation::Binary | Rgb8, parity)`, sampled at one
//! value per module: module `(x, y)` is reference pixel `(3x, 3y)`. (The
//! descriptor says 3 px per module, not 2, because only then do the
//! fiducials fall on module boundaries; see `profile.rs`.)
//!
//! * `profile`: the descriptor of the terminal profile
//! * `layout`:  frame geometry (cells, tiles, pilots, fiducials)
//! * `encoder`: static template + per-frame data cells, as palette indices
//! * `session`: archive -> fountain symbols -> tile packets
//!
//! The public types and signatures below are fixed (see DESIGN.md).

mod encoder;
mod layout;
mod profile;
mod session;

use std::path::PathBuf;

/// One optical frame as a grid of modules. `cells[y * width + x]` is an index
/// into `palette` (RGB). The terminal profile is 320 x 180 modules; with the
/// binary modulation the palette is exactly `[[0,0,0],[255,255,255]]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleFrame {
    pub width: usize,
    pub height: usize,
    pub cells: Vec<u8>,
    pub palette: Vec<[u8; 3]>,
}

#[derive(Debug, Clone)]
pub struct Options {
    /// Reed-Solomon parity bytes per 255-byte block (16, 32, 48 or 64).
    pub rs_parity: u8,
    /// Session identifier; `None` picks a random one.
    pub session_id: Option<u32>,
    /// Creation time recorded in the archive; `None` = now.
    pub created_unix: Option<u64>,
    /// Repeat the source symbols in a loop instead of sending repair symbols.
    pub carousel: bool,
    /// 8-colour cells (3 bits) instead of black and white (1 bit).
    pub color: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { rs_parity: 32, session_id: None, created_unix: None, carousel: false, color: false }
    }
}

/// Static facts about a prepared transmission.
#[derive(Debug, Clone)]
pub struct Info {
    pub session_id: u32,
    pub test_pattern: bool,
    pub file_count: usize,
    /// Sum of the original file sizes.
    pub total_bytes: u64,
    /// Size of the archive container that is actually transmitted.
    pub container_bytes: u64,
    /// SHA-256 of the container, lowercase hex.
    pub container_sha256: String,
    pub symbol_size: usize,
    pub tiles_per_frame: usize,
    /// Source symbols of the object (K).
    pub source_symbols: u64,
    /// Frames needed to show every source symbol once.
    pub source_frames: u64,
    /// Payload bytes carried by one frame (tiles_per_frame * symbol_size).
    pub payload_bytes_per_frame: usize,
    pub modules_x: usize,
    pub modules_y: usize,
    pub bits_per_cell: u8,
    pub rs_parity: u8,
}

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Invalid(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Invalid(s) => f.write_str(s),
        }
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

pub struct Session {
    info: Info,
    inner: session::Inner,
}

impl Session {
    fn wrap(built: Result<(session::Inner, Info), Error>) -> Result<Session, Error> {
        built.map(|(inner, info)| Session { info, inner })
    }
    /// Pack files and folders and prepare the stream.
    pub fn from_paths(paths: &[PathBuf], opts: &Options) -> Result<Session, Error> {
        Self::wrap(session::from_paths(paths, opts))
    }
    /// Same, from in-memory files given as (archive path, bytes).
    pub fn from_memory(files: &[(&str, &[u8])], opts: &Options) -> Result<Session, Error> {
        Self::wrap(session::from_memory(files, opts))
    }
    /// Endless channel-measurement pattern, no file.
    pub fn test_pattern(opts: &Options) -> Result<Session, Error> {
        Self::wrap(session::build(opts, session::session_id(opts), None))
    }
    pub fn info(&self) -> &Info {
        &self.info
    }
    /// A frame buffer of the right size and palette for `render`.
    pub fn new_frame(&self) -> ModuleFrame {
        self.inner.new_frame()
    }
    /// Paint data frame `frame_seq` (0, 1, 2, ... without end).
    pub fn render(&self, frame_seq: u32, out: &mut ModuleFrame) {
        self.inner.render(frame_seq, out)
    }
    /// Fraction of the source symbols shown after `frames` frames (0..=1);
    /// keeps growing past 1.0 as repair frames accumulate.
    pub fn stream_fraction(&self, frames: u64) -> f64 {
        if self.info.source_symbols == 0 {
            return 0.0;
        }
        (frames * self.info.tiles_per_frame as u64) as f64 / self.info.source_symbols as f64
    }
}

#[cfg(test)]
mod tests;
