//! Whole transfers through the simulated display and camera. Everything here
//! is simulation; see docs/performance.md for what that does and does not show.

use photon_benchmark::corpus::random_bytes;
use photon_benchmark::link::{probe, run_transfer, LinkConfig, TransferResult};
use photon_benchmark::sim::{CamFormat, Optics, Timing};
use photon_codec::{ImageFrame, PixelFormat, Profile};
use photon_decoder::{DemodConfig, Demodulator, RxState};
use photon_integration_tests::{assert_tree, scratch, write_tree};
use photon_renderer::{StreamMode, TxOptions, TxSession};

#[test]
fn folder_tree_survives_the_timed_link() {
    let dir = scratch("tree");
    let src = dir.join("project");
    let files = write_tree(&src);
    let tx = TxSession::from_paths(&[src], &TxOptions { session_id: Some(0xA11CE), ..Default::default() }).expect("session");
    assert_eq!(tx.info().files as usize, files.len());

    // 30 data frames per second filmed at 60 fps with scan-out, pixel
    // response, rolling shutter, clock drift and hand shake.
    let r = run_transfer(&tx, &LinkConfig::timed(Optics::nominal_4k(), Timing::hold2_cam60()), &dir.join("out"));
    assert!(r.success, "transfer failed: {}", r.status.message);
    assert_eq!(r.status.state, RxState::Complete);
    assert_eq!(r.status.session_id, 0xA11CE);
    assert_eq!(r.status.files, files.len());
    let out = r.status.output_dir.clone().expect("output dir");
    assert_tree(&out.join("project"), &files);
    assert!(out.join("project/empty-dir").is_dir(), "empty directory was not recreated");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn every_profile_delivers_a_file() {
    let data = random_bytes(120_000, 4);
    for profile in Profile::ALL {
        let dir = scratch(&format!("profile-{}", profile.name));
        let tx = TxSession::from_memory(&[("f.bin", &data)], &TxOptions { profile, session_id: Some(7), ..Default::default() }).expect("session");
        // mild optics: the 64-colour profiles are not expected to survive the nominal channel
        let optics = Optics { blur_sigma: 0.6, crosstalk: 0.03, ..Optics::nominal_4k() };
        let r = run_transfer(&tx, &LinkConfig::static_link(optics, 30.0), &dir);
        assert!(r.success, "{}: {}", profile.name, r.status.message);
        let got = std::fs::read(r.status.output_dir.as_ref().expect("dir").join("f.bin")).expect("file");
        assert!(got == data, "{}: content differs", profile.name);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn bgra_and_video_range_camera_formats_decode() {
    let data = random_bytes(200_000, 5);
    for format in [CamFormat::Bgra, CamFormat::Nv12Video, CamFormat::Nv12Full] {
        let dir = scratch(&format!("format-{format:?}"));
        let tx = TxSession::from_memory(&[("f.bin", &data)], &TxOptions { session_id: Some(8), ..Default::default() }).expect("session");
        let r = run_transfer(&tx, &LinkConfig::static_link(Optics { format, ..Optics::nominal_4k() }, 30.0), &dir);
        assert!(r.success, "{format:?}: {}", r.status.message);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn receiver_can_join_late_and_at_60_data_fps() {
    let data = random_bytes(600_000, 6);
    let dir = scratch("late");
    let tx = TxSession::from_memory(&[("f.bin", &data)], &TxOptions { session_id: Some(9), ..Default::default() }).expect("session");
    let k = tx.info().source_symbols;
    // the camera starts looking 1 s after the stream began: every source
    // symbol has long gone by, only repair symbols are left
    let mut cfg = LinkConfig::timed(Optics::nominal_4k(), Timing::hold1_cam120());
    cfg.join_after_s = 1.0;
    assert!(1.0 * 60.0 * tx.info().tiles as f64 > k as f64, "test must join after the first pass");
    let r = run_transfer(&tx, &cfg, &dir);
    assert!(r.success, "{}", r.status.message);
    assert!(r.status.tiles_failed > 0, "the timed link should tear some tiles; the model is too kind");
    let got = std::fs::read(r.status.output_dir.as_ref().expect("dir").join("f.bin")).expect("file");
    assert!(got == data);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn carousel_mode_also_completes() {
    let data = random_bytes(150_000, 10);
    let dir = scratch("carousel");
    let tx = TxSession::from_memory(&[("f.bin", &data)], &TxOptions { session_id: Some(10), mode: StreamMode::Carousel, ..Default::default() }).expect("session");
    let r = run_transfer(&tx, &LinkConfig::timed(Optics::nominal_4k(), Timing::hold2_cam60()), &dir);
    assert!(r.success, "{}", r.status.message);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// the large-cell black-and-white profiles: `safe` and `sturdy`
// ---------------------------------------------------------------------------

/// The settings a first link starts with: 10 data frames per second on a
/// 60 Hz panel (each frame held for six refreshes), filmed at 60 fps.
fn hold6_cam60() -> Timing {
    Timing { hold: 6, ..Timing::hold2_cam60() }
}

/// The benchmark suite's harsh channel (`harsh()` in photon-bench): the screen
/// smaller in the picture, tilted, blur sigma 1.5, more noise, crosstalk and
/// vignetting.
fn harsh() -> Optics {
    Optics { fill: 0.8, yaw_deg: 8.0, pitch_deg: -4.0, blur_sigma: 1.5, read_noise: 0.004, shot_noise: 0.0008, crosstalk: 0.1, vignette: 0.25, ..Optics::nominal_4k() }
}

/// A folder tree like `write_tree`'s (text, binary, an empty file, nested
/// folders, a non-ASCII name, an empty directory) but about 40 kB packed: at
/// 1.3 kB per frame and 10 frames per second every simulated second costs 60
/// camera captures, and the tree's size proves nothing about the link.
fn write_small_tree(root: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let files: Vec<(String, Vec<u8>)> = vec![
        ("README.md".into(), b"# Sample project\n\nSent over light, slowly.\n".repeat(40)),
        ("src/main.rs".into(), b"fn main() {\n    println!(\"hello\");\n}\n".repeat(120)),
        ("src/util/mod.rs".into(), b"pub fn add(a: u32, b: u32) -> u32 { a + b }\n".repeat(60)),
        ("assets/blob.bin".into(), random_bytes(38_000, 77)),
        ("assets/empty.dat".into(), Vec::new()),
        ("docs/r\u{e9}sum\u{e9} \u{2014} notes.txt".into(), "caf\u{e9} \u{2615}\n".repeat(100).into_bytes()),
    ];
    for (rel, data) in &files {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        std::fs::write(&p, data).expect("write");
    }
    std::fs::create_dir_all(root.join("empty-dir")).expect("mkdir");
    files
}

/// Send a folder tree with `profile` over a timed link and check every file.
/// Returns the result for further assertions.
fn send_tree(profile: Profile, optics: Optics, timing: Timing, tag: &str) -> TransferResult {
    let dir = scratch(tag);
    let src = dir.join("project");
    let files = write_small_tree(&src);
    let tx = TxSession::from_paths(&[src], &TxOptions { profile, session_id: Some(0x57A8), ..Default::default() }).expect("session");
    assert_eq!(tx.info().profile_name, profile.name);
    assert_eq!(tx.info().files as usize, files.len());
    assert!((timing.data_fps() - 10.0).abs() < 1e-9 && timing.camera_fps == 60.0);
    let r = run_transfer(&tx, &LinkConfig::timed(optics, timing), &dir.join("out"));
    assert!(r.success, "{tag}: transfer failed: {}", r.status.message);
    assert_eq!(r.status.state, RxState::Complete);
    assert_eq!(r.status.files, files.len());
    let out = r.status.output_dir.clone().expect("output dir");
    assert_tree(&out.join("project"), &files);
    assert!(out.join("project/empty-dir").is_dir(), "{tag}: empty directory was not recreated");
    // 10 data frames per second must be enough to finish within about one
    // and a half passes over the source symbols, even on the harsh channel
    let pass = tx.info().pass_seconds(10.0);
    eprintln!(
        "{tag}: {} bytes in {:.1} s of stream (one pass {:.1} s), {} captures, tiles ok {} / failed {}, {:.2} camera px per display px",
        tx.info().object_len, r.stream_seconds, pass, r.captures, r.status.tiles_ok, r.status.tiles_failed, r.scale
    );
    assert!(r.stream_seconds <= pass * 1.5 + 1.0, "{tag}: took {:.1} s for a {:.1} s pass", r.stream_seconds, pass);
    let _ = std::fs::remove_dir_all(&dir);
    r
}

#[test]
fn folder_tree_survives_with_sturdy_at_10_fps() {
    send_tree(Profile::STURDY, Optics::nominal_4k(), hold6_cam60(), "sturdy-10");
}

#[test]
fn folder_tree_survives_with_safe_at_10_fps() {
    send_tree(Profile::SAFE, Optics::nominal_4k(), hold6_cam60(), "safe-10");
}

#[test]
fn folder_tree_survives_with_safe_on_the_harsh_channel() {
    send_tree(Profile::SAFE, harsh(), hold6_cam60(), "safe-10-harsh");
}

/// `safe` and `sturdy` size their cells in modules, so the frame must be
/// valid and decodable whatever module size the display calls for: straight
/// from the rendered pixels, and through the nominal 4K camera.
#[test]
fn safe_and_sturdy_decode_at_every_module_size() {
    for base in [Profile::SAFE, Profile::STURDY] {
        for m in 2..=12u8 {
            let (w, h) = (320 * m as u32, 180 * m as u32);
            let profile = base.for_display(w, h);
            assert_eq!(profile.module_px, m);
            profile.descriptor().validate().unwrap_or_else(|e| panic!("{} module {m}: {e}", base.name));
            let tx = TxSession::test_pattern(&TxOptions { profile, session_id: Some(0x5AFE), ..Default::default() })
                .unwrap_or_else(|e| panic!("{} module {m}: {e}", base.name));
            let info = tx.info();
            assert_eq!((info.width, info.height, info.descriptor.cell_px), (w, h, profile.cell_px));
            // the cell is 2 modules, or 4/3 module rounded up to whole pixels
            let want_cell = if base.name == "safe" { 2 * m as u32 } else { (4 * m as u32).div_ceil(3) };
            assert_eq!(profile.cell_px as u32, want_cell, "{} module {m}", base.name);

            // pixel-exact: every tile, nothing for the error correction to do
            let mut px = vec![0u8; (w * h * 4) as usize];
            tx.render(0, &mut tx.scratch(), &mut px, w as usize * 4);
            let img = ImageFrame::packed(w, h, PixelFormat::Bgra8, &px, w as usize * 4).expect("image");
            let r = Demodulator::default().process(&img);
            assert!(r.locked, "{} module {m}: no lock on the rendered frame", base.name);
            assert_eq!((r.tiles_ok, r.tiles_total), (info.tiles, info.tiles), "{} module {m}", base.name);
            assert_eq!(r.corrected_bytes, 0, "{} module {m}", base.name);

            // photographed
            let p = probe(&tx, &Optics::nominal_4k(), DemodConfig::default(), 1);
            assert_eq!(p.locked, 1, "{} module {m}: camera lock", base.name);
            assert_eq!(p.tiles_ok, p.tiles_total, "{} module {m}: {} of {} tiles through the camera", base.name, p.tiles_ok, p.tiles_total);
        }
    }
}
