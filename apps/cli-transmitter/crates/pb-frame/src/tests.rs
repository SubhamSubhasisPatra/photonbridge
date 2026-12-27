//! Unit tests that need nothing but this workspace.

use crate::encoder::{coded_descriptor, FrameEncoder, MODULES_X, MODULES_Y};
use crate::layout::FrameLayout;
use crate::profile::Profile;
use crate::{Options, Session};
use pb_base::protocol::{geometry as g, open_packet, FrameDescriptor, Modulation, PacketKind, DESCRIPTOR_LEN};

fn opts(sid: u32) -> Options {
    Options { session_id: Some(sid), created_unix: Some(1_700_000_000), ..Default::default() }
}

fn bytes(n: usize, seed: u32) -> Vec<u8> {
    (0..n as u32).map(|i| ((i ^ seed).wrapping_mul(2654435761) >> 13) as u8).collect()
}

fn fnv1a(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

fn layout(color: bool, parity: u8) -> FrameLayout {
    FrameLayout::new(Profile::terminal(color, parity).descriptor()).unwrap()
}

#[test]
fn terminal_profile_numbers() {
    let d = Profile::terminal(false, 32).descriptor();
    assert_eq!((d.module_px, d.cell_px, d.tiles_x, d.tiles_y, d.fid_spacing, d.pilots_per_tile), (3, 3, 2, 2, 32, 32));
    let l = layout(false, 32);
    assert_eq!((l.cols, l.rows, l.grid_x0, l.grid_y0, l.fid_cells), (320, 162, 0, 27, 4));
    assert_eq!((l.tile_count(), l.symbol_size, l.payload_bytes_per_frame()), (4, 1320, 5280));
    assert_eq!(l.symbol_size % 8, 0);
    assert!(l.packet_len() <= l.slot_len && l.slot_len < l.tile_coded_len);
    let c = layout(true, 32);
    assert_eq!((c.tile_count(), c.symbol_size, c.bits_per_cell), (10, 1576, 3));
}

#[test]
fn cells_are_partitioned_exactly_once() {
    for color in [false, true] {
        let l = layout(color, 32);
        let mut seen = vec![0u8; l.cell_count()];
        for t in &l.tiles {
            for &c in t.pilot_cells.iter().chain(&t.data_cells) {
                seen[c as usize] += 1;
            }
        }
        for &fy in &l.fid_y {
            for &fx in &l.fid_x {
                for r in fy..fy + l.fid_cells {
                    for c in fx..fx + l.fid_cells {
                        assert_eq!(seen[(r * l.cols + c) as usize], 0, "fiducial cell reused");
                        seen[(r * l.cols + c) as usize] = 1;
                    }
                }
            }
        }
        assert!(seen.iter().all(|&s| s == 1));
        assert_eq!(*l.fid_x.last().unwrap() + l.fid_cells, l.cols);
        assert_eq!(*l.fid_y.last().unwrap() + l.fid_cells, l.rows);
    }
}

#[test]
fn two_pixel_modules_are_rejected_because_fiducials_do_not_align() {
    let l = FrameLayout::new(Profile::custom(2, 2, Modulation::Binary, 32).descriptor()).unwrap();
    assert!(FrameEncoder::new(&l).is_err());
    let l = FrameLayout::new(Profile::custom(4, 4, Modulation::Binary, 32).descriptor()).unwrap();
    assert!(FrameEncoder::new(&l).is_ok());
}

#[test]
fn palettes() {
    let b = Session::test_pattern(&opts(1)).unwrap().new_frame();
    assert_eq!(b.palette, vec![[0, 0, 0], [255, 255, 255]]);
    assert_eq!((b.width, b.height, b.cells.len()), (320, 180, 320 * 180));
    let c = Session::test_pattern(&Options { color: true, ..opts(1) }).unwrap().new_frame();
    assert_eq!(c.palette.len(), 8);
    assert_eq!((c.palette[0], c.palette[7], c.palette[4], c.palette[1]), ([0, 0, 0], [255, 255, 255], [255, 0, 0], [0, 0, 255]));
}

#[test]
fn finders_fiducials_and_descriptor_are_where_the_spec_says() {
    for color in [false, true] {
        let s = Session::test_pattern(&Options { color, ..opts(7) }).unwrap();
        let mut f = s.new_frame();
        s.render(3, &mut f);
        let white = f.palette.iter().position(|c| *c == [255, 255, 255]).unwrap() as u8;
        let black = f.palette.iter().position(|c| *c == [0, 0, 0]).unwrap() as u8;
        let at = |x: usize, y: usize| f.cells[y * MODULES_X + x];
        // finder: rings of 9, 7, 5, 3 modules, light / dark / light / dark
        for (fx, fy) in [(0, 0), (MODULES_X - 9, 0), (MODULES_X - 9, MODULES_Y - 9), (0, MODULES_Y - 9)] {
            for d in 0..9usize {
                let ring = d.min(8 - d);
                let want = if ring == 0 || ring == 2 { white } else { black };
                assert_eq!(at(fx + d, fy + 4), want, "finder row, module {d}");
                assert_eq!(at(fx + 4, fy + d), want, "finder column, module {d}");
            }
        }
        // descriptor: both copies read back as the session's descriptor
        let l = layout(color, 32);
        let coded = coded_descriptor(&l);
        for (ox, oy) in [(g::DESC_TOP_X, g::DESC_TOP_Y), (g::DESC_BOT_X, g::DESC_BOT_Y)] {
            let mut read = [0u8; 32];
            for bit in 0..256usize {
                let v = at(ox as usize + bit % 64, oy as usize + bit / 64);
                assert!(v == white || v == black);
                read[bit / 8] |= ((v == white) as u8) << (7 - bit % 8);
            }
            assert_eq!(read, coded);
            assert_eq!(FrameDescriptor::from_bytes(&read[..DESCRIPTOR_LEN]).unwrap(), l.desc);
        }
        // fiducials: 4 x 4 light with a 2 x 2 dark core, first one at the grid origin
        for (i, row) in [[1, 1, 1, 1], [1, 0, 0, 1], [1, 0, 0, 1], [1, 1, 1, 1]].iter().enumerate() {
            for (j, v) in row.iter().enumerate() {
                assert_eq!(at(j, 9 + i), if *v == 1 { white } else { black }, "fiducial ({j},{i})");
                assert_eq!(at(MODULES_X - 4 + j, MODULES_Y - 9 - 4 + i), if *v == 1 { white } else { black });
            }
        }
        // quiet parts of the strips stay dark
        assert_eq!(at(10, 0), black);
        assert_eq!(at(160, 8), black);
    }
}

#[test]
fn render_is_deterministic_and_frames_differ() {
    let data = bytes(40_000, 9);
    let s = Session::from_memory(&[("a.bin", &data)], &opts(0xC0FFEE)).unwrap();
    let (mut a, mut b) = (s.new_frame(), s.new_frame());
    s.render(5, &mut a);
    s.render(6, &mut b);
    assert_ne!(a, b);
    s.render(5, &mut b);
    assert_eq!(a, b);
    // a second session built from the same input shows the same frames
    let s2 = Session::from_memory(&[("a.bin", &data)], &opts(0xC0FFEE)).unwrap();
    s2.render(5, &mut b);
    assert_eq!(a, b);
    assert_eq!(s.info().container_sha256, s2.info().container_sha256);
    // render repairs a frame buffer of the wrong shape
    let mut odd = crate::ModuleFrame { width: 1, height: 1, cells: vec![0], palette: vec![] };
    s.render(5, &mut odd);
    assert_eq!(a, odd);
}

#[test]
fn packets_are_self_describing() {
    let data = bytes(50_000, 3);
    let s = Session::from_memory(&[("dir/a.bin", &data)], &opts(0xABCD)).unwrap();
    let l = s.inner.layout();
    let mut slots = vec![0u8; l.slot_len * l.tile_count()];
    s.inner.fill_slots(5, &mut slots);
    for (ti, slot) in slots.chunks_exact(l.slot_len).enumerate() {
        let (h, payload) = open_packet(&slot[..l.packet_len()]).unwrap();
        assert_eq!((h.session_id, h.frame_seq, h.tile_index as usize), (0xABCD, 5, ti));
        assert_eq!(h.kind, PacketKind::Data);
        assert_eq!(payload.len(), l.symbol_size);
        assert!(slot[l.packet_len()..].iter().all(|b| *b == 0));
    }
    let i = s.info();
    assert_eq!((i.file_count, i.total_bytes, i.test_pattern), (1, 50_000, false));
    assert_eq!(i.source_symbols, i.container_bytes.div_ceil(i.symbol_size as u64));
    assert_eq!(i.source_frames, i.source_symbols.div_ceil(i.tiles_per_frame as u64));
    assert_eq!(i.payload_bytes_per_frame, i.tiles_per_frame * i.symbol_size);
    assert_eq!(i.container_sha256.len(), 64);
    assert!(s.stream_fraction(i.source_frames) >= 1.0 && s.stream_fraction(0) == 0.0);
}

#[test]
fn carousel_repeats_and_fountain_does_not() {
    let data = bytes(50_000, 4);
    let car = Session::from_memory(&[("a", &data)], &Options { carousel: true, ..opts(2) }).unwrap();
    let l = car.inner.layout();
    let (tiles, period) = (l.tile_count() as u64, car.info().source_symbols);
    let mut a = vec![0u8; l.slot_len * l.tile_count()];
    let mut b = a.clone();
    car.inner.fill_slots(0, &mut a);
    let again = (1..10_000u64).find(|f| (f * tiles) % period == 0).unwrap();
    car.inner.fill_slots(again as u32, &mut b);
    let (pa, pb) = (open_packet(&a[..l.packet_len()]).unwrap(), open_packet(&b[..l.packet_len()]).unwrap());
    assert_eq!(pa.0.payload_id, pb.0.payload_id);
    assert_eq!(pa.1, pb.1);

    let fountain = Session::from_memory(&[("a", &data)], &opts(2)).unwrap();
    let mut seen = std::collections::HashSet::new();
    for f in 0..(2 * period / tiles + 8) as u32 {
        fountain.inner.fill_slots(f, &mut a);
        for slot in a.chunks_exact(l.slot_len) {
            assert!(seen.insert(open_packet(&slot[..l.packet_len()]).unwrap().0.payload_id), "frame {f} repeats a symbol");
        }
    }
}

#[test]
fn test_pattern_needs_no_files() {
    let s = Session::test_pattern(&opts(0x7E57)).unwrap();
    let i = s.info();
    assert!(i.test_pattern && i.source_symbols == 0 && i.source_frames == 0 && i.file_count == 0);
    assert_eq!(s.stream_fraction(100), 0.0);
    let l = s.inner.layout();
    let mut slots = vec![0u8; l.slot_len * l.tile_count()];
    s.inner.fill_slots(1, &mut slots);
    let (h, payload) = open_packet(&slots[..l.packet_len()]).unwrap();
    assert_eq!(h.kind, PacketKind::TestPattern);
    let mut want = vec![0u8; payload.len()];
    pb_base::protocol::test_pattern(&mut want, 0x7E57, 1, 0);
    assert_eq!(payload, &want[..]);
}

#[test]
fn options_are_validated() {
    assert!(Session::test_pattern(&Options { rs_parity: 33, ..opts(1) }).is_err());
    assert!(Session::test_pattern(&Options { rs_parity: 0, ..opts(1) }).is_err());
    assert!(Session::from_memory(&[], &opts(1)).is_err());
    for parity in [16u8, 32, 48, 64] {
        for color in [false, true] {
            Session::test_pattern(&Options { rs_parity: parity, color, ..opts(1) }).unwrap();
        }
    }
    let a = Session::test_pattern(&Options::default()).unwrap().info().session_id;
    let b = Session::test_pattern(&Options::default()).unwrap().info().session_id;
    assert!(a != 0 && b != 0 && a != b, "random session ids: {a:#x} {b:#x}");
}

/// Frame 0 of the test pattern for a pinned session id. The values were
/// recorded after the frames had been compared module by module with the
/// reference implementation (tests/cli-compat/frame).
#[test]
fn golden_frames() {
    let hash = |color: bool, parity: u8, seq: u32| {
        let s = Session::test_pattern(&Options { rs_parity: parity, color, ..opts(0x5EED_0001) }).unwrap();
        let mut f = s.new_frame();
        s.render(seq, &mut f);
        fnv1a(&f.cells)
    };
    let got = [hash(false, 32, 0), hash(false, 32, 1), hash(true, 32, 0), hash(false, 16, 0), hash(false, 64, 0)];
    let want: [u64; 5] = GOLDEN;
    assert_eq!(got, want, "got {got:#018x?}");
}

const GOLDEN: [u64; 5] =
    [0x113a11cba2f7d65b, 0xcd97a73d9142da5f, 0x9eb308564695fbdd, 0xa03245fef4554d97, 0xd3595af6d9706ae3];
