//! `pb-base` and `pb-archive` (standard library only) against the reference
//! crates. Run from the repository root: `cargo test -p cli-compat-base`.

use pb_base::protocol as pp;
use photon_protocol as rp;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        let mut v = vec![0u8; n];
        for c in v.chunks_mut(8) {
            let k = self.next().to_le_bytes();
            let l = c.len();
            c.copy_from_slice(&k[..l]);
        }
        v
    }
}

const SIZES: [usize; 24] = [
    0,
    1,
    2,
    7,
    8,
    9,
    55,
    56,
    57,
    63,
    64,
    65,
    119,
    120,
    127,
    128,
    129,
    1000,
    65535,
    65536,
    65537,
    1 << 20,
    (1 << 20) + 1,
    (3 << 20) + 17,
];

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let p = std::env::temp_dir().join(format!("pb-cli-compat-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn modulation(m: rp::Modulation) -> pp::Modulation {
    pp::Modulation::from_id(m as u8).expect("same modulation ids")
}

fn descriptor(d: &rp::FrameDescriptor) -> pp::FrameDescriptor {
    pp::FrameDescriptor {
        modulation: modulation(d.modulation),
        cell_px: d.cell_px,
        module_px: d.module_px,
        tiles_x: d.tiles_x,
        tiles_y: d.tiles_y,
        rs_parity: d.rs_parity,
        fid_spacing: d.fid_spacing,
        pilots_per_tile: d.pilots_per_tile,
    }
}

// ---------------------------------------------------------------------------
// checksums
// ---------------------------------------------------------------------------

#[test]
fn sha256_matches_reference() {
    let mut rng = Rng(1);
    let mut sizes = SIZES.to_vec();
    for _ in 0..200 {
        sizes.push(rng.below(5000));
    }
    for n in sizes {
        let data = rng.bytes(n);
        let want = photon_archive::sha256(&data);
        assert_eq!(pb_base::sha256::sha256(&data), want, "len={n}");
        assert_eq!(pb_archive::sha256(&data), want, "len={n}");
        assert_eq!(pb_base::sha256::hex(&want), photon_archive::hex(&want));
        // incremental, random split points
        let mut h = pb_base::sha256::Sha256::new();
        let mut rest = &data[..];
        while !rest.is_empty() {
            let k = (1 + rng.below(200_000)).min(rest.len());
            h.update(&rest[..k]);
            rest = &rest[k..];
        }
        assert_eq!(h.finalize(), want, "incremental len={n}");
    }
}

#[test]
fn crc32_matches_reference() {
    let mut rng = Rng(2);
    let mut sizes = SIZES.to_vec();
    for _ in 0..500 {
        sizes.push(rng.below(3000));
    }
    for n in sizes {
        let data = rng.bytes(n);
        // photon_protocol::crc32 is crc32fast::hash
        let want = rp::crc32(&data);
        assert_eq!(pb_base::crc32::crc32(&data), want, "len={n}");
        assert_eq!(pp::crc32(&data), want, "len={n}");
        let cut = rng.below(n + 1);
        let mut h = pb_base::crc32::Crc32::new();
        h.update(&data[..cut]);
        h.update(&data[cut..]);
        assert_eq!(h.finalize(), want, "incremental len={n} cut={cut}");
    }
}

// ---------------------------------------------------------------------------
// Reed-Solomon and the tile code
// ---------------------------------------------------------------------------

#[test]
fn gf256_tables_match_reference() {
    assert_eq!(pb_base::gf256::TABLES.exp, photon_fec::gf256::TABLES.exp);
    assert_eq!(pb_base::gf256::TABLES.log, photon_fec::gf256::TABLES.log);
    for a in 0..=255u8 {
        for b in 0..=255u8 {
            assert_eq!(pb_base::gf256::mul(a, b), photon_fec::gf256::mul(a, b));
            if b != 0 {
                assert_eq!(pb_base::gf256::div(a, b), photon_fec::gf256::div(a, b));
            }
        }
        if a != 0 {
            assert_eq!(pb_base::gf256::inv(a), photon_fec::gf256::inv(a));
        }
    }
    for e in 0..1000usize {
        assert_eq!(pb_base::gf256::exp(e), photon_fec::gf256::exp(e));
    }
}

#[test]
fn reed_solomon_encode_matches_reference() {
    assert_eq!(pb_base::rs::MAX_PARITY, photon_fec::rs::MAX_PARITY);
    let mut rng = Rng(3);
    for parity in [2usize, 14, 16, 32, 48, 64, 128] {
        let mine = pb_base::rs::ReedSolomon::new(parity);
        let theirs = photon_fec::ReedSolomon::new(parity);
        assert_eq!(mine.parity(), theirs.parity());
        let mut lens = vec![1usize, 2, 17, 100, 255 - parity];
        for _ in 0..40 {
            lens.push(1 + rng.below(255 - parity));
        }
        for k in lens {
            let data = rng.bytes(k);
            let mut a = vec![0u8; parity];
            let mut b = vec![0xEEu8; parity];
            mine.encode(&data, &mut a);
            theirs.encode(&data, &mut b);
            assert_eq!(a, b, "parity={parity} k={k}");

            // each decoder repairs the other's codeword
            let mut cw = data.clone();
            cw.extend_from_slice(&a);
            let orig = cw.clone();
            let nerr = rng.below(parity / 2 + 1).min(cw.len());
            let mut hit = Vec::new();
            while hit.len() < nerr {
                let q = rng.below(cw.len());
                if !hit.contains(&q) {
                    hit.push(q);
                    cw[q] ^= 1 + rng.below(255) as u8;
                }
            }
            let mut c1 = cw.clone();
            let mut c2 = cw.clone();
            assert_eq!(theirs.decode(&mut c1).unwrap(), nerr);
            assert_eq!(mine.decode(&mut c2).unwrap(), nerr);
            assert_eq!(c1, orig);
            assert_eq!(c2, orig);
        }
    }
}

#[test]
fn tile_fec_matches_reference() {
    let mut rng = Rng(4);
    for parity in [0usize, 16, 32, 48, 64] {
        let mut lens = vec![1usize, parity + 1, 77, 254, 255, 256, 257, 500, 509, 510, 511, 1000, 1234, 2200, 2430, 4000];
        for _ in 0..40 {
            lens.push(1 + rng.below(5000));
        }
        for len in lens {
            let mine = pb_base::tile::TileFec::new(len, parity);
            let theirs = photon_fec::TileFec::new(len, parity);
            assert_eq!(mine.is_some(), theirs.is_some(), "len={len} parity={parity}");
            let (Some(mine), Some(theirs)) = (mine, theirs) else { continue };
            assert_eq!(mine.coded_len(), theirs.coded_len());
            assert_eq!(mine.data_len(), theirs.data_len());
            assert_eq!(mine.parity(), theirs.parity());
            assert_eq!(mine.blocks(), theirs.blocks());

            let data = rng.bytes(mine.data_len());
            let mut a = vec![0u8; len];
            let mut b = vec![0xEEu8; len];
            mine.encode(&data, &mut a);
            theirs.encode(&data, &mut b);
            assert_eq!(a, b, "len={len} parity={parity}");

            // Correctable damage: a burst of blocks * parity/2 consecutive
            // bytes puts at most parity/2 errors into every codeword.
            let mut expect_fixed = 0;
            if parity > 0 {
                let burst = (mine.blocks() * (parity / 2)).min(len);
                let start = rng.below(len - burst + 1);
                for x in a[start..start + burst].iter_mut() {
                    *x ^= 1 + rng.below(255) as u8;
                }
                expect_fixed = burst;
            }
            let mut out = vec![0u8; theirs.data_len()];
            assert_eq!(theirs.decode(&a, &mut out).expect("reference decodes"), expect_fixed);
            assert_eq!(out, data, "reference decode len={len} parity={parity}");
            let mut out2 = vec![0u8; mine.data_len()];
            assert_eq!(mine.decode(&a, &mut out2).expect("port decodes"), expect_fixed);
            assert_eq!(out2, data);
        }
    }
    // the descriptor code used by the frame encoder
    let mine = pb_base::rs::ReedSolomon::new(pp::DESCRIPTOR_PARITY);
    let theirs = photon_fec::ReedSolomon::new(rp::DESCRIPTOR_PARITY);
    for p in photon_codec::Profile::ALL {
        let bytes = p.descriptor().to_bytes();
        let mut a = [0u8; rp::DESCRIPTOR_PARITY];
        let mut b = [0u8; rp::DESCRIPTOR_PARITY];
        mine.encode(&bytes, &mut a);
        theirs.encode(&bytes, &mut b);
        assert_eq!(a, b);
    }
}

// ---------------------------------------------------------------------------
// protocol
// ---------------------------------------------------------------------------

#[test]
fn protocol_constants_match_reference() {
    assert_eq!(pp::PROTOCOL_VERSION, rp::PROTOCOL_VERSION);
    assert_eq!(pp::DESCRIPTOR_MAGIC, rp::DESCRIPTOR_MAGIC);
    assert_eq!(pp::DESCRIPTOR_LEN, rp::DESCRIPTOR_LEN);
    assert_eq!(pp::DESCRIPTOR_PARITY, rp::DESCRIPTOR_PARITY);
    assert_eq!(pp::DESCRIPTOR_CODED_LEN, rp::DESCRIPTOR_CODED_LEN);
    assert_eq!(pp::HEADER_LEN, rp::HEADER_LEN);
    assert_eq!(pp::CRC_LEN, rp::CRC_LEN);
    assert_eq!(pp::PACKET_OVERHEAD, rp::PACKET_OVERHEAD);
    assert_eq!(pp::OTI_LEN, rp::OTI_LEN);
    assert_eq!(pp::geometry::MODULES_X, rp::geometry::MODULES_X);
    assert_eq!(pp::geometry::MODULES_Y, rp::geometry::MODULES_Y);
    assert_eq!(pp::geometry::FINDER_BOX, rp::geometry::FINDER_BOX);
    assert_eq!(pp::geometry::STRIP, rp::geometry::STRIP);
    assert_eq!(pp::geometry::FINDER_CENTER, rp::geometry::FINDER_CENTER);
    assert_eq!(pp::geometry::DESC_COLS, rp::geometry::DESC_COLS);
    assert_eq!(pp::geometry::DESC_ROWS, rp::geometry::DESC_ROWS);
    assert_eq!(pp::geometry::DESC_TOP_X, rp::geometry::DESC_TOP_X);
    assert_eq!(pp::geometry::DESC_TOP_Y, rp::geometry::DESC_TOP_Y);
    assert_eq!(pp::geometry::DESC_BOT_X, rp::geometry::DESC_BOT_X);
    assert_eq!(pp::geometry::DESC_BOT_Y, rp::geometry::DESC_BOT_Y);
    assert_eq!(pp::PacketKind::Data as u8, rp::PacketKind::Data as u8);
    assert_eq!(pp::PacketKind::TestPattern as u8, rp::PacketKind::TestPattern as u8);
}

#[test]
fn modulation_matches_reference() {
    assert_eq!(pp::Modulation::ALL.len(), rp::Modulation::ALL.len());
    for (i, r) in rp::Modulation::ALL.into_iter().enumerate() {
        let m = pp::Modulation::ALL[i];
        assert_eq!(m as u8, r as u8);
        assert_eq!(m.name(), r.name());
        assert_eq!(m.bits_per_cell(), r.bits_per_cell());
        assert_eq!(m.palette_size(), r.palette_size());
        assert_eq!(m.is_color(), r.is_color());
        for s in 0..r.palette_size() as u8 {
            assert_eq!(m.color(s), r.color(s), "{} symbol {s}", r.name());
        }
        assert_eq!(pp::Modulation::from_name(&r.name().to_uppercase()), Some(m));
    }
    for id in 0..=255u8 {
        assert_eq!(pp::Modulation::from_id(id).map(|m| m as u8), rp::Modulation::from_id(id).map(|m| m as u8));
    }
    assert!(pp::Modulation::from_name("nope").is_none());
    for g in 0..4096u32 {
        assert_eq!(pp::gray_to_binary(g), rp::gray_to_binary(g));
    }
}

#[test]
fn descriptors_match_reference() {
    let mut count = 0;
    for module_px in 2..=12u8 {
        for cell_px in 1..=8u8 {
            for m in rp::Modulation::ALL {
                for parity in [0u8, 16, 32, 48, 64] {
                    let r = photon_codec::Profile::custom(module_px, cell_px, m, parity).descriptor();
                    let d = descriptor(&r);
                    assert_eq!(d.region_width(), r.region_width());
                    assert_eq!(d.region_height(), r.region_height());
                    assert_eq!(d.validate().is_ok(), r.validate().is_ok(), "{r:?}");
                    let bytes = d.to_bytes();
                    assert_eq!(bytes, r.to_bytes(), "{r:?}");
                    match rp::FrameDescriptor::from_bytes(&bytes) {
                        Ok(back) => {
                            assert_eq!(back, r);
                            assert_eq!(pp::FrameDescriptor::from_bytes(&bytes).unwrap(), d);
                        }
                        Err(e) => {
                            let mine = pp::FrameDescriptor::from_bytes(&bytes).unwrap_err();
                            assert_eq!(mine.to_string(), e.to_string());
                        }
                    }
                    count += 1;
                }
            }
        }
    }
    assert_eq!(count, 11 * 8 * 6 * 5);
    // the terminal profile itself
    let r = photon_codec::Profile::custom(2, 2, rp::Modulation::Binary, 32).descriptor();
    assert!(r.validate().is_ok());
    assert_eq!(descriptor(&r).to_bytes(), r.to_bytes());
}

#[test]
fn descriptor_validation_and_errors_match_reference() {
    let mut rng = Rng(5);
    for i in 0..20_000 {
        // mostly plausible values, so that both valid and invalid ones occur
        let r = rp::FrameDescriptor {
            modulation: rp::Modulation::ALL[rng.below(6)],
            cell_px: rng.below(70) as u8,
            module_px: rng.below(70) as u8,
            tiles_x: rng.below(6) as u8,
            tiles_y: rng.below(70) as u8,
            rs_parity: if i % 3 == 0 { rng.below(256) as u8 } else { (rng.below(70) * 2) as u8 },
            fid_spacing: rng.below(120) as u8,
            pilots_per_tile: rng.below(200) as u16,
        };
        let d = descriptor(&r);
        match (d.validate(), r.validate()) {
            (Ok(()), Ok(())) => {}
            (Err(a), Err(b)) => assert_eq!(a.to_string(), b.to_string()),
            (a, b) => panic!("validate disagrees on {r:?}: {a:?} / {b:?}"),
        }
        let mut bytes = d.to_bytes();
        assert_eq!(bytes, r.to_bytes());
        if i % 4 == 0 {
            bytes[rng.below(bytes.len())] ^= 1 << rng.below(8);
        }
        match (pp::FrameDescriptor::from_bytes(&bytes), rp::FrameDescriptor::from_bytes(&bytes)) {
            (Ok(a), Ok(b)) => assert_eq!(a, descriptor(&b)),
            (Err(a), Err(b)) => assert_eq!(a.to_string(), b.to_string()),
            (a, b) => panic!("from_bytes disagrees: {a:?} / {b:?}"),
        }
    }
    assert_eq!(
        pp::FrameDescriptor::from_bytes(&[0u8; 5]).unwrap_err().to_string(),
        rp::FrameDescriptor::from_bytes(&[0u8; 5]).unwrap_err().to_string()
    );
    for (a, b) in [
        (pp::ProtocolError::Short, rp::ProtocolError::Short),
        (pp::ProtocolError::BadMagic, rp::ProtocolError::BadMagic),
        (pp::ProtocolError::Version(9), rp::ProtocolError::Version(9)),
        (pp::ProtocolError::Checksum, rp::ProtocolError::Checksum),
        (pp::ProtocolError::Invalid("x"), rp::ProtocolError::Invalid("x")),
    ] {
        assert_eq!(a.to_string(), b.to_string());
    }
    assert_eq!(pb_base::rs::RsError::Uncorrectable.to_string(), photon_fec::RsError::Uncorrectable.to_string());
}

#[test]
fn packets_match_reference() {
    let mut rng = Rng(6);
    for i in 0..3000 {
        let test = rng.below(4) == 0;
        let mut oti = [0u8; 12];
        oti.copy_from_slice(&rng.bytes(12));
        let payload_id = (rng.next() as u32).to_be_bytes();
        let r = rp::PacketHeader {
            kind: if test { rp::PacketKind::TestPattern } else { rp::PacketKind::Data },
            flags: rng.next() as u8,
            session_id: rng.next() as u32,
            oti,
            payload_id,
            frame_seq: rng.next() as u32,
            tile_index: rng.next() as u16,
        };
        let h = pp::PacketHeader {
            kind: if test { pp::PacketKind::TestPattern } else { pp::PacketKind::Data },
            flags: r.flags,
            session_id: r.session_id,
            oti: r.oti,
            payload_id: r.payload_id,
            frame_seq: r.frame_seq,
            tile_index: r.tile_index,
        };
        let n = if i < 4 { [0usize, 1, 7, 8][i] } else { rng.below(3000) };
        let payload = rng.bytes(n);
        let mut a = vec![0u8; rp::PACKET_OVERHEAD + n];
        let mut b = vec![0u8; rp::PACKET_OVERHEAD + n];
        h.write(&mut a);
        r.write(&mut b);
        assert_eq!(a[..rp::HEADER_LEN], b[..rp::HEADER_LEN]);
        a[pp::HEADER_LEN..pp::HEADER_LEN + n].copy_from_slice(&payload);
        b[rp::HEADER_LEN..rp::HEADER_LEN + n].copy_from_slice(&payload);
        pp::seal_packet(&mut a);
        rp::seal_packet(&mut b);
        assert_eq!(a, b, "payload len {n}");

        // the reference opens the port's packet, and the port reads it back
        let (rh, rpayload) = rp::open_packet(&a).expect("reference accepts the packet");
        assert_eq!(rh, r);
        assert_eq!(rpayload, &payload[..]);
        let (mh, mpayload) = pp::open_packet(&a).unwrap();
        assert_eq!(mh, h);
        assert_eq!(mpayload, &payload[..]);

        // both reject the same damage in the same way
        let q = rng.below(a.len());
        a[q] ^= 1 << rng.below(8);
        match (pp::open_packet(&a), rp::open_packet(&a)) {
            (Err(x), Err(y)) => assert_eq!(x.to_string(), y.to_string()),
            (x, y) => panic!("disagree on a damaged packet: {x:?} / {y:?}"),
        }
    }
    for kind in 0..16u8 {
        let mut raw = [0u8; 28];
        raw[0] = (1 << 4) | kind;
        assert_eq!(pp::PacketHeader::read(&raw).is_ok(), rp::PacketHeader::read(&raw).is_ok(), "kind {kind}");
        raw[0] = (2 << 4) | kind;
        assert_eq!(
            pp::PacketHeader::read(&raw).unwrap_err().to_string(),
            rp::PacketHeader::read(&raw).unwrap_err().to_string()
        );
    }
    assert_eq!(
        pp::open_packet(&[0u8; 31]).unwrap_err().to_string(),
        rp::open_packet(&[0u8; 31]).unwrap_err().to_string()
    );
}

#[test]
fn whitening_and_test_pattern_match_reference() {
    let mut rng = Rng(7);
    let (mut s1, mut s2) = (12345u64, 12345u64);
    for _ in 0..1000 {
        assert_eq!(pp::splitmix64(&mut s1), rp::splitmix64(&mut s2));
    }
    let mut cases: Vec<(usize, u16)> = Vec::new();
    for n in [0usize, 1, 7, 8, 9, 15, 16, 17, 255, 2200, 2430, 70_000] {
        for t in [0u16, 1, 2, 31, 255, 256, 65535] {
            cases.push((n, t));
        }
    }
    for _ in 0..500 {
        cases.push((rng.below(4000), rng.next() as u16));
    }
    for (n, tile) in cases {
        let data = rng.bytes(n);
        let mut a = data.clone();
        let mut b = data.clone();
        pp::whiten(&mut a, tile);
        rp::whiten(&mut b, tile);
        assert_eq!(a, b, "whiten len={n} tile={tile}");
        rp::whiten(&mut a, tile);
        assert_eq!(a, data);

        let (session, frame) = (rng.next() as u32, rng.next() as u32);
        let mut a = vec![0u8; n];
        let mut b = vec![0xEEu8; n];
        pp::test_pattern(&mut a, session, frame, tile);
        rp::test_pattern(&mut b, session, frame, tile);
        assert_eq!(a, b, "test pattern len={n}");
    }
}

// ---------------------------------------------------------------------------
// archive
// ---------------------------------------------------------------------------

fn compressible(rng: &mut Rng, n: usize) -> Vec<u8> {
    const WORDS: [&str; 8] = ["photon ", "bridge ", "frame ", "tile ", "0000000000 ", "\n", "fn main() {}\n", "the "];
    let mut v = Vec::with_capacity(n + 16);
    while v.len() < n {
        v.extend_from_slice(WORDS[rng.below(WORDS.len())].as_bytes());
    }
    v.truncate(n);
    v
}

/// (path, contents): nested folders, empty files, random and compressible data.
fn tree(rng: &mut Rng, incompressible_only: bool) -> Vec<(String, Vec<u8>)> {
    let sizes = [0usize, 1, 63, 64, 65, 4096, 65535, 65536, 65537, 200_000, (1 << 20) + 3, 1_500_000];
    let dirs = ["", "docs/", "src/", "src/deep/er/", "media/raw/", "a b/ü/"];
    let mut out = Vec::new();
    for (i, &n) in sizes.iter().enumerate() {
        let dir = dirs[i % dirs.len()];
        let data = if incompressible_only || i % 2 == 0 { rng.bytes(n) } else { compressible(rng, n) };
        out.push((format!("{dir}file-{i:02}.bin"), data));
    }
    out.push(("src/deep/empty".to_string(), Vec::new()));
    out
}

fn same_manifest(mine: &pb_archive::Manifest, theirs: &photon_archive::Manifest) {
    assert_eq!(mine.session_id, theirs.session_id);
    assert_eq!(mine.created_unix, theirs.created_unix);
    assert_eq!(mine.entries.len(), theirs.entries.len());
    for (a, b) in mine.entries.iter().zip(&theirs.entries) {
        assert_eq!(a.kind as u8, b.kind as u8, "{}", b.path);
        assert_eq!(a.path, b.path);
        assert_eq!(a.size, b.size, "{}", b.path);
        assert_eq!(a.mode, b.mode, "{}", b.path);
        assert_eq!(a.mtime, b.mtime, "{}", b.path);
        assert_eq!(a.sha256, b.sha256, "{}", b.path);
        assert_eq!(a.link_target, b.link_target, "{}", b.path);
    }
    assert_eq!(mine.total_file_bytes(), theirs.total_file_bytes());
    assert_eq!(mine.file_count(), theirs.file_count());
    assert_eq!(mine.encode(), theirs.encode(), "manifest encoding");
}

fn be32(b: &[u8], at: usize) -> usize {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as usize
}

#[test]
fn archive_constants_match_reference() {
    assert_eq!(pb_archive::MAGIC, photon_archive::MAGIC);
    assert_eq!(pb_archive::FORMAT_VERSION, photon_archive::FORMAT_VERSION);
    let (a, b) = (pb_archive::PackOptions::default(), photon_archive::PackOptions::default());
    assert_eq!(a.chunk_size, b.chunk_size);
    assert_eq!(a.session_id, b.session_id);
    assert_eq!(a.created_unix, b.created_unix);
}

#[test]
fn reference_unpacks_memory_archive() {
    let mut rng = Rng(8);
    let files = tree(&mut rng, false);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, d)| (p.as_str(), d.as_slice())).collect();
    for chunk_size in [64usize << 10, 1 << 20, 8 << 20] {
        let opts = pb_archive::PackOptions {
            chunk_size,
            session_id: 0xA1B2_C3D4,
            created_unix: Some(1_800_000_123),
            ..Default::default()
        };
        let packed = pb_archive::pack_memory(&refs, &opts).unwrap();
        let total: usize = files.iter().map(|f| f.1.len()).sum();
        assert_eq!(packed.stats.raw_bytes as usize, total);
        assert_eq!(packed.stats.chunks_stored_raw, total.div_ceil(chunk_size));
        assert_eq!(packed.stats.files, files.len());

        let m = photon_archive::read_manifest(&packed.bytes).expect("reference reads the manifest");
        same_manifest(&packed.manifest, &m);

        let tmp = TempDir::new(&format!("mem-{chunk_size}"));
        let dest = tmp.path().join("out");
        let report = photon_archive::unpack(&packed.bytes, &dest).expect("reference unpacks the container");
        assert_eq!(report.bytes_written as usize, total);
        assert_eq!(report.files.len(), files.len());
        assert!(report.skipped.is_empty());
        for (path, data) in &files {
            let got = std::fs::read(dest.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
            assert!(got == *data, "{path} differs after the round trip");
        }
        for e in m.entries.iter().filter(|e| e.kind == photon_archive::EntryKind::Dir) {
            assert!(dest.join(&e.path).is_dir(), "{}", e.path);
        }

        // The reference packer makes the same manifest from the same input.
        let ropts = photon_archive::PackOptions {
            chunk_size,
            session_id: opts.session_id,
            created_unix: opts.created_unix,
            ..Default::default()
        };
        let rpacked = photon_archive::pack_memory(&refs, &ropts).unwrap();
        same_manifest(&packed.manifest, &rpacked.manifest);
    }
}

