//! Before/after measurements of candidate fixes.
//!
//!   part a: acquisition variants (copies of finder.rs / demod.rs lock code) on the shipped frame design
//!   part b: frame-design variants (bigger finders, coarser descriptor, white border)
//!   part c: demodulation given a perfect lock, per profile (what cell size survives)
//!   part d: lock from three finders (fourth completed as a parallelogram)
//!   part e: end-to-end mock-up of a "must work" mode (design x profile)

use super::demod_x::Demodulator as DemodX;
use super::fx::{self, DescOpts, DetOpts, QuadOpts};
use super::scene::{shoot, Disp, Shot};
use super::{build_scene, profile_named, render, truth_corners, Args, Frame};
use photon_codec::PixelOrder;
use photon_decoder::geom::Homography;
use photon_decoder::sample::Sampler;
use photon_fec::ReedSolomon;
use photon_protocol::{geometry as g, DESCRIPTOR_CODED_LEN, DESCRIPTOR_LEN, DESCRIPTOR_PARITY};
use std::time::Instant;

#[derive(Clone, Copy)]
pub struct Variant {
    pub name: &'static str,
    pub det: DetOpts,
    pub quad: QuadOpts,
    pub desc: DescOpts,
}

pub fn variants() -> Vec<Variant> {
    let (d, q, e) = (DetOpts::orig(), QuadOpts::orig(), DescOpts::orig());
    let v = |name, det, quad, desc| Variant { name, det, quad, desc };
    let qplus = QuadOpts { n_max: 40, top: 60, ..q };
    let qcons = QuadOpts { n_max: 40, top: 60, consistent: true, ..q };
    let p = DetOpts { ratio: 1, ..d };
    let pall = DetOpts { ratio: 1, cols: true, refine: 1, ..d };
    let el = DescOpts { thr: 1, ..e };
    let ep = DescOpts { point: true, ..e };
    let epl = DescOpts { point: true, thr: 1, ..e };
    let pd = DetOpts { dual: true, ..p };
    vec![
        v("orig", d, q, e),
        v("fullres", DetOpts { max_w: 4096, ..d }, q, e),
        v("meanthr", DetOpts { thr: 1, ..d }, q, e),
        v("cols", DetOpts { cols: true, ..d }, q, e),
        v("quads+", d, qplus, e),
        v("dpoint", d, q, ep),
        v("pitch", p, q, e),
        v("p+refloc", DetOpts { refine: 1, ..p }, q, e),
        v("p+dloc", p, q, el),
        v("p+dpoint", p, q, ep),
        v("p+dual", pd, qcons, e),
        v("p+dual+dpt", pd, qcons, ep),
        v("FIX", pd, qcons, epl),
        v("FIX+rc", DetOpts { dual: true, ..pall }, qcons, epl),
        v("FIX+full", DetOpts { max_w: 4096, ..pd }, qcons, epl),
        v("FIX+diag", DetOpts { diag: true, ..pd }, qcons, epl),
        v("FIX+hits3", DetOpts { min_hits: 3, ..pd }, qcons, epl),
        v("FIX+tri", DetOpts { tri: true, ..pd }, qcons, epl),
        v("FIX2-diag", DetOpts { tri: true, wide: true, ..pd }, qcons, epl),
        v("FIX2", DetOpts { tri: true, wide: true, diag: true, ..pd }, qcons, epl),
    ]
}

/// The variant that was ported into the shipped decoder
/// (`photon-decoder/src/finder.rs`, `demod.rs`).
pub fn shipped_variant() -> Variant {
    *variants().iter().find(|v| v.name == "FIX2-diag").expect("variant")
}

