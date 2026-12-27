//! STEP 0: which 1:1 (one cell per module) profile of the REFERENCE
//! implementation is drawable on a module grid and decodes end to end.
//! Uses the reference crates only.

use photon_benchmark::corpus::random_bytes;
use photon_benchmark::link::{run_transfer, LinkConfig};
use photon_benchmark::sim::Optics;
use photon_codec::{PixelOrder, Profile};
use photon_protocol::Modulation;
use photon_renderer::{TxOptions, TxSession};

fn tx(k: u8, modu: Modulation, parity: u8, data: &[u8]) -> TxSession {
    let opts = TxOptions {
        profile: Profile::custom(k, k, modu, parity),
        session_id: Some(0x51AB),
        order: PixelOrder::Bgra,
        ..Default::default()
    };
    TxSession::from_memory(&[("f.bin", data)], &opts).expect("session")
}

/// Number of k x k blocks of frame 0 that are not a single colour.
fn non_uniform_blocks(t: &TxSession) -> usize {
    let l = t.layout().clone();
    let (w, h, k) = (l.width as usize, l.height as usize, l.m as usize);
    let mut px = vec![0u8; w * h * 4];
    let mut sc = t.scratch();
    t.render(0, &mut sc, &mut px, w * 4);
    let mut bad = 0;
    for my in 0..h / k {
        for mx in 0..w / k {
            let at = |x: usize, y: usize| &px[(y * w + x) * 4..(y * w + x) * 4 + 4];
            let first = at(mx * k, my * k);
            let uniform = (0..k).all(|dy| (0..k).all(|dx| at(mx * k + dx, my * k + dy) == first));
            if !uniform {
                bad += 1;
            }
        }
    }
    bad
}

#[test]
fn module_2_cell_2_is_not_drawable_on_a_module_grid() {
    // fiducial = 6 cells = 12 px, dark core at 12/4 = 3 px: half a module off.
    let data = random_bytes(2_000, 1);
    let t = tx(2, Modulation::Binary, 32, &data);
    assert!(non_uniform_blocks(&t) > 0, "custom(2,2) now has uniform modules; the terminal profile could use it");
}

#[test]
fn module_3_and_4_are_uniform_per_module() {
    let data = random_bytes(2_000, 1);
    for k in [3u8, 4] {
        for modu in [Modulation::Binary, Modulation::Rgb8] {
            for parity in [16u8, 32, 48, 64] {
                let t = tx(k, modu, parity, &data);
                assert_eq!(non_uniform_blocks(&t), 0, "k={k} {modu:?} parity {parity}");
            }
        }
    }
}

#[test]
fn reference_one_to_one_profiles_decode_end_to_end() {
    let data = random_bytes(20_000, 2);
    for k in [2u8, 3, 4] {
        for modu in [Modulation::Binary, Modulation::Rgb8] {
            let t = tx(k, modu, 32, &data);
            let i = t.info();
            let dir = std::env::temp_dir().join(format!("pb-cli-step0-{}-{k}-{}", std::process::id(), modu.name()));
            let _ = std::fs::remove_dir_all(&dir);
            let r = run_transfer(&t, &LinkConfig::static_link(Optics::nominal_4k(), 10.0), &dir);
            println!(
                "STEP0 k={k} {:6}: {}x{} tiles={} symbol={} payload/frame={} fid_spacing={} K={} -> success={} captures={} tiles_ok={} tiles_failed={} msg={}",
                modu.name(), i.width, i.height, i.tiles, i.symbol_size, i.payload_bytes_per_frame, i.descriptor.fid_spacing,
                i.source_symbols, r.success, r.captures, r.status.tiles_ok, r.status.tiles_failed, r.status.message
            );
            assert!(r.success, "k={k} {modu:?}: {}", r.status.message);
            let got = std::fs::read(r.status.output_dir.as_ref().expect("dir").join("f.bin")).expect("file");
            assert!(got == data, "k={k} {modu:?}: content differs");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
