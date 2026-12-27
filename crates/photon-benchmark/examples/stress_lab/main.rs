//! Stress lab: realistic scenes for the PhotonBridge decoder, stage-by-stage
//! failure attribution, and before/after measurements of candidate fixes.
//! `fx.rs` and `demod_x.rs` are instrumented copies of the acquisition code
//! and of `demod.rs` with switches for each fix hypothesis. The shipped
//! decoder now contains the `FIX2-diag` variant (edge-pitch ratio test, four
//! pooled threshold passes, quad consistency, point-sampled descriptor);
//! `matrix` drives the shipped decoder and `selfcheck` checks that the
//! `FIX2-diag` copy and the shipped code agree (the shipped lock tries the
//! block-threshold candidates alone before the pooled ones). `fixes --part a` still has
//! the pre-fix behaviour as variant `orig`.
//!
//!   cargo run --release -p photon-benchmark --example stress_lab -- selfcheck
//!   cargo run --release -p photon-benchmark --example stress_lab -- matrix --cam 1080
//!   cargo run --release -p photon-benchmark --example stress_lab -- matrix --cam 4k --module 9 --conds combo
//!   cargo run --release -p photon-benchmark --example stress_lab -- fixes --part a --cam 1080 --conds all
//!   cargo run --release -p photon-benchmark --example stress_lab -- fixes --part bcde --cam 1080
//!   cargo run --release -p photon-benchmark --example stress_lab -- dump --cam 1080 --cond fill50 --seed 1 --out /tmp/x.png
//!
//! matrix : shipped decoder, per condition x profile: finder stage reached,
//!          quad, descriptor, lock, fiducials, tiles, first failing stage
//! fixes a: acquisition variants (lock rate before/after) on the shipped frame
//!       b: frame-design variants (bigger finders, coarser descriptor, border)
//!       c: demodulation given a perfect lock, per profile / cell size
//!       d: lock from three finders
//!       e: end-to-end mock-up of a "must work" mode
//! dump   : one capture as PNG + binarised rows through the true finders
//! time   : cold-acquisition cost of the shipped decoder (detect / quads / whole frame)
//!
//! Common flags: --cam 4k|1080  --module 6|9  --seeds N  --conds all|single|combo|a,b,c
//!               --profiles prototype,robust,balanced,bin8,bin12,bin2m  --tsv FILE
//!               --no-oracle  --panel-margin  (fixes: --part abcde  --variant NAME)

mod demod_x;
mod fx;
mod scene;

use fx::DetOpts;
use photon_benchmark::sim::write_png;
use photon_codec::{FrameLayout, PixelOrder, Profile};
use photon_decoder::finder::{self, Candidate};
use photon_decoder::geom::Homography;
use photon_decoder::sample::Sampler;
use photon_decoder::Demodulator;
use photon_protocol::{geometry as g, Modulation};
use photon_renderer::{TxOptions, TxSession};
use scene::{shoot, Disp, Rng, Scene, Shot, Tone};
use std::collections::HashMap;
use std::io::Write;
use std::sync::Arc;

// ---------------------------------------------------------------- conditions

#[derive(Clone, Copy, Debug)]
pub struct Geo {
    pub fill: (f32, f32),
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub rot90: bool,
    /// Push one finder out of the picture.
    pub crop: bool,
    /// Random off-centre placement.
    pub wander: bool,
}

const SMALL: Geo = Geo { fill: (0.9, 0.9), yaw: 2.0, pitch: 1.5, roll: 0.7, rot90: false, crop: false, wander: false };

pub const SINGLE: &[&str] = &[
    "sim_like", "clutter_dim", "clutter_bright", "bezel_silver", "fill70", "fill50", "fill40", "fill30", "keystone", "rot90", "crop1",
    "sharpen", "sharpen_hard", "nr", "tone", "ltm", "over2x", "over4x", "under", "ae_dark_f50", "chroma_video", "moire", "veil_black",
    "glare", "blur2", "blur3", "blur4", "motion4", "motion8",
];
pub const COMBO: &[&str] = &["desk_good", "handheld", "handheld_bad", "dark_room"];

fn isp_typical(sc: &mut Scene, k: f32) {
    sc.sharpen = 0.8 * k;
    sc.nr = 0.5 * k;
    sc.tone = Tone { s: 0.35 * k.min(1.5), lift: 0.02 * k, shoulder: 0.3 * k };
    sc.chroma_shift = 0.4 * k;
    sc.read_noise = 0.004 * k;
    sc.shot_noise = 0.0005 * k;
}