/// (correct lock, false lock, all four true finders among the candidates)
pub fn try_lock(shot: &Shot, frame: &Frame, v: &Variant) -> (bool, bool, bool, f64, usize) {
    let l = &frame.layout;
    let view = shot.img.view();
    let s = Sampler::new(&view);
    let truth = truth_corners(shot, l, v.quad.fc as f64);
    let m = (shot.h.scale_at(l.width as f64 * 0.5, l.height as f64 * 0.5) * l.m as f64) as f32;
    let t0 = Instant::now();
    let (cands, _) = fx::detect_x(&s, &v.det);
    let found4 = truth.iter().all(|t| cands.iter().any(|c| (c.x - t[0]).abs() < 1.5 * m && (c.y - t[1]).abs() < 1.5 * m));
    let r = fx::lock_x(&s, &cands, &v.quad, &v.desc);
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    match r {
        Some((corners, d, _)) => {
            let err = (0..4).map(|i| (corners[i][0] - truth[i][0]).abs().max((corners[i][1] - truth[i][1]).abs())).fold(0f32, f32::max);
            // within 1.5 modules: usable lock (fiducial registration takes over);
            // a "false lock" is a decoded descriptor on a wrong quad or a wrong descriptor
            let ok = err < 1.5 * m.max(2.0) && d == l.desc;
            (ok, !ok && (err > 5.0 * m || d != l.desc), found4, ms, cands.len())
        }
        None => (false, false, found4, ms, cands.len()),
    }
}

fn part_a(a: &Args) {
    let cam = a.cam();
    let module: u8 = a.num("--module", 6);
    let seeds: u64 = a.num("--seeds", 20);
    let conds = a.list("--conds", &["sim_like", "clutter_bright", "fill40", "fill30", "glare", "blur3", "blur4", "over4x", "desk_good", "handheld", "handheld_bad", "dark_room"]);
    let frame = render(profile_named(a.get("--profile").unwrap_or("prototype"), module));
    let vs = variants();
    println!("# part a: lock rate % (4 true finders found %) per acquisition variant; camera {}x{}, module {} px, {} seeds", cam.0, cam.1, module, seeds);
    print!("{:<15}", "condition");
    for v in &vs {
        print!(" {:>10}", v.name);
    }
    println!();
    let mut ms = vec![0f64; vs.len()];
    let mut falses = vec![0usize; vs.len()];
    let mut ncand = vec![0usize; vs.len()];
    let mut total = 0usize;
    for cond in &conds {
        let mut ok = vec![0usize; vs.len()];
        let mut f4 = vec![0usize; vs.len()];
        for seed in 1..=seeds {
            let sc = build_scene(cond, seed, cam, &frame, false);
            let shot = shoot(&sc, &frame.disp);
            total += 1;
            for (i, v) in vs.iter().enumerate() {
                let (good, bad, found4, t, nc) = try_lock(&shot, &frame, v);
                ncand[i] += nc;
                ok[i] += good as usize;
                f4[i] += found4 as usize;
                falses[i] += bad as usize;
                ms[i] += t;
            }
        }
        print!("{:<15}", cond);
        for i in 0..vs.len() {
            print!(" {:>5.0}({:>3.0})", 100.0 * ok[i] as f64 / seeds as f64, 100.0 * f4[i] as f64 / seeds as f64);
        }
        println!();
    }
    print!("{:<15}", "ms/capture");
    for t in &ms {
        print!(" {:>10.1}", t / total as f64);
    }
    println!();
    print!("{:<15}", "avg candidates");
    for c in &ncand {
        print!(" {:>10.1}", *c as f64 / total as f64);
    }
    println!();
    print!("{:<15}", "false locks");
    for f in &falses {
        print!(" {:>10}", f);
    }
    println!();
}

