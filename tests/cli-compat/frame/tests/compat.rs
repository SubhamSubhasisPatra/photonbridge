//! pb-frame (std-only) against the reference implementation.
//!
//! Terminal profile = reference `Profile::custom(3, 3, Binary | Rgb8, parity)`
//! sampled at one value per module (see reference_profile.rs for why 3 and
//! not 2).

use pb_frame::{ModuleFrame, Options, Session};
use photon_benchmark::corpus::random_bytes;
use photon_benchmark::sim::{Camera, LinearFrame, Optics};
use photon_codec::{PixelOrder, Profile};
use photon_decoder::{DemodConfig, RxConfig, RxSession, RxState, RxStatus};
use photon_protocol::Modulation;
use photon_renderer::{StreamMode, TxOptions, TxSession};
use std::path::PathBuf;

const K: usize = 3; // descriptor module_px of the terminal profile
const W: usize = 320;
const H: usize = 180;

fn ref_opts(color: bool, parity: u8, sid: u32, carousel: bool) -> TxOptions {
    let modu = if color { Modulation::Rgb8 } else { Modulation::Binary };
    TxOptions {
        profile: Profile::custom(K as u8, K as u8, modu, parity),
        session_id: Some(sid),
        mode: if carousel { StreamMode::Carousel } else { StreamMode::Fountain },
        order: PixelOrder::Rgba,
        ..Default::default()
    }
}

fn my_opts(color: bool, parity: u8, sid: u32, carousel: bool) -> Options {
    Options { rs_parity: parity, session_id: Some(sid), created_unix: Some(1_700_000_000), carousel, color }
}

/// Reference frame `seq` as RGBA pixels (960 x 540).
fn ref_frame(tx: &TxSession, seq: u32) -> Vec<u8> {
    let l = tx.layout().clone();
    assert_eq!((l.width as usize, l.height as usize), (W * K, H * K));
    let mut px = vec![0u8; W * K * H * K * 4];
    let mut sc = tx.scratch();
    tx.render(seq, &mut sc, &mut px, W * K * 4);
    px
}