/// Configure `sc` / `geo` for condition `name`. Returns false if unknown.
fn condition(name: &str, sc: &mut Scene, geo: &mut Geo, rng: &mut Rng) -> bool {
    *geo = SMALL;
    let room = |sc: &mut Scene, rng: &mut Rng, clutter: u8| {
        sc.clutter = clutter;
        sc.keyboard = true;
        let silver = rng.chance(0.5);
        sc.bezel = rng.r(10.0, 50.0);
        sc.bezel_lum = if silver { rng.r(0.25, 0.6) } else { rng.r(0.01, 0.05) } * if clutter >= 2 { 1.0 } else { 0.15 };
    };
    match name {
        "sim_like" => {}
        "clutter_dim" => room(sc, rng, 1),
        "clutter_bright" => room(sc, rng, 2),
        "bezel_silver" => {
            sc.bezel = 30.0;
            sc.bezel_lum = 0.5;
            sc.keyboard = true;
            sc.clutter = 0;
        }
        "fill70" => geo.fill = (0.7, 0.7),
        "fill50" => geo.fill = (0.5, 0.5),
        "fill40" => geo.fill = (0.4, 0.4),
        "fill30" => geo.fill = (0.3, 0.3),
        "keystone" => {
            *geo = Geo { fill: (0.7, 0.7), yaw: 20.0, pitch: 12.0, roll: 5.0, wander: true, ..SMALL };
        }
        "rot90" => {
            *geo = Geo { fill: (0.5, 0.5), rot90: true, roll: 3.0, ..SMALL };
        }
        "crop1" => {
            *geo = Geo { fill: (0.85, 0.85), roll: 6.0, crop: true, ..SMALL };
        }
        "sharpen" => sc.sharpen = 1.0,
        "sharpen_hard" => {
            sc.sharpen = 2.5;
            sc.sharpen_sigma = 1.6;
        }
        "nr" => {
            sc.nr = 2.0;
            sc.read_noise = 0.01;
            sc.shot_noise = 0.002;
        }
        "tone" => sc.tone = Tone { s: 0.7, lift: 0.08, shoulder: 0.8 },
        "ltm" => {
            sc.ltm = 0.5;
            sc.tone = Tone { s: 0.3, lift: 0.03, shoulder: 0.4 };
        }
        "over2x" => sc.white = 2.0,
        "over4x" => sc.white = 4.0,
        "under" => sc.white = 0.12,
        "ae_dark_f50" => {
            geo.fill = (0.5, 0.5);
            room(sc, rng, 1);
            sc.ae_mean = 0.18;
        }
        "chroma_video" => {
            sc.chroma_shift = 1.0;
            sc.video_range = true;
        }
        "moire" => sc.moire = 0.3,
        "veil_black" => {
            sc.veil = 0.08;
            sc.black_level = 0.08;
        }
        "glare" => {
            sc.glare_blob = 0.8;
            sc.glare_grad = 0.2;
        }
        "blur2" => sc.blur = 2.0,
        "blur3" => sc.blur = 3.0,
        "blur4" => sc.blur = 4.0,
        "motion4" => sc.motion = 4.0,
        "motion8" => sc.motion = 8.0,
        // --- realistic combinations -------------------------------------
        "desk_good" => {
            // phone on a stand in an office, screen fills most of the view
            *geo = Geo { fill: (0.7, 0.85), yaw: 8.0, pitch: 6.0, roll: 3.0, wander: true, ..SMALL };
            room(sc, rng, 2);
            isp_typical(sc, 1.0);
            sc.blur = rng.r(1.0, 1.5);
            sc.ae_mean = 0.18;
            sc.moire = 0.1;
            sc.veil = 0.03;
            sc.black_level = 0.03;
            sc.glare_grad = 0.05;
        }
        "handheld" => {
            *geo = Geo { fill: (0.45, 0.7), yaw: 12.0, pitch: 8.0, roll: 4.0, wander: true, ..SMALL };
            let lvl = if rng.chance(0.6) { 2 } else { 1 };
            room(sc, rng, lvl);
            isp_typical(sc, 1.3);
            sc.ltm = 0.25;
            sc.blur = rng.r(1.3, 2.2);
            sc.motion = rng.r(0.0, 3.0);
            sc.ae_mean = 0.18;
            sc.moire = 0.15;
            sc.veil = 0.05;
            sc.black_level = 0.05;
            sc.glare_grad = 0.1;
            sc.glare_blob = if rng.chance(0.5) { rng.r(0.1, 0.5) } else { 0.0 };
        }
        "handheld_bad" => {
            *geo = Geo { fill: (0.33, 0.5), yaw: 18.0, pitch: 12.0, roll: 6.0, wander: true, ..SMALL };
            let lvl = if rng.chance(0.6) { 2 } else { 1 };
            room(sc, rng, lvl);
            isp_typical(sc, 1.6);
            sc.ltm = 0.4;
            sc.blur = rng.r(2.0, 3.0);
            sc.motion = rng.r(1.0, 5.0);
            sc.ae_mean = 0.18;
            sc.moire = 0.2;
            sc.veil = 0.08;
            sc.black_level = 0.08;
            sc.glare_grad = 0.15;
            sc.glare_blob = rng.r(0.2, 0.8);
        }
        "dark_room" => {
            // lights off: auto-exposure lifts the room and clips the screen
            *geo = Geo { fill: (0.45, 0.7), yaw: 10.0, pitch: 8.0, roll: 4.0, wander: true, ..SMALL };
            room(sc, rng, 1);
            isp_typical(sc, 1.5);
            sc.blur = rng.r(1.2, 2.0);
            sc.ae_mean = 0.18;
            sc.moire = 0.1;
            sc.veil = 0.06;
            sc.black_level = 0.02;
        }
        _ => return false,
    }
    true
}