/// Repaint the service strips / corners of a rendered frame:
/// finders scaled by `k` (7k-module pattern in a 9k box) and, if `cell > 0`,
/// the descriptor redrawn with `cell`-module cells centred in each strip.
pub fn redesign(frame: &Frame, k: u32, cell: f32) -> Disp {
    let l = &frame.layout;
    let (w, h, m) = (l.width as usize, l.height as usize, l.m as usize);
    let mut px = frame.px.clone();
    let mut rect = |x0: f32, y0: f32, x1: f32, y1: f32, v: u8| {
        let (xa, xb) = ((x0.round().max(0.0) as usize).min(w), (x1.round().max(0.0) as usize).min(w));
        let (ya, yb) = ((y0.round().max(0.0) as usize).min(h), (y1.round().max(0.0) as usize).min(h));
        for y in ya..yb {
            for p in px[(y * w + xa) * 4..(y * w + xb) * 4].chunks_exact_mut(4) {
                p.copy_from_slice(&[v, v, v, 255]);
            }
        }
    };
    let (wf, hf, mf) = (w as f32, h as f32, m as f32);
    let strip = g::STRIP as f32 * mf;
    if cell > 0.0 {
        rect(0.0, 0.0, wf, strip, 0);
        rect(0.0, hf - strip, wf, hf, 0);
        let mut coded = [0u8; DESCRIPTOR_CODED_LEN];
        coded[..DESCRIPTOR_LEN].copy_from_slice(&l.desc.to_bytes());
        let rs = ReedSolomon::new(DESCRIPTOR_PARITY);
        let (d, p) = coded.split_at_mut(DESCRIPTOR_LEN);
        rs.encode(d, p);
        for copy in 0..2 {
            for bit in 0..(g::DESC_COLS * g::DESC_ROWS) {
                if (coded[(bit / 8) as usize] >> (7 - bit % 8)) & 1 == 1 {
                    let (xm, ym) = fx::desc_cell_centre_custom(copy, bit % g::DESC_COLS, bit / g::DESC_COLS, cell);
                    let hc = cell as f64 * 0.5;
                    rect(((xm - hc) * m as f64) as f32, ((ym - hc) * m as f64) as f32, ((xm + hc) * m as f64) as f32, ((ym + hc) * m as f64) as f32, 255);
                }
            }
        }
    }
    let kf = k as f32 * mf;
    let fb = 9.0 * kf;
    for (fx0, fy0) in [(0.0, 0.0), (wf - fb, 0.0), (wf - fb, hf - fb), (0.0, hf - fb)] {
        rect(fx0, fy0, fx0 + fb, fy0 + fb, 255);
        rect(fx0 + kf, fy0 + kf, fx0 + 8.0 * kf, fy0 + 8.0 * kf, 0);
        rect(fx0 + 2.0 * kf, fy0 + 2.0 * kf, fx0 + 7.0 * kf, fy0 + 7.0 * kf, 255);
        rect(fx0 + 3.0 * kf, fy0 + 3.0 * kf, fx0 + 6.0 * kf, fy0 + 6.0 * kf, 0);
    }
    Disp::from_pixels(&px, w, h, PixelOrder::Bgra)
}

fn part_b(a: &Args) {
    let cam = a.cam();
    let module: u8 = a.num("--module", 6);
    let seeds: u64 = a.num("--seeds", 20);
    let conds = a.list("--conds", &["sim_like", "fill40", "fill30", "glare", "blur3", "blur4", "over4x", "desk_good", "handheld", "handheld_bad", "dark_room"]);
    let frame = render(profile_named(a.get("--profile").unwrap_or("prototype"), module));
    // (name, finder scale, descriptor cell (0 = shipped), white border modules)
    let designs: [(&str, u32, f32, f32); 8] = [
        ("shipped", 1, 0.0, 0.0),
        ("border4w", 1, 0.0, 4.0),
        ("desc2x", 1, 2.0, 0.0),
        ("find2x", 2, 1.0, 0.0),
        ("find2x+d2", 2, 2.0, 0.0),
        ("find3x", 3, 1.0, 0.0),
        ("find3x+d2", 3, 2.0, 0.0),
        ("f3+d2+bord", 3, 2.0, 4.0),
    ];
    let all = variants();
    let pick = |n: &str| *all.iter().find(|v| v.name == n).unwrap();
    println!("# part b: lock rate % per frame design, with the shipped acquisition (orig) and with the acquisition fixes (FIX = pitch ratio + dual threshold + quad consistency + point/local descriptor read)");
    println!("# camera {}x{}, module {} px, {} seeds. Tile data under enlarged finders is overwritten: lock only.", cam.0, cam.1, module, seeds);
    print!("{:<15}", "condition");
    for d in &designs {
        print!(" {:>13}", d.0);
    }
    println!("   orig/FIX(4 finders found with FIX)");
    let disps: Vec<Disp> = designs.iter().map(|d| if d.1 == 1 && d.2 == 0.0 { redesign(&frame, 1, 0.0) } else { redesign(&frame, d.1, d.2) }).collect();
    for cond in &conds {
        let mut ok = vec![[0usize; 3]; designs.len()];
        for seed in 1..=seeds {
            for (di, d) in designs.iter().enumerate() {
                let mut sc = build_scene(cond, seed, cam, &frame, false);
                if d.3 > 0.0 {
                    sc.margin_x = d.3 * module as f32;
                    sc.margin_y = d.3 * module as f32;
                    sc.margin_lum = 1.0;
                }
                let shot = shoot(&sc, &disps[di]);
                for (vi, vn) in ["orig", "FIX"].iter().enumerate() {
                    let mut v = pick(vn);
                    v.quad.fc = 4.5 * d.1 as f32;
                    v.quad.fscale = d.1 as f32;
                    v.desc.fc = v.quad.fc;
                    v.desc.cell = d.2;
                    let r = try_lock(&shot, &frame, &v);
                    ok[di][vi] += r.0 as usize;
                    if vi == 1 {
                        ok[di][2] += r.2 as usize;
                    }
                }
            }
        }
        print!("{:<15}", cond);
        for o in &ok {
            print!(" {:>13}", format!("{:.0}/{:.0}({:.0})", 100.0 * o[0] as f64 / seeds as f64, 100.0 * o[1] as f64 / seeds as f64, 100.0 * o[2] as f64 / seeds as f64));
        }
        println!();
    }
}

