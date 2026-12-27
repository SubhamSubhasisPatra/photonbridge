//! PhotonBridge protocol definitions (PB/1).
//!
//! This crate is the single source of truth for everything that both ends of
//! the optical link must agree on byte-for-byte:
//!
//! * [`Modulation`] – how payload bits map to displayed colours,
//! * [`FrameDescriptor`] – the static, robustly coded description of a frame's
//!   geometry that the receiver reads before it can demodulate anything,
//! * [`PacketHeader`] – the per-tile transport header,
//! * [`whiten`] – the payload scrambler,
//! * the fixed frame geometry constants in [`geometry`].
//!
//! All multi-byte integers on the wire are big-endian.

use thiserror::Error;

/// Protocol version carried in every packet and in the frame descriptor.
pub const PROTOCOL_VERSION: u8 = 1;

/// Fixed geometry of a PhotonBridge frame, expressed in *modules*.
///
/// The active region is always `320k x 180k` physical pixels where `k`
/// (`module_px`) is an integer. Because the module grid is fixed, a receiver
/// that has located the four finder patterns knows the full frame geometry
/// without having to know the display resolution in advance.
pub mod geometry {
    /// Active region width in modules.
    pub const MODULES_X: u32 = 320;
    /// Active region height in modules.
    pub const MODULES_Y: u32 = 180;
    /// Side of the square reserved for each finder (7-module pattern plus a
    /// 1-module light quiet ring).
    pub const FINDER_BOX: u32 = 9;
    /// Height (in modules) of the top and bottom service strips.
    pub const STRIP: u32 = FINDER_BOX;
    /// Finder centre offset from the region corner, in modules.
    pub const FINDER_CENTER: f32 = 4.5;
    /// Descriptor block: columns and rows of 1-module binary cells.
    pub const DESC_COLS: u32 = 64;
    pub const DESC_ROWS: u32 = 4;
    /// Top copy of the descriptor: module coordinates of its top-left cell.
    pub const DESC_TOP_X: u32 = 12;
    pub const DESC_TOP_Y: u32 = 3;
    /// Bottom copy of the descriptor.
    pub const DESC_BOT_X: u32 = MODULES_X - 12 - DESC_COLS;
    pub const DESC_BOT_Y: u32 = MODULES_Y - STRIP + 2;
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    #[error("buffer too short")]
    Short,
    #[error("bad magic")]
    BadMagic,
    #[error("unsupported protocol version {0}")]
    Version(u8),
    #[error("checksum mismatch")]
    Checksum,
    #[error("invalid field: {0}")]
    Invalid(&'static str),
}

// ---------------------------------------------------------------------------
// Modulation
// ---------------------------------------------------------------------------

/// Optical modulation scheme: how many bits one cell carries and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Modulation {
    /// 2 grey levels, 1 bit/cell.
    Binary = 0,
    /// 4 grey levels, 2 bits/cell.
    Gray4 = 1,
    /// 8 grey levels, 3 bits/cell.
    Gray8 = 2,
    /// 16 grey levels, 4 bits/cell.
    Gray16 = 3,
    /// 2 levels per RGB channel, 3 bits/cell (8 colours).
    Rgb8 = 4,
    /// 4 levels per RGB channel, 6 bits/cell (64 colours).
    Rgb64 = 5,
}

impl Modulation {
    pub const ALL: [Modulation; 6] = [
        Modulation::Binary,
        Modulation::Gray4,
        Modulation::Gray8,
        Modulation::Gray16,
        Modulation::Rgb8,
        Modulation::Rgb64,
    ];

    pub fn from_id(id: u8) -> Option<Modulation> {
        Self::ALL.iter().copied().find(|m| *m as u8 == id)
    }

    pub fn from_name(name: &str) -> Option<Modulation> {
        Self::ALL.iter().copied().find(|m| m.name().eq_ignore_ascii_case(name))
    }