/// Finder centres in frame pixels: TL, TR, BR, BL.
fn finder_px(l: &FrameLayout, fc: f64) -> [[f64; 2]; 4] {
    let m = l.m as f64;
    fx::corner_modules(fc).map(|p| [p[0] * m, p[1] * m])
}

/// Draw the geometry for one seed: angles, then a placement that keeps every
/// finder (or all but one, for `crop`) inside the picture.
fn place(sc: &mut Scene, geo: &Geo, l: &FrameLayout, rng: &mut Rng) {
    for _ in 0..200 {
        sc.fill = rng.r(geo.fill.0, geo.fill.1);
        sc.yaw = rng.sym(geo.yaw);
        sc.pitch = rng.sym(geo.pitch);
        sc.roll = rng.sym(geo.roll) + if geo.rot90 { if rng.chance(0.5) { 90.0 } else { -90.0 } } else { 0.0 };
        if geo.crop && sc.roll.abs() < 3.0 {
            continue;
        }
        (sc.off_x, sc.off_y) = (0.0, 0.0);
        let (h, _) = scene::make_h(sc, l.width as f64, l.height as f64);
        let fb = g::FINDER_BOX as f64 * l.m as f64;
        let (w, hh) = (l.width as f64, l.height as f64);
        // bounding box of the four finder boxes
        let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        let mut ymin_corner = [(0.0, f64::MAX); 2];
        for (i, (cx, cy)) in [(0.0, 0.0), (w - fb, 0.0), (w - fb, hh - fb), (0.0, hh - fb)].into_iter().enumerate() {
            for (dx, dy) in [(0.0, 0.0), (fb, 0.0), (fb, fb), (0.0, fb)] {
                let (u, v) = h.apply(cx + dx, cy + dy);
                x0 = x0.min(u);
                x1 = x1.max(u);
                y0 = y0.min(v);
                y1 = y1.max(v);
            }
            let (u, v) = h.apply(cx + fb * 0.5, cy + fb * 0.5);
            let _ = (i, u);
            // track the two top-most finder centres (for crop)
            if v < ymin_corner[0].1 {
                ymin_corner[1] = ymin_corner[0];
                ymin_corner[0] = (u, v);
            } else if v < ymin_corner[1].1 {
                ymin_corner[1] = (u, v);
            }
        }
        let (cw, ch) = (sc.cam_w as f64, sc.cam_h as f64);
        let pad = 0.012 * cw;
        if geo.crop {
            // shift up so the top-most finder centre is 1.5 modules outside and
            // the next one stays fully visible
            let mcam = h.scale_at(w * 0.5, hh * 0.5) * l.m as f64;
            let dy = -ymin_corner[0].1 - 1.5 * mcam;
            if ymin_corner[1].1 + dy < 6.0 * mcam || y1 + dy > ch - pad || x0 < pad || x1 > cw - pad {
                continue;
            }
            sc.off_y = (dy / ch) as f32;
            return;
        }
        let (slack_x0, slack_x1) = (pad - x0, cw - pad - x1);
        let (slack_y0, slack_y1) = (pad - y0, ch - pad - y1);
        if slack_x0 > slack_x1 || slack_y0 > slack_y1 {
            continue; // does not fit at this fill/angle: redraw
        }
        if geo.wander {
            sc.off_x = (rng.r(slack_x0 as f32, slack_x1 as f32) as f64 / cw) as f32;
            sc.off_y = (rng.r(slack_y0 as f32, slack_y1 as f32) as f64 / ch) as f32;
        } else {
            sc.off_x = (((slack_x0 + slack_x1) * 0.5 + rng.sym(0.004) as f64 * cw).clamp(slack_x0, slack_x1) / cw) as f32;
            sc.off_y = (((slack_y0 + slack_y1) * 0.5 + rng.sym(0.004) as f64 * ch).clamp(slack_y0, slack_y1) / ch) as f32;
        }
        return;
    }
    panic!("no placement found for {geo:?}");
}

// ---------------------------------------------------------------- frames