fn part_c(a: &Args) {
    let cam = a.cam();
    let module: u8 = a.num("--module", 6);
    let seeds: u64 = a.num("--seeds", 20);
    let conds = a.list("--conds", &["sim_like", "fill50", "fill40", "fill30", "blur2", "blur3", "blur4", "over2x", "over4x", "glare", "moire", "desk_good", "handheld", "handheld_bad", "dark_room"]);
    let profiles = a.list("--profiles", &["prototype", "robust", "bin6", "bin8", "bin12", "rgb8c8"]);
    println!("# part c: demodulation with a PERFECT lock (ground-truth finder centres + descriptor forced into a copy of demod.rs)");
    println!("# per profile: fiducials ok % / registration aborts % / tiles ok %.  camera {}x{}, module {} px, {} seeds", cam.0, cam.1, module, seeds);
    let frames: Vec<Frame> = profiles.iter().map(|p| render(profile_named(p, module))).collect();
    print!("{:<15} {:>5}", "condition", "px/m");
    for (p, f) in profiles.iter().zip(&frames) {
        print!(" {:>16}", format!("{}({}t)", p, f.layout.tiles.len()));
    }
    println!();
    for cond in &conds {
        let mut cells = Vec::new();
        let mut pxm = 0.0;
        for frame in &frames {
            let l = &frame.layout;
            let (mut fid, mut abort, mut tiles) = (0f64, 0usize, 0f64);
            for seed in 1..=seeds {
                let sc = build_scene(cond, seed, cam, frame, false);
                let shot = shoot(&sc, &frame.disp);
                pxm += shot.h.scale_at(l.width as f64 * 0.5, l.height as f64 * 0.5) * l.m as f64;
                let mut dem = DemodX::default();
                dem.forced = Some((truth_corners(&shot, l, 4.5), l.desc));
                let r = dem.process(&shot.img.view());
                fid += r.fiducials_ok as f64 / r.fiducials_total.max(1) as f64;
                abort += (r.fiducials_ok * 3 < r.fiducials_total) as usize;
                tiles += r.tiles_ok as f64 / r.tiles_total.max(1) as f64;
            }
            let n = seeds as f64;
            cells.push(format!("{:.0}/{:.0}/{:.0}", 100.0 * fid / n, 100.0 * abort as f64 / n, 100.0 * tiles / n));
        }
        print!("{:<15} {:>5.1}", cond, pxm / (seeds as usize * frames.len()) as f64);
        for c in cells {
            print!(" {:>16}", c);
        }
        println!();
    }
    println!("# payload per frame: {}", profiles.iter().zip(&frames).map(|(p, f)| format!("{} {} B", p, f.layout.payload_bytes_per_frame())).collect::<Vec<_>>().join(", "));
}