#[test]
fn reference_verifies_every_file_digest() {
    // Damage one content byte, repair the container digest so that only the
    // per-file SHA-256 can catch it: the reference must refuse the archive.
    let mut rng = Rng(9);
    let a = rng.bytes(5000);
    let b = rng.bytes(7000);
    let opts = pb_archive::PackOptions { session_id: 5, created_unix: Some(6), ..Default::default() };
    let packed = pb_archive::pack_memory(&[("one.bin", &a), ("dir/two.bin", &b)], &opts).unwrap();
    let tmp = TempDir::new("digest");
    assert!(photon_archive::unpack(&packed.bytes, &tmp.path().join("ok")).is_ok());

    let mut bad = packed.bytes.clone();
    let n = bad.len();
    bad[n - 32 - 100] ^= 0x01; // inside dir/two.bin
    let digest = photon_archive::sha256(&bad[..n - 32]);
    bad[n - 32..].copy_from_slice(&digest);
    match photon_archive::unpack(&bad, &tmp.path().join("bad")) {
        Err(photon_archive::ArchiveError::FileDigest(p)) => assert_eq!(p, "dir/two.bin"),
        other => panic!("expected a file digest error, got {:?}", other.map(|r| r.files)),
    }
    // and without the repair, the container digest catches it
    let mut bad = packed.bytes.clone();
    bad[n - 32 - 100] ^= 0x01;
    assert!(matches!(photon_archive::read_manifest(&bad), Err(photon_archive::ArchiveError::ContainerDigest)));
}