pub struct Frame {
    pub layout: Arc<FrameLayout>,
    pub disp: Disp,
    /// Rendered BGRA pixels (kept so that design variants can repaint them).
    pub px: Vec<u8>,
}

fn profile_named(name: &str, module: u8) -> Profile {
    match name {
        "bin8" => Profile::custom(module, 8, Modulation::Binary, 32),
        "bin12" => Profile::custom(module, 12, Modulation::Binary, 32),
        "bin6" => Profile::custom(module, 6, Modulation::Binary, 32),
        // cell size tied to the module (i.e. to the frame, not to the panel's pixel pitch)
        "bin2m" => Profile::custom(module, 2 * module, Modulation::Binary, 32),
        "bin1.5m" => Profile::custom(module, module * 3 / 2, Modulation::Binary, 32),
        "rgb8c8" => Profile::custom(module, 8, Modulation::Rgb8, 32),
        n => Profile { module_px: module, ..Profile::by_name(n).unwrap_or_else(|| panic!("unknown profile {n}")) },
    }
}

fn render(profile: Profile) -> Frame {
    let tx = TxSession::test_pattern(&TxOptions { profile, session_id: Some(1), ..Default::default() }).expect("session");
    let l = tx.layout().clone();
    let (w, h) = (l.width as usize, l.height as usize);
    let mut px = vec![0u8; w * h * 4];
    tx.render(3, &mut tx.scratch(), &mut px, w * 4);
    Frame { layout: l, disp: Disp::from_pixels(&px, w, h, PixelOrder::Bgra), px }
}

// ---------------------------------------------------------------- diagnosis

#[derive(Default, Clone, Debug)]
pub struct Diag {
    pub cands: usize,
    pub false_cands: usize,
    /// Per true finder: 0 = no scan hit, 1 = scan hit, 2 = cluster with >= 2 hits, 3 = refined candidate.
    pub stage: [u8; 4],
    pub quad_rank: Option<usize>,
    pub desc_truth: bool,
    pub locked: bool,
    pub false_lock: bool,
    pub fid: (usize, usize),
    pub tiles: (usize, usize),
    pub oracle: Option<(bool, usize, usize, usize, usize)>,
    pub module_cam: f32,
    pub gain: f32,
}

fn truth_corners(shot: &Shot, l: &FrameLayout, fc: f64) -> [[f32; 2]; 4] {
    finder_px(l, fc).map(|p| {
        let (u, v) = shot.h.apply(p[0], p[1]);
        [u as f32, v as f32]
    })
}

fn near(c: &Candidate, t: &[f32; 2], r: f32) -> bool {
    (c.x - t[0]).abs() < r && (c.y - t[1]).abs() < r
}

fn true_quad_rank(quads: &[[Candidate; 4]], truth: &[[f32; 2]; 4], m: f32) -> Option<usize> {
    quads.iter().position(|q| truth.iter().all(|t| q.iter().any(|c| near(c, t, 1.5 * m))))
}

fn diagnose(shot: &Shot, l: &FrameLayout, clean: Option<&dyn Fn() -> Shot>) -> Diag {
    let mut d = Diag { gain: shot.gain, ..Default::default() };
    let view = shot.img.view();
    let s = Sampler::new(&view);
    let truth = truth_corners(shot, l, 4.5);
    let m = (shot.h.scale_at(l.width as f64 * 0.5, l.height as f64 * 0.5) * l.m as f64) as f32;
    d.module_cam = m;
    let cands = finder::detect(&s);
    let shipped = fixes::shipped_variant();
    let (_, tr) = fx::detect_x(&s, &shipped.det);
    d.cands = cands.len();
    for (i, t) in truth.iter().enumerate() {
        d.stage[i] = if cands.iter().any(|c| near(c, t, 1.5 * m)) {
            3
        } else if tr.clusters.iter().any(|c| near(c, t, 2.0 * m)) {
            2
        } else if tr.raw.iter().any(|&(x, y, _)| (x - t[0]).abs() < 2.0 * m && (y - t[1]).abs() < 2.0 * m) {
            1
        } else {
            0
        };
    }
    d.false_cands = cands.iter().filter(|c| !truth.iter().any(|t| near(c, t, 1.5 * m))).count();
    d.quad_rank = true_quad_rank(&finder::quads(&cands), &truth, m);
    let dst: Vec<[f64; 2]> = truth.iter().map(|c| [c[0] as f64, c[1] as f64]).collect();
    if let Some(h) = Homography::fit(&fx::corner_modules(4.5), &dst) {
        d.desc_truth = fx::read_descriptor_x(&s, &h, &shipped.desc).is_some();
    }
    let r = Demodulator::default().process(&view);
    d.locked = r.locked;
    if r.locked {
        d.false_lock = (0..4).any(|i| (r.corners[i][0] - truth[i][0]).abs() > 2.0 * m || (r.corners[i][1] - truth[i][1]).abs() > 2.0 * m)
            || r.descriptor != Some(l.desc);
        d.fid = (r.fiducials_ok, r.fiducials_total);
        d.tiles = (r.tiles_ok, r.tiles_total);
    } else if let Some(clean) = clean {
        // oracle: seed the tracker on a clean capture with identical geometry,
        // then demodulate the stressed capture ("what if acquisition worked?")
        let c = clean();
        let mut dem = Demodulator::default();
        let r0 = dem.process(&c.img.view());
        if r0.locked {
            let r = dem.process(&view);
            d.oracle = Some((r.locked && r.tracked, r.fiducials_ok, r.fiducials_total, r.tiles_ok, l.tiles.len()));
        }
    }
    d
}

