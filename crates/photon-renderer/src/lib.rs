//! PhotonBridge transmitter core.
//!
//! [`TxSession`] turns a set of files into an endless, deterministic sequence
//! of display frames:
//!
//! ```text
//! files -> PBAR archive -> RaptorQ symbol stream -> tile packets -> pixels
//! ```
//!
//! Frame `n` carries stream symbols `n * tiles .. (n + 1) * tiles`. The
//! stream starts with every source symbol exactly once (the code is
//! systematic) and continues with repair symbols for as long as the
//! transmitter runs, so there is nothing to acknowledge and nothing to
//! retransmit: a receiver that has collected any `K` (+ ~2) distinct symbols
//! is done.
//!
//! The same code drives the macOS and the Windows transmitter (through
//! `photon-ffi` and directly, respectively), which is what guarantees that
//! both show bit-identical frames.

use photon_archive::{pack, pack_memory, ArchiveError, PackOptions, PackStats, Packed};
use photon_codec::{CodecError, FrameEncoder, FrameLayout, LayoutError, PixelOrder, Profile};
use photon_fec::{FountainEncoder, FountainError};
use photon_protocol::{seal_packet, splitmix64, test_pattern, FrameDescriptor, PacketHeader, PacketKind, HEADER_LEN};
use rayon::prelude::*;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TxError {
    #[error(transparent)]
    Archive(#[from] ArchiveError),
    #[error(transparent)]
    Layout(#[from] LayoutError),
    #[error(transparent)]
    Fountain(#[from] FountainError),
    #[error(transparent)]
    Codec(#[from] CodecError),
}

/// How symbols are ordered on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StreamMode {
    /// Source symbols once, then RaptorQ repair symbols forever (default).
    #[default]
    Fountain,
    /// Source symbols repeated in a loop, no erasure code. Kept as the
    /// baseline that the benchmarks compare the fountain code against.
    Carousel,
}

#[derive(Debug, Clone)]
pub struct TxOptions {
    pub profile: Profile,
    /// Session identifier; `None` picks a random one.
    pub session_id: Option<u32>,
    pub mode: StreamMode,
    pub order: PixelOrder,
    /// Zstandard level for compressible content.
    pub zstd_level: i32,
}

impl Default for TxOptions {
    fn default() -> Self {
        TxOptions { profile: Profile::BALANCED, session_id: None, mode: StreamMode::Fountain, order: PixelOrder::Bgra, zstd_level: 12 }
    }
}

/// Static facts about a prepared transmission.
#[derive(Debug, Clone)]
pub struct TxInfo {
    pub session_id: u32,
    pub profile_name: &'static str,
    pub descriptor: FrameDescriptor,
    /// Active region size in display pixels.
    pub width: u32,
    pub height: u32,
    pub tiles: usize,
    pub symbol_size: usize,
    /// Source symbols `K` of the object (0 in test-pattern mode).
    pub source_symbols: u64,
    /// Frames needed to show every source symbol once.
    pub frames_per_pass: u64,
    /// Archive size: the bytes that actually cross the optical link.
    pub object_len: u64,
    /// Sum of the original file sizes.
    pub file_bytes: u64,
    pub files: usize,
    /// Fountain payload bytes per frame (after all per-frame overhead).
    pub payload_bytes_per_frame: usize,
    /// Raw optical bits per frame (data cells x bits per cell).
    pub raw_bits_per_frame: usize,
    pub pack_seconds: f64,
    pub fec_setup_seconds: f64,
    pub skipped: Vec<String>,
}

impl TxInfo {
    /// Seconds for one pass over the source symbols at `data_fps` frames/s.
    pub fn pass_seconds(&self, data_fps: f64) -> f64 {
        self.frames_per_pass as f64 / data_fps
    }

    /// Raw optical bit rate at `data_fps`.
    pub fn raw_bps(&self, data_fps: f64) -> f64 {
        self.raw_bits_per_frame as f64 * data_fps
    }

    /// Upper bound on the transport bit rate at `data_fps` (every tile of
    /// every frame received).
    pub fn payload_bps(&self, data_fps: f64) -> f64 {
        self.payload_bytes_per_frame as f64 * 8.0 * data_fps
    }
}

enum Source {
    Object(FountainEncoder),
    TestPattern,
}

pub struct TxSession {
    layout: Arc<FrameLayout>,
    encoder: FrameEncoder,
    source: Source,
    mode: StreamMode,
    info: TxInfo,
}

fn random_session_id() -> u32 {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let mut state = nanos ^ ((std::process::id() as u64) << 32) ^ (&nanos as *const u64 as u64);
    loop {
        let id = splitmix64(&mut state) as u32;
        if id != 0 {
            return id;
        }
    }
}

impl TxSession {
    fn build(opts: &TxOptions, session_id: u32, packed: Option<(Packed, f64)>) -> Result<TxSession, TxError> {
        let desc = opts.profile.descriptor();
        let layout = Arc::new(FrameLayout::new(desc)?);
        let encoder = FrameEncoder::new(layout.clone(), opts.order);
        let tiles = layout.tile_count();
        let mut info = TxInfo {
            session_id,
            profile_name: opts.profile.name,
            descriptor: desc,
            width: layout.width,
            height: layout.height,
            tiles,
            symbol_size: layout.symbol_size,
            source_symbols: 0,
            frames_per_pass: 0,
            object_len: 0,
            file_bytes: 0,
            files: 0,
            payload_bytes_per_frame: layout.payload_bytes_per_frame(),
            raw_bits_per_frame: layout.raw_bits_per_frame(),
            pack_seconds: 0.0,
            fec_setup_seconds: 0.0,
            skipped: Vec::new(),
        };
        let source = match packed {
            None => Source::TestPattern,
            Some((p, pack_seconds)) => {
                let PackStats { files, raw_bytes, archive_bytes, skipped, .. } = p.stats;
                let t0 = Instant::now();
                let enc = FountainEncoder::new(p.bytes, layout.symbol_size)?;
                info.fec_setup_seconds = t0.elapsed().as_secs_f64();
                info.pack_seconds = pack_seconds;
                info.source_symbols = enc.total_source_symbols();
                info.frames_per_pass = info.source_symbols.div_ceil(tiles as u64);
                info.object_len = archive_bytes;
                info.file_bytes = raw_bytes;
                info.files = files;
                info.skipped = skipped;
                Source::Object(enc)
            }
        };
        Ok(TxSession { layout, encoder, source, mode: opts.mode, info })
    }

    fn pack_opts(opts: &TxOptions, session_id: u32) -> PackOptions {
        PackOptions { level: opts.zstd_level, session_id, ..Default::default() }
    }

    /// Pack files and directory trees from disk and prepare them for sending.
    pub fn from_paths(paths: &[PathBuf], opts: &TxOptions) -> Result<TxSession, TxError> {
        let sid = opts.session_id.unwrap_or_else(random_session_id);
        let t0 = Instant::now();
        let packed = pack(paths, &Self::pack_opts(opts, sid))?;
        Self::build(opts, sid, Some((packed, t0.elapsed().as_secs_f64())))
    }

    /// Like [`from_paths`](Self::from_paths) for in-memory files (`path`, `content`).
    pub fn from_memory(files: &[(&str, &[u8])], opts: &TxOptions) -> Result<TxSession, TxError> {
        let sid = opts.session_id.unwrap_or_else(random_session_id);
        let t0 = Instant::now();
        let packed = pack_memory(files, &Self::pack_opts(opts, sid))?;
        Self::build(opts, sid, Some((packed, t0.elapsed().as_secs_f64())))
    }

    /// Channel-measurement session: every tile carries a deterministic
    /// pseudo-random payload the receiver can verify without any file.
    pub fn test_pattern(opts: &TxOptions) -> Result<TxSession, TxError> {
        Self::build(opts, opts.session_id.unwrap_or_else(random_session_id), None)
    }

    pub fn info(&self) -> &TxInfo {
        &self.info
    }

    pub fn layout(&self) -> &Arc<FrameLayout> {
        &self.layout
    }

    pub fn encoder(&self) -> &FrameEncoder {
        &self.encoder
    }

    /// Stream symbols sent after `frames` frames, as a multiple of `K`.
    /// 1.0 means every source symbol has been shown once.
    pub fn stream_fraction(&self, frames: u64) -> f64 {
        if self.info.source_symbols == 0 {
            return 0.0;
        }
        (frames * self.info.tiles as u64) as f64 / self.info.source_symbols as f64
    }

    /// Fill the tile slots of frame `frame_seq` (`tiles * slot_len` bytes).
    pub fn fill_slots(&self, frame_seq: u32, slots: &mut [u8]) {
        let l = &*self.layout;
        assert_eq!(slots.len(), l.slot_len * l.tiles.len());
        let tiles = l.tiles.len() as u64;
        let packet_len = l.packet_len();
        let sid = self.info.session_id;
        slots.par_chunks_exact_mut(l.slot_len).enumerate().for_each(|(ti, slot)| {
            let (pkt, pad) = slot.split_at_mut(packet_len);
            pad.fill(0);
            let payload = &mut pkt[HEADER_LEN..HEADER_LEN + l.symbol_size];
            let (kind, oti, payload_id) = match &self.source {
                Source::TestPattern => {
                    test_pattern(payload, sid, frame_seq, ti as u16);
                    (PacketKind::TestPattern, [0u8; 12], [0u8; 4])
                }
                Source::Object(enc) => {
                    let mut index = frame_seq as u64 * tiles + ti as u64;
                    if self.mode == StreamMode::Carousel {
                        index %= enc.total_source_symbols();
                    }
                    let pid = enc.packet_into(index, payload);
                    (PacketKind::Data, enc.oti(), pid)
                }
            };
            PacketHeader { kind, flags: 0, session_id: sid, oti, payload_id, frame_seq, tile_index: ti as u16 }.write(pkt);
            seal_packet(pkt);
        });
    }

    /// Scratch space sized for this session; reuse it across frames.
    pub fn scratch(&self) -> TxScratch {
        let l = &*self.layout;
        TxScratch { slots: vec![0; l.slot_len * l.tiles.len()], coded: vec![0; l.tile_coded_len * l.tiles.len()] }
    }

    /// Render frame `frame_seq` into `out` (`height` rows of `width * 4`
    /// bytes, `stride` bytes apart). Allocation-free with a reused scratch.
    pub fn render(&self, frame_seq: u32, scratch: &mut TxScratch, out: &mut [u8], stride: usize) {
        self.fill_slots(frame_seq, &mut scratch.slots);
        self.encoder.encode_tiles(&scratch.slots, &mut scratch.coded).expect("scratch matches layout");
        self.encoder.paint(&scratch.coded, out, stride);
    }
}

/// Reusable per-frame buffers of a [`TxSession`].
pub struct TxScratch {
    pub slots: Vec<u8>,
    /// Channel-coded bytes of the most recently rendered frame, tile after
    /// tile (ground truth for bit-error measurements).
    pub coded: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use photon_protocol::open_packet;

    fn opts() -> TxOptions {
        TxOptions { session_id: Some(0xC0FFEE), ..Default::default() }
    }

    #[test]
    fn frames_are_deterministic_and_self_describing() {
        let data: Vec<u8> = (0..300_000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        let tx = TxSession::from_memory(&[("a.bin", &data)], &opts()).unwrap();
        let info = tx.info().clone();
        assert_eq!(info.file_bytes, 300_000);
        assert!(info.frames_per_pass >= 1 && info.source_symbols > 0);
        let l = tx.layout().clone();
        let mut a = vec![0u8; l.slot_len * l.tile_count()];
        let mut b = a.clone();
        tx.fill_slots(5, &mut a);
        tx.fill_slots(5, &mut b);
        assert_eq!(a, b);
        tx.fill_slots(6, &mut b);
        assert_ne!(a, b);
        for (ti, slot) in a.chunks_exact(l.slot_len).enumerate() {
            let (h, payload) = open_packet(&slot[..l.packet_len()]).unwrap();
            assert_eq!((h.session_id, h.frame_seq, h.tile_index as usize), (0xC0FFEE, 5, ti));
            assert_eq!(h.kind, PacketKind::Data);
            assert_eq!(payload.len(), l.symbol_size);
        }
        // rendering twice gives identical pixels
        let mut sc = tx.scratch();
        let n = (l.width * l.height * 4) as usize;
        let (mut p1, mut p2) = (vec![0u8; n], vec![0u8; n]);
        tx.render(2, &mut sc, &mut p1, l.width as usize * 4);
        tx.render(2, &mut sc, &mut p2, l.width as usize * 4);
        assert_eq!(p1, p2);
    }

    #[test]
    fn carousel_repeats_and_fountain_does_not() {
        let data = vec![7u8; 50_000];
        let mut o = opts();
        let l;
        {
            o.mode = StreamMode::Carousel;
            let tx = TxSession::from_memory(&[("a", &data)], &o).unwrap();
            l = tx.layout().clone();
            let period = tx.info().source_symbols;
            let tiles = l.tile_count() as u64;
            // find two frames whose first tile maps to the same source symbol
            let mut a = vec![0u8; l.slot_len * l.tile_count()];
            let mut b = a.clone();
            tx.fill_slots(0, &mut a);
            let again = (0..10_000u64).map(|f| f + 1).find(|f| (f * tiles) % period == 0).unwrap();
            tx.fill_slots(again as u32, &mut b);
            let pa = open_packet(&a[..l.packet_len()]).unwrap();
            let pb = open_packet(&b[..l.packet_len()]).unwrap();
            assert_eq!(pa.0.payload_id, pb.0.payload_id);
            assert_eq!(pa.1, pb.1);
        }
        o.mode = StreamMode::Fountain;
        let tx = TxSession::from_memory(&[("a", &data)], &o).unwrap();
        let mut seen = std::collections::HashSet::new();
        let mut s = vec![0u8; l.slot_len * l.tile_count()];
        for f in 0..20 {
            tx.fill_slots(f, &mut s);
            for slot in s.chunks_exact(l.slot_len) {
                assert!(seen.insert(open_packet(&slot[..l.packet_len()]).unwrap().0.payload_id));
            }
        }
    }

    #[test]
    fn test_pattern_session_needs_no_files() {
        let tx = TxSession::test_pattern(&opts()).unwrap();
        assert_eq!(tx.info().source_symbols, 0);
        let l = tx.layout().clone();
        let mut s = vec![0u8; l.slot_len * l.tile_count()];
        tx.fill_slots(1, &mut s);
        let (h, payload) = open_packet(&s[..l.packet_len()]).unwrap();
        assert_eq!(h.kind, PacketKind::TestPattern);
        let mut want = vec![0u8; payload.len()];
        test_pattern(&mut want, h.session_id, 1, 0);
        assert_eq!(payload, &want[..]);
    }
}