    pub fn name(self) -> &'static str {
        match self {
            Modulation::Binary => "binary",
            Modulation::Gray4 => "gray4",
            Modulation::Gray8 => "gray8",
            Modulation::Gray16 => "gray16",
            Modulation::Rgb8 => "rgb8",
            Modulation::Rgb64 => "rgb64",
        }
    }

    /// Payload bits carried by one cell.
    pub fn bits_per_cell(self) -> u32 {
        match self {
            Modulation::Binary => 1,
            Modulation::Gray4 => 2,
            Modulation::Gray8 => 3,
            Modulation::Gray16 => 4,
            Modulation::Rgb8 => 3,
            Modulation::Rgb64 => 6,
        }
    }

    /// Number of distinct symbols (2^bits).
    pub fn palette_size(self) -> usize {
        1usize << self.bits_per_cell()
    }

    /// True if the three colour channels carry independent information.
    pub fn is_color(self) -> bool {
        matches!(self, Modulation::Rgb8 | Modulation::Rgb64)
    }

    /// Bits per colour channel (colour schemes) or per cell (grey schemes).
    fn bits_per_channel(self) -> u32 {
        match self {
            Modulation::Rgb8 => 1,
            Modulation::Rgb64 => 2,
            m => m.bits_per_cell(),
        }
    }

    /// Displayed sRGB colour for symbol value `sym` (`0..palette_size()`).
    ///
    /// Within a channel the bit pattern is Gray-mapped onto intensity levels
    /// so that confusing two adjacent levels costs exactly one bit error.
    pub fn color(self, sym: u8) -> [u8; 3] {
        let bpc = self.bits_per_channel();
        let levels = (1u32 << bpc) - 1;
        let level_of = |bits: u32| -> u8 {
            let lvl = gray_to_binary(bits);
            ((lvl * 255 + levels / 2) / levels) as u8
        };
        if self.is_color() {
            let mask = (1u32 << bpc) - 1;
            let s = sym as u32;
            [
                level_of((s >> (2 * bpc)) & mask),
                level_of((s >> bpc) & mask),
                level_of(s & mask),
            ]
        } else {
            let v = level_of(sym as u32);
            [v, v, v]
        }
    }
}

/// Inverse of the reflected binary Gray code (`g = b ^ (b >> 1)`).
#[inline]
pub fn gray_to_binary(mut g: u32) -> u32 {
    let mut b = 0;
    while g != 0 {
        b ^= g;
        g >>= 1;
    }
    b
}

// ---------------------------------------------------------------------------
// Frame descriptor
// ---------------------------------------------------------------------------

/// Magic bytes at the start of the frame descriptor ("PB").
pub const DESCRIPTOR_MAGIC: [u8; 2] = [0x50, 0x42];
/// Serialized descriptor length including CRC-32, before RS parity.
pub const DESCRIPTOR_LEN: usize = 18;
/// Reed-Solomon parity bytes protecting the descriptor.
pub const DESCRIPTOR_PARITY: usize = 14;
/// Total descriptor codeword length (= 256 binary cells).
pub const DESCRIPTOR_CODED_LEN: usize = DESCRIPTOR_LEN + DESCRIPTOR_PARITY;

/// Static description of the optical frame layout for one session.
///
/// It is displayed twice per frame (top and bottom strip) with large binary
/// cells so that it can be read with only a coarse geometric lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrameDescriptor {
    pub modulation: Modulation,
    /// Data cell side in physical display pixels.
    pub cell_px: u8,
    /// Module side `k` in physical pixels; the active region is 320k x 180k.
    pub module_px: u8,
    pub tiles_x: u8,
    pub tiles_y: u8,
    /// Reed-Solomon parity bytes per (up to) 255-byte inner codeword; 0 = none.
    pub rs_parity: u8,
    /// Nominal spacing of the fiducial lattice, in cells.
    pub fid_spacing: u8,
    /// Number of pilot cells per tile.
    pub pilots_per_tile: u16,
}