#[derive(Default)]
struct Agg {
    n: usize,
    cands: usize,
    false_c: usize,
    stage: [usize; 4],
    found4: usize,
    quad: usize,
    desc_truth: usize,
    lock: usize,
    false_lock: usize,
    fid: f64,
    reg_ok: usize,
    tiles_lock: f64,
    tiles_e2e: f64,
    orc_n: usize,
    orc_lock: usize,
    orc_tiles: f64,
    died: [usize; 6],
    module: f64,
    gain: f64,
}

impl Agg {
    fn add(&mut self, d: &Diag) {
        self.n += 1;
        self.cands += d.cands;
        self.false_c += d.false_cands;
        for s in d.stage {
            self.stage[s as usize] += 1;
        }
        let found4 = d.stage.iter().all(|s| *s == 3);
        self.found4 += found4 as usize;
        self.quad += d.quad_rank.is_some() as usize;
        self.desc_truth += d.desc_truth as usize;
        self.module += d.module_cam as f64;
        self.gain += d.gain as f64;
        let good_lock = d.locked && !d.false_lock;
        self.lock += good_lock as usize;
        self.false_lock += (d.locked && d.false_lock) as usize;
        let mut tile_frac = 0.0;
        let mut reg = false;
        if good_lock {
            reg = d.fid.0 * 3 >= d.fid.1 && d.fid.1 > 0;
            self.fid += d.fid.0 as f64 / d.fid.1.max(1) as f64;
            self.reg_ok += reg as usize;
            tile_frac = d.tiles.0 as f64 / d.tiles.1.max(1) as f64;
            self.tiles_lock += tile_frac;
            self.tiles_e2e += tile_frac;
        }
        if let Some((lk, _, _, tok, tt)) = d.oracle {
            self.orc_n += 1;
            self.orc_lock += lk as usize;
            if lk {
                self.orc_tiles += tok as f64 / tt.max(1) as f64;
            }
        }
        let died = if !found4 && !good_lock {
            0
        } else if d.quad_rank.is_none() && !good_lock {
            1
        } else if !good_lock {
            2
        } else if !reg {
            3
        } else if tile_frac < 0.5 {
            4
        } else {
            5
        };
        self.died[died] += 1;
    }
}

fn pct(a: usize, b: usize) -> String {
    if b == 0 { "  -".into() } else { format!("{:3.0}", 100.0 * a as f64 / b as f64) }
}
fn pctf(a: f64, b: usize) -> String {
    if b == 0 { "  -".into() } else { format!("{:3.0}", 100.0 * a / b as f64) }
}

// ---------------------------------------------------------------- CLI

struct Args(Vec<String>);
impl Args {
    fn get(&self, k: &str) -> Option<&str> {
        self.0.iter().position(|x| x == k).and_then(|i| self.0.get(i + 1)).map(|s| s.as_str())
    }
    fn num<T: std::str::FromStr>(&self, k: &str, d: T) -> T {
        self.get(k).and_then(|v| v.parse().ok()).unwrap_or(d)
    }
    fn list(&self, k: &str, d: &[&str]) -> Vec<String> {
        match self.get(k) {
            Some("single") => SINGLE.iter().map(|s| s.to_string()).collect(),
            Some("combo") => COMBO.iter().map(|s| s.to_string()).collect(),
            Some("all") => SINGLE.iter().chain(COMBO).map(|s| s.to_string()).collect(),
            Some(v) => v.split(',').map(|s| s.to_string()).collect(),
            None => d.iter().map(|s| s.to_string()).collect(),
        }
    }
    fn cam(&self) -> (usize, usize) {
        match self.get("--cam") {
            Some("1080") => (1920, 1080),
            _ => (3840, 2160),
        }
    }
}