/// `Ok` if `mine` is the reference frame sampled per module and every module
/// of the reference frame is one colour.
fn same_frame(reference: &[u8], mine: &ModuleFrame) -> Result<(), String> {
    if (mine.width, mine.height, mine.cells.len()) != (W, H, W * H) {
        return Err(format!("frame is {}x{} with {} cells", mine.width, mine.height, mine.cells.len()));
    }
    let rw = W * K;
    for y in 0..H {
        for x in 0..W {
            let want = mine.palette[mine.cells[y * W + x] as usize];
            for dy in 0..K {
                for dx in 0..K {
                    let o = ((y * K + dy) * rw + x * K + dx) * 4;
                    if reference[o..o + 3] != want {
                        return Err(format!(
                            "module ({x},{y}) pixel (+{dx},+{dy}): reference {:?}, mine {:?}",
                            &reference[o..o + 3],
                            want
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pb-cli-compat-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

/// Mixed files in nested folders, `total` bytes in all.
fn mixed_files(total: usize, seed: u64) -> Vec<(String, Vec<u8>)> {
    let text = |n: usize| -> Vec<u8> { b"The quick brown fox jumps over the lazy dog. 0123456789\n".iter().copied().cycle().take(n).collect() };
    let a = total / 10;
    let b = total / 5;
    let c = total / 20;
    let rest = total - a - b - c;
    vec![
        ("README.md".to_string(), text(a)),
        ("src/main.rs".to_string(), text(b)),
        ("assets/empty.dat".to_string(), Vec::new()),
        ("docs/notes/r\u{e9}sum\u{e9} \u{2014} caf\u{e9}.txt".to_string(), "caf\u{e9} \u{2615}\n".bytes().cycle().take(c).collect()),
        ("assets/deep/er/blob.bin".to_string(), random_bytes(rest, seed)),
    ]
}

fn as_refs(files: &[(String, Vec<u8>)]) -> Vec<(&str, &[u8])> {
    files.iter().map(|(p, d)| (p.as_str(), d.as_slice())).collect()
}

/// What the terminal shows, as a 1920 x 1080 BGRA picture (6 px per module).
fn display_pixels(f: &ModuleFrame, px: &mut Vec<u8>) {
    const S: usize = 6;
    px.resize(W * S * H * S * 4, 0);
    for y in 0..H {
        let row0 = y * S * W * S * 4;
        for x in 0..W {
            let [r, g, b] = f.palette[f.cells[y * W + x] as usize];
            for dx in 0..S {
                px[row0 + (x * S + dx) * 4..row0 + (x * S + dx) * 4 + 4].copy_from_slice(&[b, g, r, 255]);
            }
        }
        for dy in 1..S {
            px.copy_within(row0..row0 + W * S * 4, row0 + dy * W * S * 4);
        }
    }
}

struct Link {
    status: RxStatus,
    frames_shown: u32,
    captures_dropped: u32,
}

/// Show the session's frames to the simulated camera (one capture per data
/// frame, nominal optics) and let the REFERENCE receiver decode them.
/// `drop_percent` of the captures never reach the receiver.
fn film(session: &Session, out_dir: &PathBuf, drop_percent: u64, max_frames: u32) -> Link {
    const S: usize = 6;
    let optics = Optics::nominal_4k();
    let mut cam = Camera::new(optics, W * S, H * S);
    let mut rx = RxSession::new(RxConfig { output_dir: out_dir.clone(), demod: DemodConfig::default() });
    let mut frame = session.new_frame();
    let mut px = Vec::new();
    let mut rng = 0x1234_5678_9ABC_DEF0u64;
    let mut dropped = 0;
    let mut seq = 0u32;
    while seq < max_frames {
        session.render(seq, &mut frame);
        let lose = photon_protocol::splitmix64(&mut rng) % 100 < drop_percent;
        seq += 1;
        if lose {
            dropped += 1;
            continue;
        }
        display_pixels(&frame, &mut px);
        let lin = LinearFrame::from_pixels(&px, W * S, H * S, W * S * 4, PixelOrder::Bgra);
        let img = cam.capture(&lin, (0.0, 0.0));
        let report = rx.push_frame(&img.view(), (seq - 1) as f64 / 10.0);
        if matches!(report.state, RxState::Complete | RxState::Failed) {
            break;
        }
    }
    Link { status: rx.status().clone(), frames_shown: seq, captures_dropped: dropped }
}

fn assert_received(link: &Link, files: &[(String, Vec<u8>)], what: &str) {
    let st = &link.status;
    assert_eq!(st.state, RxState::Complete, "{what}: {:?} after {} frames: {}", st.state, link.frames_shown, st.message);
    assert_eq!(st.files, files.len(), "{what}: file count");
    let out = st.output_dir.clone().expect("output dir");
    for (rel, data) in files {
        let got = std::fs::read(out.join(rel)).unwrap_or_else(|e| panic!("{what}: missing {rel}: {e}"));
        assert!(got == *data, "{what}: content of {rel} differs");
    }
}

// ---------------------------------------------------------------------------
// 1. frame exactness, test pattern
// ---------------------------------------------------------------------------

#[test]
fn test_pattern_frames_equal_the_reference() {
    for color in [false, true] {
        for parity in [16u8, 32, 48, 64] {
            let sid = 0xC0FF_EE00 + parity as u32;
            let reference = TxSession::test_pattern(&ref_opts(color, parity, sid, false)).expect("reference");
            let mine = Session::test_pattern(&my_opts(color, parity, sid, false)).expect("pb-frame");
            let mut frame = mine.new_frame();
            if !color {
                assert_eq!(frame.palette, vec![[0, 0, 0], [255, 255, 255]]);
            }
            for seq in (0..20).chain([1000, u32::MAX]) {
                mine.render(seq, &mut frame);
                same_frame(&ref_frame(&reference, seq), &frame)
                    .unwrap_or_else(|e| panic!("color={color} parity={parity} frame {seq}: {e}"));
            }
            let (ri, mi) = (reference.info(), mine.info());
            assert_eq!((ri.tiles, ri.symbol_size, ri.payload_bytes_per_frame), (mi.tiles_per_frame, mi.symbol_size, mi.payload_bytes_per_frame));
            assert!(mi.test_pattern && mi.source_symbols == 0 && mi.source_frames == 0);
        }
    }
}

// ---------------------------------------------------------------------------
// 2. frame exactness, files
//
// The containers legitimately differ: the reference packer compresses the
// manifest with Zstandard, the std-only packer stores it. So a reference
// `TxSession` for the same files shows different frames. What must be equal
// is everything after the packer: the frames the REFERENCE fountain encoder
// and frame encoder produce for the std-only container. The container is
// read back out of the std-only frames (reference layout, inner code and
// fountain decoder; no camera) and pushed through the reference pipeline.
// ---------------------------------------------------------------------------

use photon_codec::{FrameEncoder, FrameLayout};
use photon_fec::{FountainDecoder, FountainEncoder};
use photon_protocol::{open_packet, seal_packet, whiten, PacketHeader, PacketKind, HEADER_LEN};
use std::sync::Arc;

fn ref_layout(color: bool, parity: u8) -> Arc<FrameLayout> {
    Arc::new(FrameLayout::new(ref_opts(color, parity, 1, false).profile.descriptor()).expect("layout"))
}

/// Read the tile packets of a std-only frame with the reference layout and
/// inner code: `(header, symbol)` per tile.
fn read_packets(l: &FrameLayout, f: &ModuleFrame) -> Vec<(PacketHeader, Vec<u8>)> {
    let fec = l.tile_fec();
    let (m, bpc) = (l.m, l.bits_per_cell);
    assert_eq!(l.cell, m);
    let mut out = Vec::new();
    for (ti, t) in l.tiles.iter().enumerate() {
        let mut coded = vec![0u8; l.tile_coded_len];
        let (mut acc, mut nbits, mut next) = (0u32, 0u32, 0usize);
        for &ci in &t.data_cells[..l.tile_cells_used] {
            let (c, r) = (ci % l.cols, ci / l.cols);
            let sym = f.cells[((l.grid_y0 / m + r) * W as u32 + l.grid_x0 / m + c) as usize] as u32;
            assert!(sym < (1 << bpc), "data cell holds a non-symbol palette index");
            acc = (acc << bpc) | sym;
            nbits += bpc;
            while nbits >= 8 && next < coded.len() {
                coded[next] = (acc >> (nbits - 8)) as u8;
                next += 1;
                nbits -= 8;
            }
        }
        assert_eq!(next, coded.len());
        whiten(&mut coded, ti as u16);
        let mut slot = vec![0u8; l.slot_len];
        assert_eq!(fec.decode(&coded, &mut slot).expect("inner code"), 0, "a clean frame needs no corrections");
        let (h, payload) = open_packet(&slot[..l.packet_len()]).expect("packet CRC");
        out.push((h, payload.to_vec()));
    }
    out
}

/// The container a std-only session transmits, recovered from its frames.
fn container_of(session: &Session, l: &FrameLayout) -> Vec<u8> {
    let mut frame = session.new_frame();
    let mut dec: Option<FountainDecoder> = None;
    for seq in 0..session.info().source_frames as u32 + 4 {
        session.render(seq, &mut frame);
        for (ti, (h, symbol)) in read_packets(l, &frame).into_iter().enumerate() {
            assert_eq!((h.kind, h.session_id, h.frame_seq, h.tile_index as usize), (PacketKind::Data, session.info().session_id, seq, ti));
            let d = dec.get_or_insert_with(|| FountainDecoder::new(&h.oti, l.symbol_size).expect("OTI"));
            if d.push(h.payload_id, &symbol).expect("push") {
                let bytes = d.take().expect("object");
                assert!(seq + 1 >= session.info().source_frames as u32, "complete before all source frames?");
                return bytes;
            }
        }
    }
    panic!("the reference fountain decoder did not complete from the source frames");
}

/// Frame `seq` as the reference renderer builds it for `enc` (the body of
/// `TxSession::fill_slots` + `FrameEncoder::render`).
fn ref_frame_for(enc: &FountainEncoder, fe: &FrameEncoder, sid: u32, seq: u32, carousel: bool) -> Vec<u8> {
    let l = fe.layout().clone();
    let tiles = l.tile_count() as u64;
    let mut slots = vec![0u8; l.slot_len * l.tile_count()];
    for (ti, slot) in slots.chunks_exact_mut(l.slot_len).enumerate() {
        let pkt = &mut slot[..l.packet_len()];
        let mut index = seq as u64 * tiles + ti as u64;
        if carousel {
            index %= enc.total_source_symbols();
        }
        let payload_id = enc.packet_into(index, &mut pkt[HEADER_LEN..HEADER_LEN + l.symbol_size]);
        PacketHeader { kind: PacketKind::Data, flags: 0, session_id: sid, oti: enc.oti(), payload_id, frame_seq: seq, tile_index: ti as u16 }.write(pkt);
        seal_packet(pkt);
    }
    fe.render_frame(&slots).expect("render").rgba
}

fn two_files() -> Vec<(String, Vec<u8>)> {
    let data = random_bytes(60_000, 22);
    vec![("dir/sub/one.bin".to_string(), data[..45_000].to_vec()), ("two.bin".to_string(), data[45_000..].to_vec())]
}

#[test]
fn container_differs_from_the_reference_only_in_how_the_manifest_is_stored() {
    let files = two_files();
    let opts = photon_archive::PackOptions { session_id: 77, created_unix: Some(1_700_000_000), ..Default::default() };
    let reference = photon_archive::pack_memory(&as_refs(&files), &opts).expect("reference pack");
    let mine = Session::from_memory(&as_refs(&files), &my_opts(false, 32, 77, false)).expect("pb-frame");
    let i = mine.info().clone();
    assert_eq!((i.file_count, i.total_bytes), (2, 60_000));
    let container = container_of(&mine, &ref_layout(false, 32));
    assert_eq!(container.len() as u64, i.container_bytes);
    assert_eq!(photon_archive::hex(&photon_archive::sha256(&container)), i.container_sha256);
    // same manifest, as the reference reader sees it
    let manifest = photon_archive::read_manifest(&container).expect("reference read_manifest");
    assert_eq!((manifest.session_id, manifest.created_unix), (77, 1_700_000_000));
    assert_eq!(manifest.encode(), reference.manifest.encode(), "manifests differ");
    // same content, as the reference unpacker writes it
    let dir = scratch("unpack");
    let report = photon_archive::unpack(&container, &dir).expect("reference unpack");
    for (rel, data) in &files {
        assert!(std::fs::read(report.root.join(rel)).expect(rel) == *data, "{rel} differs");
    }
    let _ = std::fs::remove_dir_all(&dir);
    // and the only size difference is the manifest (stored vs Zstandard)
    println!("CONTAINER reference {} B (manifest zstd), std-only {} B (manifest stored, {} B raw)", reference.bytes.len(), container.len(), manifest.encode().len());
    assert_ne!(reference.bytes.len(), container.len(), "containers are now the same size: compare frames with TxSession directly");
    let _ = TxSession::from_memory(&as_refs(&files), &ref_opts(false, 32, 77, false)).expect("reference session");
}

fn compare_file_frames(color: bool, parity: u8, carousel: bool) {
    let files = two_files();
    let sid = 0xBEEF;
    let mine = Session::from_memory(&as_refs(&files), &my_opts(color, parity, sid, carousel)).expect("pb-frame");
    let i = mine.info().clone();
    let l = ref_layout(color, parity);
    let container = container_of(&Session::from_memory(&as_refs(&files), &my_opts(color, parity, sid, false)).unwrap(), &l);
    assert_eq!(photon_archive::hex(&photon_archive::sha256(&container)), i.container_sha256);
    let enc = FountainEncoder::new(container, l.symbol_size).expect("reference fountain encoder");
    let fe = FrameEncoder::new(l.clone(), PixelOrder::Rgba);
    assert_eq!(enc.total_source_symbols(), i.source_symbols);
    assert_eq!(i.source_frames, i.source_symbols.div_ceil(l.tile_count() as u64));
    let n = i.source_frames as u32;
    let mut frame = mine.new_frame();
    // the whole first pass, 40 frames of repair symbols (or further passes),
    // and a few far-away frames
    for seq in (0..2 * n + 40).chain([5_000, 1_000_000, u32::MAX / l.tile_count() as u32]) {
        mine.render(seq, &mut frame);
        same_frame(&ref_frame_for(&enc, &fe, sid, seq, carousel), &frame).unwrap_or_else(|e| {
            panic!("color={color} parity={parity} carousel={carousel} frame {seq} ({}; source frames: {n}): {e}", if seq < n { "source" } else { "repair/repeat" })
        });
    }
}

#[test]
fn fountain_frames_with_files_equal_the_reference_pipeline() {
    for color in [false, true] {
        for parity in [16u8, 32, 64] {
            compare_file_frames(color, parity, false);
        }
    }
}

#[test]
fn carousel_frames_with_files_equal_the_reference_pipeline() {
    for color in [false, true] {
        compare_file_frames(color, 32, true);
    }
}

// ---------------------------------------------------------------------------
// 3. end to end: std-only transmitter -> simulated camera -> reference receiver
// ---------------------------------------------------------------------------

fn end_to_end(total: usize, color: bool, carousel: bool, drop_percent: u64, name: &str) -> Link {
    let files = mixed_files(total, total as u64);
    let dir = scratch(name);
    let session = Session::from_memory(&as_refs(&files), &my_opts(color, 32, 0xE2E0 + total as u32, carousel)).expect("session");
    let i = session.info().clone();
    assert_eq!(i.total_bytes as usize, total);
    let link = film(&session, &dir, drop_percent, i.source_frames as u32 * 6 + 40);
    println!(
        "E2E {name}: {total} B in {} files, K={} source_frames={} -> {:?} after {} frames ({} captures dropped), tiles ok/failed {}/{}, symbols {}/{}, RS-corrected bytes {}",
        i.file_count, i.source_symbols, i.source_frames, link.status.state, link.frames_shown, link.captures_dropped,
        link.status.tiles_ok, link.status.tiles_failed, link.status.symbols_received, link.status.symbols_needed, link.status.corrected_bytes
    );
    assert_received(&link, &files, name);
    assert_eq!(link.status.session_id, 0xE2E0 + total as u32);
    let _ = std::fs::remove_dir_all(&dir);
    link
}

#[test]
fn e2e_20k_fountain() {
    let l = end_to_end(20_000, false, false, 0, "20k-fountain");
    assert_eq!(l.status.tiles_failed, 0, "nominal optics should not lose tiles at 1 cell per module");
}

#[test]
fn e2e_20k_carousel() {
    end_to_end(20_000, false, true, 0, "20k-carousel");
}

#[test]
fn e2e_300k_fountain() {
    end_to_end(300_000, false, false, 0, "300k-fountain");
}

#[test]
fn e2e_300k_carousel() {
    end_to_end(300_000, false, true, 0, "300k-carousel");
}

#[test]
fn e2e_300k_fountain_colour() {
    end_to_end(300_000, true, false, 0, "300k-fountain-colour");
}

#[test]
fn e2e_300k_fountain_with_a_quarter_of_the_captures_dropped() {
    let files = mixed_files(300_000, 300_000);
    let session = Session::from_memory(&as_refs(&files), &my_opts(false, 32, 0xE2E0 + 300_000, false)).expect("session");
    let source_frames = session.info().source_frames as u32;
    let l = end_to_end(300_000, false, false, 25, "300k-fountain-drop25");
    assert!(l.captures_dropped > 0);
    // Repair symbols must do real work: with a carousel-like wrap the
    // receiver would need about a second full pass.
    println!("E2E drop25: finished after {} frames for {} source frames ({:.2}x)", l.frames_shown, source_frames, l.frames_shown as f64 / source_frames as f64);
    assert!(l.frames_shown as f64 <= source_frames as f64 * 1.5 + 4.0, "fountain needed {} frames for {source_frames} source frames at 25% loss", l.frames_shown);
}

#[test]
fn e2e_from_paths_on_disk() {
    let files = mixed_files(40_000, 5);
    let dir = scratch("paths");
    let root = dir.join("project");
    for (rel, data) in &files {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, data).unwrap();
    }
    std::fs::create_dir_all(root.join("empty-dir")).unwrap();
    let session = Session::from_paths(&[root], &my_opts(false, 32, 0xD15C, false)).expect("session");
    assert_eq!(session.info().file_count, files.len());
    let link = film(&session, &dir.join("out"), 0, 200);
    assert_eq!(link.status.state, RxState::Complete, "{}", link.status.message);
    let out = link.status.output_dir.clone().expect("output dir").join("project");
    for (rel, data) in &files {
        assert!(std::fs::read(out.join(rel)).expect(rel) == *data, "{rel} differs");
    }
    assert!(out.join("empty-dir").is_dir(), "empty directory was not recreated");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// 4. info
// ---------------------------------------------------------------------------

#[test]
fn info_is_consistent() {
    let data = random_bytes(1 << 20, 3);
    for color in [false, true] {
        for parity in [16u8, 32, 48, 64] {
            let s = Session::from_memory(&[("one-megabyte.bin", &data)], &my_opts(color, parity, 5, false)).expect("session");
            let i = s.info();
            assert_eq!((i.modules_x, i.modules_y), (320, 180));
            assert_eq!(i.bits_per_cell, if color { 3 } else { 1 });
            assert_eq!(i.rs_parity, parity);
            assert_eq!(i.session_id, 5);
            assert!(!i.test_pattern);
            assert_eq!((i.file_count, i.total_bytes), (1, 1 << 20));
            assert_eq!(i.payload_bytes_per_frame, i.tiles_per_frame * i.symbol_size);
            assert_eq!(i.source_symbols, i.container_bytes.div_ceil(i.symbol_size as u64));
            assert_eq!(i.source_frames, i.source_symbols.div_ceil(i.tiles_per_frame as u64));
            assert_eq!(i.container_sha256.len(), 64);
            assert!((s.stream_fraction(i.source_frames) - 1.0).abs() < 0.05 && s.stream_fraction(i.source_frames) >= 1.0);
            assert_eq!(s.stream_fraction(0), 0.0);
            let reference = TxSession::from_memory(&[("one-megabyte.bin", &data)], &ref_opts(color, parity, 5, false)).expect("reference");
            let r = reference.info();
            assert_eq!((r.tiles, r.symbol_size, r.source_symbols, r.frames_per_pass), (i.tiles_per_frame, i.symbol_size, i.source_symbols, i.source_frames));
            println!(
                "INFO {} parity {parity}: tiles/frame {} symbol {} B payload/frame {} B -> {:.1} kB/s net at 10 frames/s; 1 MiB = K {} = {} frames = {:.1} s",
                if color { "rgb8  " } else { "binary" },
                i.tiles_per_frame, i.symbol_size, i.payload_bytes_per_frame,
                i.payload_bytes_per_frame as f64 * 10.0 / 1000.0, i.source_symbols, i.source_frames, i.source_frames as f64 / 10.0
            );
        }
    }
}

#[test]
fn random_session_ids_differ_and_are_not_zero() {
    let a = Session::test_pattern(&Options::default()).unwrap().info().session_id;
    let b = Session::test_pattern(&Options::default()).unwrap().info().session_id;
    assert!(a != 0 && b != 0 && a != b);
}
