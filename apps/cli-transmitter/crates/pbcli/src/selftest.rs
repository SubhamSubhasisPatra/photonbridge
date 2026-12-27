//! `pbcli selftest`: checks this build end to end without a terminal and
//! prints timings. (SHA-256, CRC, Reed-Solomon and fountain vectors are unit
//! tests of the other crates.)

use std::time::Instant;

use pb_frame::{ModuleFrame, Options, Session};
use pb_term::{decode_for_test, decode_palette_for_test, place, HalfBlockRenderer, Placement, TermSize};

struct Report {
    failures: usize,
}

impl Report {
    fn check(&mut self, name: &str, ok: bool) {
        println!("  [{}] {name}", if ok { " ok " } else { "FAIL" });
        if !ok {
            self.failures += 1;
        }
    }
}

/// splitmix64: deterministic test data.
fn generated(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed;
    let mut out = Vec::with_capacity(len + 8);
    while out.len() < len {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        out.extend_from_slice(&(z ^ (z >> 31)).to_le_bytes());
    }
    out.truncate(len);
    out
}

fn options(color: bool) -> Options {
    Options { rs_parity: 32, session_id: Some(0x5E1F_7E57), created_unix: Some(1_700_000_000), carousel: false, color }
}

fn micros(start: Instant, count: usize) -> f64 {
    start.elapsed().as_secs_f64() * 1e6 / count.max(1) as f64
}