/// Build the scene for (condition, seed) on `frame`.
fn build_scene(cond: &str, seed: u64, cam: (usize, usize), frame: &Frame, panel_margin: bool) -> Scene {
    let mut sc = Scene::base(cam.0, cam.1);
    sc.seed = seed;
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9) ^ 0x5EED);
    let mut geo = SMALL;
    if panel_margin {
        // a 16:10 laptop panel: the 16:9 frame leaves black bands
        sc.margin_x = frame.layout.width as f32 * 0.025;
        sc.margin_y = frame.layout.height as f32 * 0.1;
    }
    assert!(condition(cond, &mut sc, &mut geo, &mut rng), "unknown condition {cond}");
    sc.bezel *= frame.layout.width as f32 / 1920.0;
    if COMBO.contains(&cond) && cam.0 < 3000 {
        // the combinations specify lens blur / motion in 4K pixels: the same
        // physical blur on a 1080p stream, plus the scaler's own softness
        sc.blur = ((sc.blur * 0.5).powi(2) + 0.5f32.powi(2)).sqrt();
        sc.motion *= 0.5;
    }
    place(&mut sc, &geo, &frame.layout, &mut rng);
    sc
}

fn clean_of(sc: &Scene) -> Scene {
    let mut c = Scene::base(sc.cam_w, sc.cam_h);
    (c.fill, c.yaw, c.pitch, c.roll, c.off_x, c.off_y) = (sc.fill, sc.yaw, sc.pitch, sc.roll, sc.off_x, sc.off_y);
    c.seed = sc.seed;
    c
}

fn cmd_matrix(a: &Args) {
    let cam = a.cam();
    let module: u8 = a.num("--module", 6);
    let seeds: u64 = a.num("--seeds", 20);
    let conds = a.list("--conds", &["all"]);
    let conds: Vec<String> = if conds == ["all"] { SINGLE.iter().chain(COMBO).map(|s| s.to_string()).collect() } else { conds };
    let profiles = a.list("--profiles", &["prototype", "robust", "bin8", "bin12"]);
    let oracle = a.get("--no-oracle").is_none() && !a.0.iter().any(|x| x == "--no-oracle");
    let margin = a.0.iter().any(|x| x == "--panel-margin");
    let mut tsv = a.get("--tsv").map(|p| std::fs::OpenOptions::new().create(true).append(true).open(p).expect("tsv"));
    let frames: HashMap<String, Frame> = profiles.iter().map(|p| (p.clone(), render(profile_named(p, module)))).collect();
    println!("# camera {}x{}  frame module {} px ({}x{})  seeds {}", cam.0, cam.1, module, 320 * module as u32, 180 * module as u32, seeds);
    println!("# finders: share of the 4N true finders by furthest stage reached: none/scan/cluster/REFINED");
    println!("# died: captures by first failing stage: Finder/Quad/Descriptor/Registration/Tiles(<50%)/ok");
    println!(
        "{:<15} {:<9} {:>5} {:>4} {:>5} {:>17} {:>4} {:>4} {:>5} {:>4} {:>4} {:>4} {:>5} {:>5} {:>9}  {}",
        "condition", "profile", "px/m", "gain", "cand", "finders n/s/c/R %", "4ok%", "quad", "dscT%", "LOCK", "fLck", "fid%", "tl|lk", "tiles", "orc lk/tl", "died F/Q/D/R/T/ok"
    );
    for cond in &conds {
        for p in &profiles {
            let frame = &frames[p];
            let mut agg = Agg::default();
            for seed in 1..=seeds {
                let sc = build_scene(cond, seed, cam, frame, margin);
                let shot = shoot(&sc, &frame.disp);
                let clean = || shoot(&clean_of(&sc), &frame.disp);
                let d = diagnose(&shot, &frame.layout, if oracle { Some(&clean) } else { None });
                agg.add(&d);
            }
            let n = agg.n;
            let line = format!(
                "{:<15} {:<9} {:>5.1} {:>4.2} {:>5.1} {:>17} {:>4} {:>4} {:>5} {:>4} {:>4} {:>4} {:>5} {:>5} {:>9}  {}",
                cond,
                p,
                agg.module / n as f64,
                agg.gain / n as f64,
                agg.cands as f64 / n as f64,
                format!("{}/{}/{}/{}", pct(agg.stage[0], 4 * n).trim(), pct(agg.stage[1], 4 * n).trim(), pct(agg.stage[2], 4 * n).trim(), pct(agg.stage[3], 4 * n).trim()),
                pct(agg.found4, n),
                pct(agg.quad, n),
                pct(agg.desc_truth, n),
                pct(agg.lock, n),
                agg.false_lock,
                pctf(agg.fid, agg.lock),
                pctf(agg.tiles_lock, agg.lock),
                pctf(agg.tiles_e2e, n),
                format!("{}/{}", pct(agg.orc_lock, agg.orc_n).trim(), pctf(agg.orc_tiles, agg.orc_lock).trim()),
                agg.died.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("/"),
            );
            println!("{line}");
            if let Some(f) = tsv.as_mut() {
                writeln!(f, "{}x{}\tm{}\t{}", cam.0, cam.1, module, line.split_whitespace().collect::<Vec<_>>().join("\t")).ok();
            }
        }
    }
}