impl FrameDescriptor {
    pub fn region_width(&self) -> u32 {
        geometry::MODULES_X * self.module_px as u32
    }
    pub fn region_height(&self) -> u32 {
        geometry::MODULES_Y * self.module_px as u32
    }

    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.cell_px == 0 || self.cell_px > 64 {
            return Err(ProtocolError::Invalid("cell_px"));
        }
        if self.module_px < 2 || self.module_px > 64 {
            return Err(ProtocolError::Invalid("module_px"));
        }
        if self.tiles_x == 0 || self.tiles_y == 0 {
            return Err(ProtocolError::Invalid("tiles"));
        }
        if self.rs_parity % 2 != 0 || self.rs_parity > 128 {
            return Err(ProtocolError::Invalid("rs_parity"));
        }
        if self.fid_spacing < 8 {
            return Err(ProtocolError::Invalid("fid_spacing"));
        }
        if (self.pilots_per_tile as usize) < self.modulation.palette_size() {
            return Err(ProtocolError::Invalid("pilots_per_tile"));
        }
        Ok(())
    }

    pub fn to_bytes(&self) -> [u8; DESCRIPTOR_LEN] {
        let mut b = [0u8; DESCRIPTOR_LEN];
        b[0..2].copy_from_slice(&DESCRIPTOR_MAGIC);
        b[2] = PROTOCOL_VERSION;
        b[3] = self.modulation as u8;
        b[4] = self.cell_px;
        b[5] = self.module_px;
        b[6] = self.tiles_x;
        b[7] = self.tiles_y;
        b[8] = self.rs_parity;
        b[9] = self.fid_spacing;
        b[10..12].copy_from_slice(&self.pilots_per_tile.to_be_bytes());
        // b[12..14] reserved, zero
        let crc = crc32(&b[..14]);
        b[14..18].copy_from_slice(&crc.to_be_bytes());
        b
    }

    pub fn from_bytes(b: &[u8]) -> Result<FrameDescriptor, ProtocolError> {
        if b.len() < DESCRIPTOR_LEN {
            return Err(ProtocolError::Short);
        }
        if b[0..2] != DESCRIPTOR_MAGIC {
            return Err(ProtocolError::BadMagic);
        }
        let crc = u32::from_be_bytes([b[14], b[15], b[16], b[17]]);
        if crc32(&b[..14]) != crc {
            return Err(ProtocolError::Checksum);
        }
        if b[2] != PROTOCOL_VERSION {
            return Err(ProtocolError::Version(b[2]));
        }
        let d = FrameDescriptor {
            modulation: Modulation::from_id(b[3]).ok_or(ProtocolError::Invalid("modulation"))?,
            cell_px: b[4],
            module_px: b[5],
            tiles_x: b[6],
            tiles_y: b[7],
            rs_parity: b[8],
            fid_spacing: b[9],
            pilots_per_tile: u16::from_be_bytes([b[10], b[11]]),
        };
        d.validate()?;
        Ok(d)
    }
}

// ---------------------------------------------------------------------------
// Packet header
// ---------------------------------------------------------------------------

/// Length of the per-tile packet header.
pub const HEADER_LEN: usize = 28;
/// Length of the trailing CRC-32.
pub const CRC_LEN: usize = 4;
/// Header + CRC overhead per tile packet.
pub const PACKET_OVERHEAD: usize = HEADER_LEN + CRC_LEN;
/// Length of the serialized RaptorQ object transmission information.
pub const OTI_LEN: usize = 12;

/// What a packet's payload contains.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PacketKind {
    /// One RaptorQ encoding symbol of the session object.
    Data = 0,
    /// Deterministic pseudo-random bytes (channel measurement mode).
    TestPattern = 1,
}

/// Transport header carried at the start of every tile packet.
///
/// Every packet is fully self-describing: it carries the session identifier
/// and the complete RaptorQ object parameters, so a receiver can join at any
/// time and start from any single decoded tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketHeader {
    pub kind: PacketKind,
    pub flags: u8,
    /// Random identifier chosen by the transmitter for this transfer.
    pub session_id: u32,
    /// RaptorQ OTI (RFC 6330 §3.3.2 + §3.3.3), 12 bytes.
    pub oti: [u8; OTI_LEN],
    /// RaptorQ payload ID: source block number (8 bits) + encoding symbol ID (24 bits).
    pub payload_id: [u8; 4],
    /// Index of the display frame this tile was rendered in.
    pub frame_seq: u32,
    /// Index of the tile within the frame.
    pub tile_index: u16,
}

impl PacketHeader {
    pub fn write(&self, out: &mut [u8]) {
        out[0] = (PROTOCOL_VERSION << 4) | (self.kind as u8 & 0x0f);
        out[1] = self.flags;
        out[2..6].copy_from_slice(&self.session_id.to_be_bytes());
        out[6..18].copy_from_slice(&self.oti);
        out[18..22].copy_from_slice(&self.payload_id);
        out[22..26].copy_from_slice(&self.frame_seq.to_be_bytes());
        out[26..28].copy_from_slice(&self.tile_index.to_be_bytes());
    }