pub fn run() -> Result<(), String> {
    let mut report = Report { failures: 0 };
    let big = generated(300_000, 1);
    let text = "PhotonBridge self-test.\n".repeat(200).into_bytes();
    let files: [(&str, &[u8]); 3] = [("data/random.bin", &big), ("notes.txt", &text), ("empty", &[])];
    let total: usize = files.iter().map(|f| f.1.len()).sum();

    println!("pbcli {} self-test", crate::args::VERSION);
    println!("Session ({} files, {total} bytes, black and white):", files.len());
    let t = Instant::now();
    let session = Session::from_memory(&files, &options(false)).map_err(|e| format!("cannot prepare the session: {e}"))?;
    let prepare_ms = t.elapsed().as_secs_f64() * 1e3;
    let info = session.info().clone();
    print!("{}", crate::summary::format(&info, 10.0));

    report.check("session id is the one asked for", info.session_id == 0x5E1F_7E57);
    report.check("file count and total size", info.file_count == files.len() && info.total_bytes == total as u64);
    report.check("container is at least as large as the files", info.container_bytes >= total as u64);
    report.check("SHA-256 is 64 hex digits", info.container_sha256.len() == 64 && info.container_sha256.bytes().all(|b| b.is_ascii_hexdigit()));
    report.check("payload per frame = tiles x symbol size", info.payload_bytes_per_frame == info.tiles_per_frame * info.symbol_size && info.payload_bytes_per_frame > 0);
    report.check("source frames cover the source symbols", info.source_frames > 0 && info.source_frames * info.tiles_per_frame as u64 >= info.source_symbols);
    report.check("one bit per cell", info.bits_per_cell == 1);

    let mut frame = session.new_frame();
    report.check("frame is 320 x 180 modules", (frame.width, frame.height) == (320, 180) && (info.modules_x, info.modules_y) == (320, 180));
    report.check("palette is exactly black, white", frame.palette == [[0, 0, 0], [255, 255, 255]]);

    const FRAMES: usize = 30;
    let t = Instant::now();
    let mut rendered: Vec<ModuleFrame> = Vec::new();
    for seq in 0..FRAMES {
        session.render(seq as u32, &mut frame);
        rendered.push(frame.clone());
    }
    let render_us = micros(t, FRAMES);
    report.check("cells are palette indices", rendered.iter().all(|f| f.cells.len() == 320 * 180 && f.cells.iter().all(|c| *c < 2)));
    report.check("consecutive frames differ", rendered.windows(2).all(|w| w[0] != w[1]));

    let twin = Session::from_memory(&files, &options(false)).map_err(|e| format!("cannot prepare the session again: {e}"))?;
    report.check("same input -> same container hash", twin.info().container_sha256 == info.container_sha256);
    let mut again = twin.new_frame();
    let mut same = true;
    for seq in (0..FRAMES).rev() {
        twin.render(seq as u32, &mut again);
        same &= again == rendered[seq];
    }
    report.check("frames are deterministic (second session, reverse order)", same);
    session.render(1_000_000, &mut frame);
    twin.render(1_000_000, &mut again);
    report.check("far-ahead frame is deterministic", frame == again);
    let f0 = session.stream_fraction(0);
    let f1 = session.stream_fraction(info.source_frames);
    let f2 = session.stream_fraction(info.source_frames * 2);
    report.check("stream fraction grows: 0 at the start, >= 1 after one pass", f0 == 0.0 && f1 >= 0.999 && f2 > f1);

    println!("Terminal encoding:");
    let mut renderer = HalfBlockRenderer::new();
    let fit = place(320, 180, TermSize { cols: 320, rows: 90 });
    report.check("320 x 90 terminal fits at scale 1", fit == Some(Placement { scale: 1, left: 0, top: 0 }));
    report.check("319 x 90 and 320 x 89 do not fit", place(320, 180, TermSize { cols: 319, rows: 90 }).is_none() && place(320, 180, TermSize { cols: 320, rows: 89 }).is_none());
    let mut bytes_binary = 0usize;
    for (name, at) in [
        ("scale 1", Placement { scale: 1, left: 0, top: 0 }),
        ("scale 1, odd offset", Placement { scale: 1, left: 5, top: 3 }),
        ("scale 2", Placement { scale: 2, left: 1, top: 1 }),
    ] {
        let mut ok = true;
        for f in &rendered {
            let bytes = renderer.encode(&f.cells, f.width, f.height, &f.palette, at);
            if at.scale == 1 && at.left == 0 {
                bytes_binary += bytes.len();
            }
            ok &= decode_for_test(bytes, f.width, f.height, at) == f.cells;
        }
        report.check(&format!("encode -> decode round trip, {name} ({FRAMES} frames)"), ok);
    }
    let bytes_binary = bytes_binary / FRAMES;
    let at = Placement { scale: 1, left: 0, top: 0 };
    let t = Instant::now();
    for f in &rendered {
        std::hint::black_box(renderer.encode(&f.cells, f.width, f.height, &f.palette, at).len());
    }
    let encode_us = micros(t, FRAMES);

    println!("Colour session:");
    let mut bytes_color = None;
    let mut color_render_us = 0.0;
    match Session::from_memory(&files, &options(true)) {
        Err(e) => println!("  [skip] colour is not available in this build: {e}"),
        Ok(color) => {
            let mut f = color.new_frame();
            report.check("three bits per cell, 8-colour palette", color.info().bits_per_cell == 3 && f.palette.len() == 8);
            let (mut ok, mut in_range, mut sum) = (true, true, 0usize);
            let t = Instant::now();
            let mut frames = Vec::new();
            for seq in 0..10u32 {
                color.render(seq, &mut f);
                frames.push(f.clone());
            }
            color_render_us = micros(t, 10);
            for f in &frames {
                in_range &= f.cells.iter().all(|c| (*c as usize) < f.palette.len());
                let bytes = renderer.encode(&f.cells, f.width, f.height, &f.palette, at);
                sum += bytes.len();
                ok &= decode_palette_for_test(bytes, f.width, f.height, &f.palette, at) == f.cells;
            }
            report.check("cells are palette indices", in_range);
            report.check("encode -> decode round trip, colour (10 frames)", ok);
            bytes_color = Some(sum / 10);
        }
    }

    println!("Test pattern:");
    match Session::test_pattern(&options(false)) {
        Err(e) => report.check(&format!("test pattern session ({e})"), false),
        Ok(pattern) => {
            let (mut a, mut b) = (pattern.new_frame(), pattern.new_frame());
            pattern.render(3, &mut a);
            pattern.render(3, &mut b);
            report.check("test pattern is flagged and deterministic", pattern.info().test_pattern && a == b && (a.width, a.height) == (320, 180));
            let bytes = renderer.encode(&a.cells, a.width, a.height, &a.palette, at);
            report.check("test pattern round trip", decode_for_test(bytes, a.width, a.height, at) == a.cells);
        }
    }

    println!("Timings (this machine, one thread):");
    println!("  prepare session            {prepare_ms:.1} ms for {total} bytes");
    println!("  render one frame           {render_us:.0} us (black and white), {color_render_us:.0} us (colour)");
    println!("  terminal-encode one frame  {encode_us:.0} us");
    println!("  terminal bytes per frame   {bytes_binary} (black and white) = {:.2} MB/s at 10 fps", bytes_binary as f64 * 10.0 / 1e6);
    if let Some(n) = bytes_color {
        println!("  terminal bytes per frame   {n} (colour) = {:.2} MB/s at 10 fps", n as f64 * 10.0 / 1e6);
    }

    if report.failures == 0 {
        println!("SELFTEST PASSED");
        Ok(())
    } else {
        println!("SELFTEST FAILED ({} check(s))", report.failures);
        Err(format!("self-test failed: {} check(s)", report.failures))
    }
}
