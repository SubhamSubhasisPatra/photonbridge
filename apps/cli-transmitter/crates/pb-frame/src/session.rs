//! Transmit session. Port of `photon_renderer::TxSession`:
//!
//! ```text
//! files -> PBAR archive -> RaptorQ symbol stream -> tile packets -> modules
//! ```
//!
//! Frame `n` carries stream symbols `n * tiles .. (n + 1) * tiles`. The
//! stream starts with every source symbol exactly once and continues with
//! repair symbols for as long as the transmitter runs (or, in carousel mode,
//! repeats the source symbols).

use crate::encoder::{FrameEncoder, MODULES_X, MODULES_Y};
use crate::layout::FrameLayout;
use crate::profile::Profile;
use crate::{Error, Info, ModuleFrame, Options};
use pb_archive::{pack, pack_memory, PackOptions, Packed};
use pb_base::protocol::{seal_packet, splitmix64, test_pattern, PacketHeader, PacketKind, HEADER_LEN};
use pb_fountain::FountainEncoder;
use std::path::PathBuf;

enum Source {
    Object(FountainEncoder),
    TestPattern,
}

pub(crate) struct Inner {
    layout: FrameLayout,
    encoder: FrameEncoder,
    source: Source,
    carousel: bool,
    session_id: u32,
}

/// A session identifier that differs from run to run. `std` has no random
/// number generator, so this mixes the clock, the process id and a stack
/// address (which the operating system randomises) through SplitMix64.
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

fn invalid(e: impl std::fmt::Display) -> Error {
    Error::Invalid(e.to_string())
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

pub(crate) fn build(opts: &Options, session_id: u32, packed: Option<Packed>) -> Result<(Inner, Info), Error> {
    if opts.rs_parity == 0 || opts.rs_parity % 2 != 0 || opts.rs_parity > 128 {
        return Err(Error::Invalid(format!("rs_parity {} is not an even number from 2 to 128", opts.rs_parity)));
    }
    let desc = Profile::terminal(opts.color, opts.rs_parity).descriptor();
    let layout = FrameLayout::new(desc).map_err(invalid)?;
    let encoder = FrameEncoder::new(&layout).map_err(invalid)?;
    let tiles = layout.tile_count();
    let mut info = Info {
        session_id,
        test_pattern: packed.is_none(),
        file_count: 0,
        total_bytes: 0,
        container_bytes: 0,
        container_sha256: String::new(),
        symbol_size: layout.symbol_size,
        tiles_per_frame: tiles,
        source_symbols: 0,
        source_frames: 0,
        payload_bytes_per_frame: layout.payload_bytes_per_frame(),
        modules_x: MODULES_X,
        modules_y: MODULES_Y,
        bits_per_cell: layout.bits_per_cell as u8,
        rs_parity: opts.rs_parity,
    };
    let source = match packed {
        None => Source::TestPattern,
        Some(p) => {
            info.file_count = p.stats.files;
            info.total_bytes = p.stats.raw_bytes;
            info.container_bytes = p.bytes.len() as u64;
            info.container_sha256 = hex(&pb_base::sha256::sha256(&p.bytes));
            let enc = FountainEncoder::new(p.bytes, layout.symbol_size).map_err(invalid)?;
            info.source_symbols = enc.total_source_symbols();
            info.source_frames = info.source_symbols.div_ceil(tiles as u64);
            Source::Object(enc)
        }
    };
    Ok((Inner { layout, encoder, source, carousel: opts.carousel, session_id }, info))
}

fn pack_opts(opts: &Options, session_id: u32) -> PackOptions {
    PackOptions { session_id, created_unix: opts.created_unix, ..Default::default() }
}

pub(crate) fn session_id(opts: &Options) -> u32 {
    opts.session_id.unwrap_or_else(random_session_id)
}

pub(crate) fn from_paths(paths: &[PathBuf], opts: &Options) -> Result<(Inner, Info), Error> {
    let sid = session_id(opts);
    let packed = pack(paths, &pack_opts(opts, sid)).map_err(archive_error)?;
    build(opts, sid, Some(packed))
}

pub(crate) fn from_memory(files: &[(&str, &[u8])], opts: &Options) -> Result<(Inner, Info), Error> {
    let sid = session_id(opts);
    let packed = pack_memory(files, &pack_opts(opts, sid)).map_err(archive_error)?;
    build(opts, sid, Some(packed))
}

fn archive_error(e: pb_archive::ArchiveError) -> Error {
    match e {
        pb_archive::ArchiveError::Io { path, source } => {
            Error::Io(std::io::Error::new(source.kind(), format!("{path}: {source}")))
        }
        other => invalid(other),
    }
}

impl Inner {
    pub(crate) fn new_frame(&self) -> ModuleFrame {
        ModuleFrame {
            width: MODULES_X,
            height: MODULES_Y,
            cells: self.encoder.template().to_vec(),
            palette: self.encoder.palette().to_vec(),
        }
    }

    /// Fill the tile slots of frame `frame_seq` (`tiles * slot_len` bytes).
    pub(crate) fn fill_slots(&self, frame_seq: u32, slots: &mut [u8]) {
        let l = &self.layout;
        assert_eq!(slots.len(), l.slot_len * l.tiles.len());
        let tiles = l.tiles.len() as u64;
        let packet_len = l.packet_len();
        let sid = self.session_id;
        for (ti, slot) in slots.chunks_exact_mut(l.slot_len).enumerate() {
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
                    if self.carousel {
                        index %= enc.total_source_symbols();
                    }
                    let pid = enc.packet_into(index, payload);
                    (PacketKind::Data, enc.oti(), pid)
                }
            };
            PacketHeader { kind, flags: 0, session_id: sid, oti, payload_id, frame_seq, tile_index: ti as u16 }.write(pkt);
            seal_packet(pkt);
        }
    }

    pub(crate) fn render(&self, frame_seq: u32, out: &mut ModuleFrame) {
        let l = &self.layout;
        let mut slots = vec![0u8; l.slot_len * l.tiles.len()];
        let mut coded = vec![0u8; l.tile_coded_len * l.tiles.len()];
        self.fill_slots(frame_seq, &mut slots);
        self.encoder.encode_tiles(&slots, &mut coded);
        if out.width != MODULES_X || out.height != MODULES_Y || out.cells.len() != MODULES_X * MODULES_Y {
            out.width = MODULES_X;
            out.height = MODULES_Y;
            out.cells.resize(MODULES_X * MODULES_Y, 0);
        }
        if out.palette != self.encoder.palette() {
            out.palette = self.encoder.palette().to_vec();
        }
        self.encoder.paint(&coded, &mut out.cells);
    }

    #[cfg(test)]
    pub(crate) fn layout(&self) -> &FrameLayout {
        &self.layout
    }
}