    pub fn read(b: &[u8]) -> Result<PacketHeader, ProtocolError> {
        if b.len() < HEADER_LEN {
            return Err(ProtocolError::Short);
        }
        let version = b[0] >> 4;
        if version != PROTOCOL_VERSION {
            return Err(ProtocolError::Version(version));
        }
        let kind = match b[0] & 0x0f {
            0 => PacketKind::Data,
            1 => PacketKind::TestPattern,
            _ => return Err(ProtocolError::Invalid("kind")),
        };
        let mut oti = [0u8; OTI_LEN];
        oti.copy_from_slice(&b[6..18]);
        Ok(PacketHeader {
            kind,
            flags: b[1],
            session_id: u32::from_be_bytes([b[2], b[3], b[4], b[5]]),
            oti,
            payload_id: [b[18], b[19], b[20], b[21]],
            frame_seq: u32::from_be_bytes([b[22], b[23], b[24], b[25]]),
            tile_index: u16::from_be_bytes([b[26], b[27]]),
        })
    }
}

/// Fill in the trailing CRC of a packet buffer (`header | payload | crc32`).
pub fn seal_packet(packet: &mut [u8]) {
    let n = packet.len() - CRC_LEN;
    let crc = crc32(&packet[..n]);
    packet[n..].copy_from_slice(&crc.to_be_bytes());
}

/// Verify the trailing CRC of a packet buffer and parse its header.
pub fn open_packet(packet: &[u8]) -> Result<(PacketHeader, &[u8]), ProtocolError> {
    if packet.len() < PACKET_OVERHEAD {
        return Err(ProtocolError::Short);
    }
    let n = packet.len() - CRC_LEN;
    let crc = u32::from_be_bytes([packet[n], packet[n + 1], packet[n + 2], packet[n + 3]]);
    if crc32(&packet[..n]) != crc {
        return Err(ProtocolError::Checksum);
    }
    let header = PacketHeader::read(packet)?;
    Ok((header, &packet[HEADER_LEN..n]))
}

// ---------------------------------------------------------------------------
// Checksums and scrambling
// ---------------------------------------------------------------------------

/// CRC-32 (IEEE 802.3, reflected, init/xorout 0xFFFFFFFF).
#[inline]
pub fn crc32(data: &[u8]) -> u32 {
    crc32fast::hash(data)
}

/// SplitMix64 step; used to derive deterministic pseudo-random streams.
#[inline]
pub fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// XOR `buf` with the whitening sequence of tile `tile_index`.
///
/// Whitening is an involution (apply twice to undo). It guarantees that the
/// displayed cells look like uniform noise whatever the payload is, which
/// keeps local black/white statistics stable and avoids large flat areas.
/// The sequence depends only on the tile position, so the receiver can undo
/// it before it knows anything about the packet.
pub fn whiten(buf: &mut [u8], tile_index: u16) {
    let mut state = 0x5048_4F54_4F4E_4252u64 ^ ((tile_index as u64 + 1) << 32);
    let mut chunks = buf.chunks_exact_mut(8);
    for c in &mut chunks {
        let k = splitmix64(&mut state).to_le_bytes();
        for i in 0..8 {
            c[i] ^= k[i];
        }
    }
    let rem = chunks.into_remainder();
    if !rem.is_empty() {
        let k = splitmix64(&mut state).to_le_bytes();
        for (i, b) in rem.iter_mut().enumerate() {
            *b ^= k[i];
        }
    }
}