/// Three-finder lock: the fourth finder centre is completed as a
/// parallelogram from the other three (ground truth), then the copy of
/// demod.rs runs with that forced lock. Shows whether fiducial registration
/// can absorb the error, i.e. whether "3 of 4 finders" is a viable fallback.
fn part_d(a: &Args) {
    let cam = a.cam();
    let module: u8 = a.num("--module", 6);
    let seeds: u64 = a.num("--seeds", 20);
    let conds = a.list("--conds", &["sim_like", "crop1", "glare", "keystone", "desk_good", "handheld"]);
    let profiles = a.list("--profiles", &["prototype", "bin8", "bin12"]);
    println!("# part d: forced lock from 3 true finders + parallelogram-completed 4th: 4th-corner error (modules) | fiducials ok % / tiles ok %");
    println!("# camera {}x{}, module {} px, {} seeds", cam.0, cam.1, module, seeds);
    let frames: Vec<Frame> = profiles.iter().map(|p| render(profile_named(p, module))).collect();
    print!("{:<15} {:>8}", "condition", "err(mod)");
    for p in &profiles {
        print!(" {:>22}", p);
    }
    println!("   (shipped registration > grown from the 3 real finders)");
    for cond in &conds {
        let mut cells = Vec::new();
        let mut err = 0f64;
        for frame in &frames {
            let l = &frame.layout;
            let (mut fid, mut tiles, mut fid2, mut tiles2) = (0f64, 0f64, 0f64, 0f64);
            for seed in 1..=seeds {
                let sc = build_scene(cond, seed, cam, frame, false);
                let shot = shoot(&sc, &frame.disp);
                let t = truth_corners(&shot, l, 4.5);
                // drop the finder that is outside the picture, else a pseudo-random one
                let (cw, ch) = (sc.cam_w as f32, sc.cam_h as f32);
                let k = (0..4).find(|&i| t[i][0] < 0.0 || t[i][1] < 0.0 || t[i][0] >= cw || t[i][1] >= ch).unwrap_or((seed % 4) as usize);
                let (p1, p2, p3) = (t[(k + 1) % 4], t[(k + 2) % 4], t[(k + 3) % 4]);
                let mut c = t;
                c[k] = [p1[0] + p3[0] - p2[0], p1[1] + p3[1] - p2[1]];
                let m = shot.h.scale_at(l.width as f64 * 0.5, l.height as f64 * 0.5) * l.m as f64;
                err += (((c[k][0] - t[k][0]).powi(2) + (c[k][1] - t[k][1]).powi(2)).sqrt() as f64) / m;
                let mut dem = DemodX::default();
                dem.forced = Some((c, l.desc));
                let r = dem.process(&shot.img.view());
                fid += r.fiducials_ok as f64 / r.fiducials_total.max(1) as f64;
                tiles += r.tiles_ok as f64 / r.tiles_total.max(1) as f64;
                // with the registration fix: grow from the three real finders
                let mut dem = DemodX::default();
                dem.forced = Some((c, l.desc));
                dem.x.grow = true;
                dem.x.drop_corner = Some(k);
                let r = dem.process(&shot.img.view());
                fid2 += r.fiducials_ok as f64 / r.fiducials_total.max(1) as f64;
                tiles2 += r.tiles_ok as f64 / r.tiles_total.max(1) as f64;
            }
            let n = seeds as f64;
            cells.push(format!("{:.0}/{:.0} > {:.0}/{:.0}", 100.0 * fid / n, 100.0 * tiles / n, 100.0 * fid2 / n, 100.0 * tiles2 / n));
        }
        print!("{:<15} {:>8.1}", cond, err / (seeds as usize * frames.len()) as f64);
        for c in cells {
            print!(" {:>22}", c);
        }
        println!();
    }
}

