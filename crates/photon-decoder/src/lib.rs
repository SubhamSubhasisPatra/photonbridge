//! PhotonBridge receiver.
//!
//! * [`finder`] – acquisition and tracking of the corner finder patterns,
//! * [`geom`] – homography estimation,
//! * [`sample`] – format-independent access to capture buffers,
//! * [`demod`] – the per-image demodulator ([`Demodulator`]),
//! * [`session`] – fountain reassembly, verification and file extraction
//!   ([`RxSession`]),
//! * [`MatrixCodec`] – the [`OpticalCodec`] implementation tying the frame
//!   encoder and the demodulator together.

pub mod demod;
pub mod finder;
pub mod geom;
pub mod sample;
pub mod session;

pub use demod::{DemodConfig, Demodulator, FrameResult, StageTiming, TilePacket};
pub use session::{FrameReport, RxConfig, RxSession, RxState, RxStatus};

use photon_codec::{
    CodecError, DecodedPayload, FrameEncoder, FrameLayout, ImageFrame, OpticalCodec, OpticalFrame, PixelOrder, Profile,
};
use std::sync::{Arc, Mutex};

/// The PhotonBridge matrix codec for one [`Profile`]: a grid of square cells
/// with a configurable cell size and modulation alphabet.
///
/// All six modulations and every cell size are instances of this one codec;
/// they are interchangeable behind [`OpticalCodec`].
pub struct MatrixCodec {
    profile: Profile,
    encoder: FrameEncoder,
    demod: Mutex<Demodulator>,
}

impl MatrixCodec {
    pub fn new(profile: Profile) -> Result<MatrixCodec, CodecError> {
        let layout = Arc::new(FrameLayout::new(profile.descriptor())?);
        Ok(MatrixCodec {
            profile,
            encoder: FrameEncoder::new(layout, PixelOrder::Rgba),
            demod: Mutex::new(Demodulator::default()),
        })
    }

    pub fn layout(&self) -> &Arc<FrameLayout> {
        self.encoder.layout()
    }
}

impl OpticalCodec for MatrixCodec {
    fn encode(&self, payload: &[u8]) -> Result<OpticalFrame, CodecError> {
        self.encoder.render_frame(payload)
    }

    fn decode(&self, frame: &ImageFrame) -> Result<DecodedPayload, CodecError> {
        let res = self.demod.lock().expect("demodulator poisoned").process(frame);
        if !res.locked {
            return Err(CodecError::NotFound);
        }
        Ok(DecodedPayload {
            tiles: res.packets.into_iter().map(|p| (p.tile, p.slot)).collect(),
            tiles_total: res.tiles_total,
            corrected_bytes: res.corrected_bytes,
        })
    }

    fn name(&self) -> &'static str {
        self.profile.name
    }

    fn capacity(&self) -> usize {
        self.encoder.capacity()
    }

    fn slot_len(&self) -> usize {
        self.layout().slot_len
    }
}

/// Build a codec by profile name (`prototype`, `robust`, `balanced`, `fast`,
/// `dense`, `extreme`).
pub fn codec_by_name(name: &str) -> Option<Box<dyn OpticalCodec + Send + Sync>> {
    let codec = MatrixCodec::new(Profile::by_name(name)?).ok()?;
    Some(Box::new(codec))
}

#[cfg(test)]
mod tests {
    use super::*;
    use photon_codec::PixelFormat;
    use photon_protocol::{seal_packet, PacketHeader, PacketKind, HEADER_LEN};

    fn slots_for(layout: &FrameLayout, seed: u8) -> Vec<u8> {
        let mut slots = vec![0u8; layout.slot_len * layout.tile_count()];
        for (ti, slot) in slots.chunks_exact_mut(layout.slot_len).enumerate() {
            let pkt = &mut slot[..layout.packet_len()];
            let h = PacketHeader {
                kind: PacketKind::TestPattern,
                flags: 0,
                session_id: 7,
                oti: [0; 12],
                payload_id: [0; 4],
                frame_seq: seed as u32,
                tile_index: ti as u16,
            };
            h.write(pkt);
            let n = pkt.len();
            for (i, b) in pkt[HEADER_LEN..n - 4].iter_mut().enumerate() {
                *b = (i as u8).wrapping_mul(31).wrapping_add(seed).wrapping_add(ti as u8);
            }
            seal_packet(pkt);
        }
        slots
    }

    /// With a perfect "camera" (the rendered pixels themselves) every tile of
    /// every profile must come back bit-exact.
    #[test]
    fn every_profile_roundtrips_over_an_ideal_channel() {
        for p in Profile::ALL {
            let codec = MatrixCodec::new(p).unwrap();
            let slots = slots_for(codec.layout(), 3);
            let frame = codec.encode(&slots).unwrap();
            let img = ImageFrame::packed(frame.width, frame.height, PixelFormat::Rgba8, &frame.rgba, frame.width as usize * 4).unwrap();
            let out = codec.decode(&img).unwrap_or_else(|e| panic!("{}: {e}", p.name));
            assert_eq!(out.tiles.len(), out.tiles_total, "{}: {} of {} tiles", p.name, out.tiles.len(), out.tiles_total);
            assert_eq!(out.corrected_bytes, 0, "{}", p.name);
            for (ti, slot) in &out.tiles {
                let want = &slots[*ti as usize * codec.slot_len()..(*ti as usize + 1) * codec.slot_len()];
                assert_eq!(slot, want, "{} tile {ti}", p.name);
            }
        }
    }

    #[test]
    fn upside_down_frames_are_recognised() {
        let codec = MatrixCodec::new(Profile::BALANCED).unwrap();
        let slots = slots_for(codec.layout(), 9);
        let frame = codec.encode(&slots).unwrap();
        let mut flipped = frame.rgba.clone();
        let n = (frame.width * frame.height) as usize;
        for i in 0..n {
            flipped[i * 4..i * 4 + 4].copy_from_slice(&frame.rgba[(n - 1 - i) * 4..(n - i) * 4]);
        }
        let img = ImageFrame::packed(frame.width, frame.height, PixelFormat::Rgba8, &flipped, frame.width as usize * 4).unwrap();
        let out = codec.decode(&img).unwrap();
        assert_eq!(out.tiles.len(), out.tiles_total);
    }

    #[test]
    fn blank_images_do_not_lock() {
        let codec = MatrixCodec::new(Profile::BALANCED).unwrap();
        let data = vec![128u8; 640 * 480];
        let img = ImageFrame::packed(640, 480, PixelFormat::Gray8, &data, 640).unwrap();
        assert!(matches!(codec.decode(&img), Err(CodecError::NotFound)));
        assert!(codec_by_name("nope").is_none());
    }
}