/// Fill `buf` with the deterministic test pattern for (`session`, `frame`, `tile`).
pub fn test_pattern(buf: &mut [u8], session_id: u32, frame_seq: u32, tile_index: u16) {
    let mut state = ((session_id as u64) << 32 | frame_seq as u64) ^ ((tile_index as u64) << 17) ^ 0xA5A5_5A5A;
    for c in buf.chunks_mut(8) {
        let k = splitmix64(&mut state).to_le_bytes();
        let n = c.len();
        c.copy_from_slice(&k[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gray_mapping_adjacent_levels_differ_by_one_bit() {
        for m in [Modulation::Gray4, Modulation::Gray8, Modulation::Gray16] {
            let n = m.palette_size();
            let mut by_level: Vec<(u8, u8)> = (0..n as u8).map(|s| (m.color(s)[0], s)).collect();
            by_level.sort();
            for w in by_level.windows(2) {
                assert!(w[0].0 < w[1].0, "levels must be distinct");
                assert_eq!((w[0].1 ^ w[1].1).count_ones(), 1);
            }
            assert_eq!(by_level[0].0, 0);
            assert_eq!(by_level[n - 1].0, 255);
        }
    }

    #[test]
    fn rgb_palettes_are_distinct() {
        for m in [Modulation::Rgb8, Modulation::Rgb64] {
            let mut seen = std::collections::HashSet::new();
            for s in 0..m.palette_size() as u8 {
                assert!(seen.insert(m.color(s)));
            }
        }
        assert_eq!(Modulation::Rgb8.color(0b111), [255, 255, 255]);
        assert_eq!(Modulation::Rgb8.color(0b100), [255, 0, 0]);
    }

    #[test]
    fn descriptor_roundtrip_and_corruption() {
        let d = FrameDescriptor {
            modulation: Modulation::Rgb8,
            cell_px: 3,
            module_px: 6,
            tiles_x: 4,
            tiles_y: 8,
            rs_parity: 32,
            fid_spacing: 32,
            pilots_per_tile: 64,
        };
        let b = d.to_bytes();
        assert_eq!(FrameDescriptor::from_bytes(&b).unwrap(), d);
        for i in 0..DESCRIPTOR_LEN {
            let mut c = b;
            c[i] ^= 0x10;
            assert!(FrameDescriptor::from_bytes(&c).is_err());
        }
    }

    #[test]
    fn packet_roundtrip_and_crc() {
        let h = PacketHeader {
            kind: PacketKind::Data,
            flags: 0,
            session_id: 0xDEADBEEF,
            oti: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
            payload_id: [0, 1, 2, 3],
            frame_seq: 123456,
            tile_index: 31,
        };
        let mut p = vec![0u8; PACKET_OVERHEAD + 100];
        h.write(&mut p);
        for (i, b) in p[HEADER_LEN..HEADER_LEN + 100].iter_mut().enumerate() {
            *b = i as u8;
        }
        seal_packet(&mut p);
        let (h2, payload) = open_packet(&p).unwrap();
        assert_eq!(h, h2);
        assert_eq!(payload.len(), 100);
        p[40] ^= 1;
        assert_eq!(open_packet(&p).unwrap_err(), ProtocolError::Checksum);
    }

    #[test]
    fn whitening_is_involution_and_tile_specific() {
        let orig: Vec<u8> = (0..1000u32).map(|i| (i * 7) as u8).collect();
        let mut a = orig.clone();
        whiten(&mut a, 3);
        assert_ne!(a, orig);
        let mut b = orig.clone();
        whiten(&mut b, 4);
        assert_ne!(a, b);
        whiten(&mut a, 3);
        assert_eq!(a, orig);
    }

    #[test]
    fn descriptor_rejects_short_magic_version_and_invalid_fields() {
        let valid = FrameDescriptor {
            modulation: Modulation::Binary,
            cell_px: 8,
            module_px: 6,
            tiles_x: 2,
            tiles_y: 1,
            rs_parity: 32,
            fid_spacing: 32,
            pilots_per_tile: 64,
        };
        let mut bytes = valid.to_bytes();

        // Short buffer
        assert_eq!(FrameDescriptor::from_bytes(&bytes[..DESCRIPTOR_LEN - 1]), Err(ProtocolError::Short));

        // Bad magic
        bytes[0] ^= 0xFF;
        assert_eq!(FrameDescriptor::from_bytes(&bytes), Err(ProtocolError::BadMagic));
        bytes = valid.to_bytes();

        // Unsupported version with valid CRC
        bytes[2] = PROTOCOL_VERSION + 1;
        let crc = crc32(&bytes[..14]);
        bytes[14..18].copy_from_slice(&crc.to_be_bytes());
        assert_eq!(FrameDescriptor::from_bytes(&bytes), Err(ProtocolError::Version(PROTOCOL_VERSION + 1)));

        // Odd RS parity is rejected
        let odd_parity = FrameDescriptor { rs_parity: 31, ..valid };
        assert!(odd_parity.validate().is_err());

        // Excess RS parity is rejected
        let high_parity = FrameDescriptor { rs_parity: 130, ..valid };
        assert!(high_parity.validate().is_err());

        // Zero tiles rejected
        let zero_tiles = FrameDescriptor { tiles_x: 0, ..valid };
        assert!(zero_tiles.validate().is_err());
    }

    #[test]
    fn open_packet_rejects_short_buffer_and_wrong_version() {
        assert_eq!(open_packet(&[0u8; PACKET_OVERHEAD - 1]), Err(ProtocolError::Short));

        let mut p = vec![0u8; PACKET_OVERHEAD + 8];
        p[0] = (PROTOCOL_VERSION + 1) << 4;
        seal_packet(&mut p);
        assert_eq!(open_packet(&p), Err(ProtocolError::Version(PROTOCOL_VERSION + 1)));
    }
}