/// On incompressible input the reference stores every chunk too. The two
/// containers then differ in exactly three places, all caused by the manifest:
/// the reference compresses it with Zstandard (header flag bit 0), this packer
/// stores it. Everything else is byte-identical.
#[test]
fn container_differs_from_reference_only_in_the_manifest_encoding() {
    let mut rng = Rng(10);
    let files = tree(&mut rng, true);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, d)| (p.as_str(), d.as_slice())).collect();
    let chunk_size = 256 << 10;
    let mine = pb_archive::pack_memory(
        &refs,
        &pb_archive::PackOptions { chunk_size, session_id: 77, created_unix: Some(1_700_000_000), ..Default::default() },
    )
    .unwrap();
    let theirs = photon_archive::pack_memory(
        &refs,
        &photon_archive::PackOptions {
            chunk_size,
            session_id: 77,
            created_unix: Some(1_700_000_000),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(theirs.stats.chunks_compressed, 0, "random input: the reference stores every chunk");
    assert_eq!(theirs.stats.chunks_stored_raw, mine.stats.chunks_stored_raw);
    same_manifest(&mine.manifest, &theirs.manifest);
    let (m, t) = (&mine.bytes, &theirs.bytes);

    // header: magic, version, session id, raw manifest length, chunk count, content length
    assert_eq!(m[0..6], t[0..6]);
    assert_eq!(m[8..12], t[8..12]);
    assert_eq!(m[16..32], t[16..32]);
    // difference 1: flags (manifest compressed or not)
    assert_eq!(&t[6..8], &[0, 1]);
    assert_eq!(&m[6..8], &[0, 0]);
    // difference 2: the stored manifest (and so its stored length)
    let n_chunks = be32(m, 20);
    let table_end = 32 + 9 * n_chunks;
    let (m_manifest, t_manifest) = (be32(m, 12), be32(t, 12));
    assert_eq!(m_manifest, be32(m, 16), "stored as is");
    assert_eq!(&m[table_end..table_end + m_manifest], &mine.manifest.encode()[..]);
    assert_eq!(&t[table_end..table_end + 4], &[0x28, 0xB5, 0x2F, 0xFD], "reference manifest is a Zstandard frame");
    // chunk table and content stream: identical
    assert_eq!(m[32..table_end], t[32..table_end]);
    let m_content = &m[table_end + m_manifest..m.len() - 32];
    let t_content = &t[table_end + t_manifest..t.len() - 32];
    assert!(m_content == t_content, "content streams differ");
    // difference 3: the trailing digest, which covers the bytes above
    assert_ne!(m[m.len() - 32..], t[t.len() - 32..]);
    assert_eq!(m.len() as i64 - t.len() as i64, m_manifest as i64 - t_manifest as i64);
}

#[test]
fn disk_pack_matches_reference_and_unpacks() {
    let mut rng = Rng(11);
    let tmp = TempDir::new("disk");
    let src = tmp.path().join("src");
    let files = tree(&mut rng, false);
    for (path, data) in &files {
        let p = src.join("project").join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, data).unwrap();
    }
    std::fs::create_dir_all(src.join("project/empty-dir")).unwrap();
    std::fs::write(src.join("loose.txt"), b"a loose file next to the folder").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("docs", src.join("project/link-inside")).unwrap();
        std::os::unix::fs::symlink("/etc/hosts", src.join("project/link-outside")).unwrap();
    }
    let paths = vec![src.join("project"), src.join("loose.txt")];

    let a = pb_archive::scan(&paths).unwrap();
    let b = photon_archive::scan(&paths).unwrap();
    assert_eq!((a.files, a.dirs, a.bytes), (b.files, b.dirs, b.bytes));

    let mine = pb_archive::pack(
        &paths,
        &pb_archive::PackOptions { session_id: 0xFEED, created_unix: Some(1_750_000_000), ..Default::default() },
    )
    .unwrap();
    let theirs = photon_archive::pack(
        &paths,
        &photon_archive::PackOptions { session_id: 0xFEED, created_unix: Some(1_750_000_000), ..Default::default() },
    )
    .unwrap();
    same_manifest(&mine.manifest, &theirs.manifest);
    assert_eq!(mine.stats.files, theirs.stats.files);
    assert_eq!(mine.stats.dirs, theirs.stats.dirs);
    assert_eq!(mine.stats.symlinks, theirs.stats.symlinks);
    assert_eq!(mine.stats.raw_bytes, theirs.stats.raw_bytes);
    assert_eq!(mine.stats.skipped, theirs.stats.skipped);
    #[cfg(unix)]
    {
        assert_eq!(mine.stats.symlinks, 1);
        assert_eq!(mine.stats.skipped.len(), 1);
    }

    let dest = tmp.path().join("out");
    let report = photon_archive::unpack(&mine.bytes, &dest).expect("reference unpacks the container");
    assert_eq!(report.files.len(), files.len() + 1);
    for (path, data) in &files {
        let got = std::fs::read(dest.join("project").join(path)).unwrap();
        assert!(got == *data, "{path} differs after the round trip");
    }
    assert_eq!(std::fs::read(dest.join("loose.txt")).unwrap(), b"a loose file next to the folder");
    assert!(dest.join("project/empty-dir").is_dir());
    #[cfg(unix)]
    assert_eq!(std::fs::read_link(dest.join("project/link-inside")).unwrap(), Path::new("docs"));

    // error cases behave like the reference
    let dup = vec![src.join("project"), src.join("project")];
    assert_eq!(
        pb_archive::pack(&dup, &Default::default()).err().map(|e| e.to_string()),
        photon_archive::pack(&dup, &Default::default()).err().map(|e| e.to_string())
    );
    assert_eq!(
        pb_archive::pack(&[], &Default::default()).err().map(|e| e.to_string()),
        photon_archive::pack(&[], &Default::default()).err().map(|e| e.to_string())
    );
    let twice: [(&str, &[u8]); 2] = [("x/y", b"1"), ("x/y", b"2")];
    assert_eq!(
        pb_archive::pack_memory(&twice, &Default::default()).err().map(|e| e.to_string()),
        photon_archive::pack_memory(&twice, &Default::default()).err().map(|e| e.to_string())
    );
    assert!(pb_archive::pack_memory(&twice, &Default::default()).is_err());
}
