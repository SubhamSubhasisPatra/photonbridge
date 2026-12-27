//! PhotonBridge optical modulation engine (transmit side + shared geometry).
//!
//! * [`layout`] – the deterministic frame geometry both ends derive from a
//!   [`FrameDescriptor`](photon_protocol::FrameDescriptor): finder patterns,
//!   service strips, fiducial lattice, tiles, pilot and data cells.
//! * [`encoder`] – renders packets into displayable pixels.
//! * [`image`] – camera/display image views shared with the decoder.
//! * [`profile`] – ready-made parameter sets.
//! * [`OpticalCodec`] – the interchangeable codec interface.

pub mod encoder;
pub mod image;
pub mod layout;
pub mod profile;

pub use encoder::{FrameEncoder, PixelOrder};
pub use image::{ImageFrame, OwnedImage, PixelFormat};
pub use layout::{FrameLayout, LayoutError};
pub use profile::Profile;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum CodecError {
    #[error("layout: {0}")]
    Layout(#[from] LayoutError),
    #[error("payload has {got} bytes, frame capacity is {want}")]
    PayloadSize { got: usize, want: usize },
    #[error("no optical frame found in image")]
    NotFound,
}

/// A rendered frame ready to be shown on a display.
pub struct OpticalFrame {
    pub width: u32,
    pub height: u32,
    /// Tightly packed RGBA8 pixels, row-major.
    pub rgba: Vec<u8>,
}

/// Result of demodulating one captured image.
#[derive(Debug, Default, Clone)]
pub struct DecodedPayload {
    /// Verified tile payloads (`tile index`, bytes). Tiles that failed their
    /// error correction or checksum are simply absent.
    pub tiles: Vec<(u16, Vec<u8>)>,
    /// Number of tiles in the frame layout.
    pub tiles_total: usize,
    /// Channel byte errors repaired by the inner code in the returned tiles.
    pub corrected_bytes: usize,
}

/// Interchangeable optical codec: bytes -> displayable frame -> bytes.
///
/// `encode` takes exactly [`capacity`](OpticalCodec::capacity) bytes (one
/// fixed-size slot per tile) and `decode` returns the slots that survived the
/// optical channel intact. Everything above this interface (fountain coding,
/// sessions, files) is independent of the modulation in use.
pub trait OpticalCodec {
    fn encode(&self, payload: &[u8]) -> Result<OpticalFrame, CodecError>;
    fn decode(&self, frame: &ImageFrame) -> Result<DecodedPayload, CodecError>;
    fn name(&self) -> &'static str;
    /// Payload bytes per frame (`tiles * slot_len`).
    fn capacity(&self) -> usize;
    /// Payload bytes per tile slot.
    fn slot_len(&self) -> usize;
}