fn cmd_dump(a: &Args) {
    let cam = a.cam();
    let module: u8 = a.num("--module", 6);
    let cond = a.get("--cond").unwrap_or("handheld").to_string();
    let seed: u64 = a.num("--seed", 1);
    let prof = a.get("--profile").unwrap_or("prototype").to_string();
    let out = a.get("--out").unwrap_or("stress_dump.png").to_string();
    let frame = render(profile_named(&prof, module));
    let sc = build_scene(&cond, seed, cam, &frame, a.0.iter().any(|x| x == "--panel-margin"));
    let shot = shoot(&sc, &frame.disp);
    write_png(std::path::Path::new(&out), &shot.img).expect("png");
    println!("{sc:#?}");
    let clean = || shoot(&clean_of(&sc), &frame.disp);
    let d = diagnose(&shot, &frame.layout, Some(&clean));
    println!("{d:#?}");
    let view = shot.img.view();
    let s = Sampler::new(&view);
    println!("truth {:?}", truth_corners(&shot, &frame.layout, 4.5));
    for c in finder::detect(&s).iter().take(20) {
        println!("  cand {:7.1} {:7.1} m {:5.2} hits {}", c.x, c.y, c.module, c.hits);
    }
    // binarised row and column through each true finder centre (shipped threshold)
    let o = DetOpts::orig();
    let (lum, w, h, f) = fx::search_image(&s, &o);
    for (ti, bin) in [fx::binarise(&lum, w, h, 0, 24), fx::binarise(&lum, w, h, 2, 24)].iter().enumerate() {
        println!("threshold {}:", if ti == 0 { "shipped block min/max midpoint" } else { "fine local mean" });
        for t in truth_corners(&shot, &frame.layout, 4.5) {
            let (cx, cy) = ((t[0] / f) as usize, (t[1] / f) as usize);
            if cx >= w || cy >= h {
                continue;
            }
            let span = (d.module_cam / f * 6.5) as usize;
            let (x0, x1) = (cx.saturating_sub(span), (cx + span).min(w - 1));
            let row: String = (x0..=x1).map(|x| if bin[cy * w + x] != 0 { '#' } else { '.' }).collect();
            let lrow: Vec<u8> = (x0..=x1).map(|x| lum[cy * w + x]).collect();
            let mut runs = Vec::new();
            let mut n = 1;
            for x in x0 + 1..=x1 {
                if bin[cy * w + x] == bin[cy * w + x - 1] {
                    n += 1;
                } else {
                    runs.push(n);
                    n = 1;
                }
            }
            runs.push(n);
            println!("  finder ({:6.1},{:6.1}) module {:.2} search px: {row}  runs {runs:?}", t[0], t[1], d.module_cam / f);
            println!("     luma {lrow:?}");
        }
    }
    println!("wrote {out}");
}

fn cmd_selfcheck(a: &Args) {
    let cam = a.cam();
    let frame = render(profile_named("prototype", 6));
    let v = fixes::shipped_variant();
    let mut bad = 0;
    for cond in ["sim_like", "clutter_bright", "handheld", "dark_room", "keystone", "fill50", "glare", "blur2"] {
        for seed in 1..=4 {
            let sc = build_scene(cond, seed, cam, &frame, false);
            let shot = shoot(&sc, &frame.disp);
            let view = shot.img.view();
            let s = Sampler::new(&view);
            let a0 = finder::detect(&s);
            let (a1, _) = fx::detect_x(&s, &v.det);
            let same = a0.len() == a1.len() && a0.iter().zip(&a1).all(|(p, q)| p.x == q.x && p.y == q.y && p.module == q.module && p.hits == q.hits);
            let q0 = finder::quads(&a0);
            let q1 = fx::quads_x(&a1, &v.quad);
            let sameq = q0.len() == q1.len() && q0.iter().zip(&q1).all(|(p, q)| (0..4).all(|i| p[i].x == q[i].x && p[i].y == q[i].y));
            let r0 = Demodulator::default().process(&view);
            // the shipped lock is staged: block-threshold candidates first,
            // the pooled candidates only if those give no lock
            let (b0, _) = fx::detect_x(&s, &DetOpts { dual: false, tri: false, wide: false, ..v.det });
            let l1 = fx::lock_x(&s, &b0, &v.quad, &v.desc).or_else(|| fx::lock_x(&s, &a1, &v.quad, &v.desc));
            let samel = match (&l1, r0.locked) {
                (Some((c, d, _)), true) => *c == r0.corners && Some(*d) == r0.descriptor,
                (None, false) => true,
                _ => false,
            };
            println!("{cond:<15} seed {seed}: cands {} same={same} quads {} same={sameq} lock {}/{} same={samel}", a0.len(), q0.len(), r0.locked, l1.is_some());
            bad += (!same || !sameq || !samel) as usize;
        }
    }
    println!("{}", if bad == 0 { "selfcheck OK: the FIX2-diag copy matches the shipped acquisition code" } else { "selfcheck MISMATCH" });
}