/// End-to-end mock-up of a "must work" mode: frame design (finder scale,
/// descriptor cell) x profile, acquired with the FIX variant of the copied
/// acquisition code, demodulated by the copy of demod.rs through the lock it
/// found. Tiles under the enlarged finders are overwritten in this mock-up
/// and count as failures, so the tile numbers are slightly pessimistic.
fn part_e(a: &Args) {
    let cam = a.cam();
    let module: u8 = a.num("--module", 6);
    let seeds: u64 = a.num("--seeds", 20);
    let conds = a.list("--conds", &["sim_like", "fill50", "fill40", "fill30", "keystone", "rot90", "blur2", "blur3", "blur4", "motion8", "over4x", "glare", "desk_good", "handheld", "handheld_bad", "dark_room"]);
    let profiles = a.list("--profiles", &["prototype", "bin8", "bin12"]);
    let designs: [(&str, u32, f32); 3] = [("shipped", 1, 0.0), ("f2+d2", 2, 2.0), ("f3+d2", 3, 2.0)];
    let fix = *variants().iter().find(|v| v.name == a.get("--variant").unwrap_or("FIX2-diag")).expect("variant");
    println!("# part e: end to end with acquisition variant {}: LOCK % / tiles ok % of all captures (lock failures count as 0)", fix.name);
    println!("# camera {}x{}, module {} px, {} seeds; columns = design:profile", cam.0, cam.1, module, seeds);
    let frames: Vec<Frame> = profiles.iter().map(|p| render(profile_named(p, module))).collect();
    print!("{:<13}", "condition");
    for d in &designs {
        for p in &profiles {
            print!(" {:>15}", format!("{}:{}", d.0, p));
        }
    }
    println!();
    for cond in &conds {
        print!("{:<13}", cond);
        for d in &designs {
            for frame in &frames {
                let l = &frame.layout;
                let disp = redesign(frame, d.1, d.2);
                let (mut locks, mut tiles) = (0usize, 0f64);
                for seed in 1..=seeds {
                    let sc = build_scene(cond, seed, cam, frame, false);
                    let shot = shoot(&sc, &disp);
                    let mut v = fix;
                    v.quad.fc = 4.5 * d.1 as f32;
                    v.quad.fscale = d.1 as f32;
                    v.desc.cell = d.2;
                    let view = shot.img.view();
                    let s = Sampler::new(&view);
                    let (cands, _) = fx::detect_x(&s, &v.det);
                    let Some((corners, desc, _)) = fx::lock_x(&s, &cands, &v.quad, &v.desc) else { continue };
                    if desc != l.desc {
                        continue;
                    }
                    locks += 1;
                    // finder centres of the shipped layout, through the homography of the lock
                    let dst: Vec<[f64; 2]> = corners.iter().map(|c| [c[0] as f64, c[1] as f64]).collect();
                    let Some(hb) = Homography::fit(&fx::corner_modules(v.quad.fc as f64), &dst) else { continue };
                    let std = fx::corner_modules(4.5).map(|p| {
                        let (u, w) = hb.apply(p[0], p[1]);
                        [u as f32, w as f32]
                    });
                    let mut dem = DemodX::default();
                    dem.forced = Some((std, desc));
                    let r = dem.process(&view);
                    tiles += r.tiles_ok as f64 / r.tiles_total.max(1) as f64;
                }
                let n = seeds as f64;
                print!(" {:>15}", format!("{:.0}/{:.0}", 100.0 * locks as f64 / n, 100.0 * tiles / n));
            }
        }
        println!();
    }
    println!("# payload per frame: {}", profiles.iter().zip(&frames).map(|(p, f)| format!("{} {} B ({} tiles)", p, f.layout.payload_bytes_per_frame(), f.layout.tiles.len())).collect::<Vec<_>>().join(", "));
}

pub fn cmd_fixes(a: &Args) {
    let part = a.get("--part").unwrap_or("abcde").to_string();
    if part.contains('a') {
        part_a(a);
    }
    if part.contains('b') {
        part_b(a);
    }
    if part.contains('c') {
        part_c(a);
    }
    if part.contains('d') {
        part_d(a);
    }
    if part.contains('e') {
        part_e(a);
    }
}
