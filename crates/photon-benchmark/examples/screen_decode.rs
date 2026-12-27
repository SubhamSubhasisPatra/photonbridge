//! Check a screenshot of the transmitter's full-screen window.
//!
//!   cargo run --release -p photon-benchmark --example screen_decode -- shot.png \
//!       [--ref frame.bgra --ref-w 2880 --ref-h 1620 [--scale 1]]
//!
//! 1. Runs the receiver's demodulator on the screenshot as if it were a
//!    camera image and prints lock / descriptor / fiducials / tiles.
//! 2. With `--ref` (the raw BGRA bytes of the frame the core rendered, as
//!    written by the transmitter's `--transmit-test --dump-frame`), compares
//!    the centred region of the screenshot with that frame, pixel replicated
//!    by `--scale`, byte for byte, and checks that everything else is black.

use photon_codec::{ImageFrame, PixelFormat};
use photon_decoder::Demodulator;
use std::fs::File;
use std::io::BufReader;

fn load_png(path: &str) -> (usize, usize, Vec<u8>, String) {
    let file = File::open(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut dec = png::Decoder::new(BufReader::new(file));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut reader = dec.read_info().expect("png header");
    let mut buf = vec![0u8; reader.output_buffer_size().expect("png output buffer size")];
    let info = reader.next_frame(&mut buf).expect("png data");
    let (w, h) = (info.width as usize, info.height as usize);
    let sixteen = info.bit_depth == png::BitDepth::Sixteen;
    let ch = info.color_type.samples();
    let step = if sixteen { 2 } else { 1 };
    let mut rgba = vec![255u8; w * h * 4];
    for i in 0..w * h {
        let p = &buf[i * ch * step..];
        let (r, g, b) = match ch {
            1 | 2 => (p[0], p[0], p[0]),
            _ => (p[0], p[step], p[2 * step]),
        };
        rgba[i * 4] = r;
        rgba[i * 4 + 1] = g;
        rgba[i * 4 + 2] = b;
    }
    let note = format!("{:?} {:?}{}", info.color_type, info.bit_depth, if sixteen { " (high byte used)" } else { "" });
    (w, h, rgba, note)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let opt = |k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1).cloned());
    let num = |k: &str, d: usize| opt(k).and_then(|v| v.parse().ok()).unwrap_or(d);
    let path = a.get(1).expect("usage: screen_decode shot.png [--ref f.bgra --ref-w W --ref-h H --scale M]");
    let (w, h, rgba, note) = load_png(path);
    println!("{path}: {w}x{h} {note}");

    // ---- decode as a camera image -------------------------------------
    let img = ImageFrame::packed(w as u32, h as u32, PixelFormat::Rgba8, &rgba, w * 4).unwrap();
    let r = Demodulator::default().process(&img);
    println!(
        "decoder: locked {} descriptor {:?}\n         corners {:?}\n         fiducials {}/{} tiles {}/{} scale {:.3} corrected_bytes {}/{} eq_beta {:?} timing {:?}",
        r.locked, r.descriptor, r.corners, r.fiducials_ok, r.fiducials_total, r.tiles_ok, r.tiles_total, r.scale,
        r.corrected_bytes, r.coded_bytes, r.eq_beta, r.timing
    );

    // ---- byte comparison with the rendered frame ----------------------
    let Some(refpath) = opt("--ref") else { return };
    let (rw, rh, m) = (num("--ref-w", 0), num("--ref-h", 0), num("--scale", 1));
    let bgra = std::fs::read(&refpath).expect("ref file");
    assert_eq!(bgra.len(), rw * rh * 4, "ref size does not match --ref-w/--ref-h");
    let (gw, gh) = (rw * m, rh * m);
    if gw > w || gh > h {
        println!("region {gw}x{gh} does not fit the screenshot");
        return;
    }
    let (ox, oy) = ((w - gw) / 2, (h - gh) / 2);
    println!(
        "expected region {gw}x{gh} at ({ox},{oy}); margins left/right {} top {} bottom {}",
        ox,
        oy,
        h - gh - oy
    );
    let want = |x: usize, y: usize| -> [u8; 3] {
        let p = &bgra[((y / m) * rw + x / m) * 4..];
        [p[2], p[1], p[0]]
    };
    let got = |x: usize, y: usize| -> [u8; 3] {
        let p = &rgba[(y * w + x) * 4..];
        [p[0], p[1], p[2]]
    };
    let cmp = |dx: isize, dy: isize, stride: usize| -> u64 {
        let mut bad = 0u64;
        for y in (0..gh).step_by(stride) {
            for x in (0..gw).step_by(stride) {
                let (sx, sy) = (ox as isize + x as isize + dx, oy as isize + y as isize + dy);
                if sx < 0 || sy < 0 || sx >= w as isize || sy >= h as isize || got(sx as usize, sy as usize) != want(x, y) {
                    bad += 1;
                }
            }
        }
        bad
    };
    // Is the region where we think it is? (coarse search around the centred origin)
    let mut best = (u64::MAX, 0isize, 0isize);
    for dy in -3..=3isize {
        for dx in -3..=3isize {
            let bad = cmp(dx, dy, 7);
            if bad < best.0 {
                best = (bad, dx, dy);
            }
        }
    }
    println!("alignment search (+-3 px, every 7th pixel): best offset ({},{}) with {} mismatching samples; at (0,0): {}",
        best.1, best.2, best.0, cmp(0, 0, 7));

    let mut maxd = [0u32; 3];
    let mut sumd = [0u64; 3];
    let mut differing = 0u64;
    let mut hist = [0u64; 6]; // 0, 1, 2, 3-8, 9-32, >32
    // observed value statistics per channel for reference values 0 and 255
    let mut seen = [[(255u8, 0u8, 0u64, 0u64); 2]; 3];
    let mut first: Vec<(usize, usize, [u8; 3], [u8; 3])> = Vec::new();
    for y in 0..gh {
        for x in 0..gw {
            let (g, wv) = (got(ox + x, oy + y), want(x, y));
            let mut any = false;
            for c in 0..3 {
                let d = (g[c] as i32 - wv[c] as i32).unsigned_abs();
                maxd[c] = maxd[c].max(d);
                sumd[c] += d as u64;
                any |= d != 0;
                hist[match d {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3..=8 => 3,
                    9..=32 => 4,
                    _ => 5,
                }] += 1;
                if wv[c] == 0 || wv[c] == 255 {
                    let s = &mut seen[c][(wv[c] == 255) as usize];
                    s.0 = s.0.min(g[c]);
                    s.1 = s.1.max(g[c]);
                    s.2 += g[c] as u64;
                    s.3 += 1;
                }
            }
            if any {
                differing += 1;
                if first.len() < 8 {
                    first.push((ox + x, oy + y, g, wv));
                }
            }
        }
    }
    let n = (gw * gh) as f64;
    println!("region vs rendered frame: {} of {} pixels differ ({:.4}%)", differing, gw * gh, differing as f64 * 100.0 / n);
    println!("  max |diff|  R {} G {} B {}", maxd[0], maxd[1], maxd[2]);
    println!("  mean |diff| R {:.4} G {:.4} B {:.4}", sumd[0] as f64 / n, sumd[1] as f64 / n, sumd[2] as f64 / n);
    println!("  |diff| histogram over channel samples: 0:{} 1:{} 2:{} 3-8:{} 9-32:{} >32:{}", hist[0], hist[1], hist[2], hist[3], hist[4], hist[5]);
    for (c, name) in ["R", "G", "B"].iter().enumerate() {
        for (k, v) in [0u8, 255].iter().enumerate() {
            let s = seen[c][k];
            if s.3 > 0 {
                println!("  {name}: rendered {v:3} -> screenshot min {} max {} mean {:.3} ({} samples)", s.0, s.1, s.2 as f64 / s.3 as f64, s.3);
            }
        }
    }
    for (x, y, g, wv) in &first {
        println!("  e.g. ({x},{y}): screenshot {g:?} rendered {wv:?}");
    }

    // ---- everything outside the region must be black -------------------
    let (mut nb, mut bx0, mut by0, mut bx1, mut by1, mut bmax) = (0u64, usize::MAX, usize::MAX, 0usize, 0usize, 0u8);
    for y in 0..h {
        for x in 0..w {
            if x >= ox && x < ox + gw && y >= oy && y < oy + gh {
                continue;
            }
            let g = got(x, y);
            let v = g[0].max(g[1]).max(g[2]);
            if v != 0 {
                nb += 1;
                bmax = bmax.max(v);
                bx0 = bx0.min(x);
                by0 = by0.min(y);
                bx1 = bx1.max(x);
                by1 = by1.max(y);
            }
        }
    }
    if nb == 0 {
        println!("border: all {} pixels outside the region are (0,0,0)", w * h - gw * gh);
    } else {
        println!("border: {nb} non-black pixels outside the region, bbox x {bx0}..={bx1} y {by0}..={by1}, max value {bmax}");
    }
}