/// Cold-acquisition cost, ms per capture, measured back to back so that the
/// columns are comparable under whatever load the machine has:
/// `before` = the lab copy of the pre-fix acquisition (detect + lock),
/// `quick` = shipped stage 1 (`Search::new` + `quick`), `full` = shipped
/// `finder::detect` (all passes), `quads` = `finder::quads` on the pooled
/// candidates, `acq` = shipped staged acquisition as `Demodulator::process`
/// times it (`timing.lock_us`), `process` = the whole cold frame.
/// Use RAYON_NUM_THREADS=1 for the single-core cost.
fn cmd_time(a: &Args) {
    use std::time::Instant;
    let cam = a.cam();
    let module: u8 = a.num("--module", 6);
    let seeds: u64 = a.num("--seeds", 5);
    let reps: usize = a.num("--reps", 5);
    let conds = a.list("--conds", &["sim_like", "desk_good", "handheld", "handheld_bad"]);
    let profiles = a.list("--profiles", &["prototype", "balanced", "dense"]);
    let orig = *fixes::variants().iter().find(|v| v.name == "orig").expect("variant");
    println!("# camera {}x{}, module {} px, {} seeds x {} reps; ms per capture (min over reps, mean over seeds)", cam.0, cam.1, module, seeds, reps);
    println!("{:<14} {:<10} {:>6} {:>7} {:>7} {:>7} {:>7} {:>7} {:>8} {:>5}", "condition", "profile", "cands", "before", "quick", "full", "quads", "acq", "process", "lock%");
    for p in &profiles {
        let frame = render(profile_named(p, module));
        for cond in &conds {
            let mut sum = [0f64; 6];
            let (mut nc, mut locks) = (0usize, 0usize);
            for seed in 1..=seeds {
                let sc = build_scene(cond, seed, cam, &frame, false);
                let shot = shoot(&sc, &frame.disp);
                let view = shot.img.view();
                let s = Sampler::new(&view);
                let mut best = [f64::MAX; 6];
                let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
                for _ in 0..reps {
                    let t = Instant::now();
                    let (c0, _) = fx::detect_x(&s, &orig.det);
                    std::hint::black_box(fx::lock_x(&s, &c0, &orig.quad, &orig.desc));
                    best[0] = best[0].min(ms(t));
                    let t = Instant::now();
                    std::hint::black_box(finder::Search::new(&s).map(|x| x.quick(&s)));
                    best[1] = best[1].min(ms(t));
                    let t = Instant::now();
                    let c = finder::detect(&s);
                    best[2] = best[2].min(ms(t));
                    let t = Instant::now();
                    std::hint::black_box(finder::quads(&c));
                    best[3] = best[3].min(ms(t));
                    nc += c.len();
                    let mut d = Demodulator::default();
                    let t = Instant::now();
                    let r = d.process(&view);
                    best[5] = best[5].min(ms(t));
                    best[4] = best[4].min(r.timing.lock_us as f64 / 1e3);
                    locks += r.locked as usize;
                }
                for (a, b) in sum.iter_mut().zip(best) {
                    *a += b;
                }
            }
            let n = seeds as f64;
            let k = (seeds as usize * reps) as f64;
            println!(
                "{:<14} {:<10} {:>6.1} {:>7.2} {:>7.2} {:>7.2} {:>7.2} {:>7.2} {:>8.2} {:>5.0}",
                cond, p, nc as f64 / k, sum[0] / n, sum[1] / n, sum[2] / n, sum[3] / n, sum[4] / n, sum[5] / n, 100.0 * locks as f64 / k
            );
        }
    }
}

mod fixes;

fn main() {
    let a = Args(std::env::args().skip(1).collect());
    match a.0.first().map(|s| s.as_str()) {
        Some("matrix") => cmd_matrix(&a),
        Some("dump") => cmd_dump(&a),
        Some("selfcheck") => cmd_selfcheck(&a),
        Some("time") => cmd_time(&a),
        Some("fixes") => fixes::cmd_fixes(&a),
        _ => {
            eprintln!("usage: stress_lab matrix|fixes|dump|selfcheck|time [--cam 4k|1080] [--module 6|9] [--seeds N] [--conds all|single|combo|a,b] [--profiles p,q] [--tsv FILE] [--panel-margin] [--no-oracle]");
            eprintln!("conditions: {}", SINGLE.iter().chain(COMBO).copied().collect::<Vec<_>>().join(" "));
        }
    }
}
