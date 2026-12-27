//! A harsher display -> camera model than `photon_benchmark::sim`.
//!
//! Everything is linear light relative to "panel white = 1.0" until the ISP
//! stage. The coded frame lives in "frame pixel" coordinates (0..W, 0..H);
//! around it: black panel margin, bezel, laptop body with keyboard; behind
//! it: a procedurally cluttered room in camera coordinates.

use photon_codec::{OwnedImage, PixelOrder};
use photon_decoder::geom::Homography;
use rayon::prelude::*;

pub struct Rng(pub u64);
impl Rng {
    pub fn u(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn f(&mut self) -> f32 {
        (self.u() >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn r(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
    pub fn sym(&mut self, a: f32) -> f32 {
        self.r(-a, a)
    }
    pub fn chance(&mut self, p: f32) -> bool {
        self.f() < p
    }
}

#[inline]
fn hash2(x: i32, y: i32, seed: u64) -> f32 {
    let mut z = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ seed;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
}

/// Smooth value noise in -1..1.
fn vnoise(x: f32, y: f32, seed: u64) -> f32 {
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (fx, fy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let (xi, yi) = (x0 as i32, y0 as i32);
    let a = hash2(xi, yi, seed) * (1.0 - fx) + hash2(xi + 1, yi, seed) * fx;
    let b = hash2(xi, yi + 1, seed) * (1.0 - fx) + hash2(xi + 1, yi + 1, seed) * fx;
    (a * (1.0 - fy) + b * fy) * 2.0 - 1.0
}

/// The displayed frame in linear light.
pub struct Disp {
    pub w: usize,
    pub h: usize,
    pub lin: Vec<f32>,
}

impl Disp {
    pub fn from_pixels(px: &[u8], w: usize, h: usize, order: PixelOrder) -> Disp {
        let lut: Vec<f32> = (0..256).map(|i| (i as f32 / 255.0).powf(2.2)).collect();
        let (ri, bi) = match order {
            PixelOrder::Rgba => (0, 2),
            PixelOrder::Bgra => (2, 0),
        };
        let mut lin = vec![0f32; w * h * 3];
        lin.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
            let src = &px[y * w * 4..(y + 1) * w * 4];
            for x in 0..w {
                row[x * 3] = lut[src[x * 4 + ri] as usize];
                row[x * 3 + 1] = lut[src[x * 4 + 1] as usize];
                row[x * 3 + 2] = lut[src[x * 4 + bi] as usize];
            }
        });
        Disp { w, h, lin }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Tone {
    /// 0..1 blend towards a smoothstep S-curve (in the gamma domain).
    pub s: f32,
    /// Lifted black (output floor, 0..0.2).
    pub lift: f32,
    /// Highlight compression strength (0 = none).
    pub shoulder: f32,
}

#[derive(Clone, Debug)]
pub struct Scene {
    pub cam_w: usize,
    pub cam_h: usize,
    // geometry
    /// Frame long side as a share of the camera image width.
    pub fill: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub off_x: f32,
    pub off_y: f32,
    // display
    pub black_level: f32,
    /// Panel area around the coded frame, in frame pixels, and its luminance.
    pub margin_x: f32,
    pub margin_y: f32,
    pub margin_lum: f32,
    pub bezel: f32,
    pub bezel_lum: f32,
    pub keyboard: bool,
    pub moire: f32,
    pub glare_blob: f32,
    pub glare_grad: f32,
    /// Veiling glare / backlight bloom: fraction of a very wide blur added back.
    pub veil: f32,
    /// 0 = black void (like sim.rs), 1 = dim room, 2 = bright office.
    pub clutter: u8,
    // optics
    pub blur: f32,
    pub motion: f32,
    // exposure
    /// Linear level of panel white (used when `ae_mean == 0`).
    pub white: f32,
    /// > 0: auto-exposure driving the image mean to this linear level.
    pub ae_mean: f32,
    pub read_noise: f32,
    pub shot_noise: f32,
    // ISP
    pub sharpen: f32,
    pub sharpen_sigma: f32,
    pub nr: f32,
    pub tone: Tone,
    pub ltm: f32,
    pub chroma_shift: f32,
    pub video_range: bool,
    pub seed: u64,
}

impl Scene {
    /// Same optics as `Optics::nominal_4k` but centred and square-on.
    pub fn base(cam_w: usize, cam_h: usize) -> Scene {
        Scene {
            cam_w,
            cam_h,
            fill: 0.9,
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            off_x: 0.0,
            off_y: 0.0,
            black_level: 0.01,
            margin_x: 0.0,
            margin_y: 0.0,
            margin_lum: 0.0,
            bezel: 0.0,
            bezel_lum: 0.0,
            keyboard: false,
            moire: 0.0,
            glare_blob: 0.0,
            glare_grad: 0.0,
            veil: 0.0,
            clutter: 0,
            blur: 1.0,
            motion: 0.0,
            white: 0.85,
            ae_mean: 0.0,
            read_noise: 0.002,
            shot_noise: 0.0002,
            sharpen: 0.0,
            sharpen_sigma: 1.2,
            nr: 0.0,
            tone: Tone { s: 0.0, lift: 0.0, shoulder: 0.0 },
            ltm: 0.0,
            chroma_shift: 0.0,
            video_range: false,
            seed: 1,
        }
    }
}

pub struct Shot {
    pub img: OwnedImage,
    /// Frame pixels -> camera pixels.
    pub h: Homography,
    /// Exposure gain actually applied (panel white -> this linear level).
    pub gain: f32,
}

/// Pinhole camera (70 degree horizontal field of view) looking at the frame.
pub fn make_h(sc: &Scene, dw: f64, dh: f64) -> (Homography, Homography) {
    let (cw, ch) = (sc.cam_w as f64, sc.cam_h as f64);
    let focal = (cw * 0.5) / (35.0f64).to_radians().tan();
    let dist = focal * dw / (sc.fill as f64 * cw);
    let (yaw, pitch, roll) = ((sc.yaw as f64).to_radians(), (sc.pitch as f64).to_radians(), (sc.roll as f64).to_radians());
    let project = |x: f64, y: f64| -> [f64; 2] {
        let (px, py, pz) = (x - dw * 0.5, y - dh * 0.5, 0.0);
        let (y1, z1) = (py * pitch.cos() - pz * pitch.sin(), py * pitch.sin() + pz * pitch.cos());
        let (x2, z2) = (px * yaw.cos() + z1 * yaw.sin(), -px * yaw.sin() + z1 * yaw.cos());
        let (x3, y3) = (x2 * roll.cos() - y1 * roll.sin(), x2 * roll.sin() + y1 * roll.cos());
        let z = z2 + dist;
        [cw * (0.5 + sc.off_x as f64) + focal * x3 / z, ch * (0.5 + sc.off_y as f64) + focal * y3 / z]
    };
    let src = [[0.0, 0.0], [dw, 0.0], [dw, dh], [0.0, dh]];
    let dst: Vec<[f64; 2]> = src.iter().map(|p| project(p[0], p[1])).collect();
    (Homography::fit(&src, &dst).expect("view"), Homography::fit(&dst, &src).expect("view"))
}

fn fill_rect(b: &mut [f32], w: usize, h: usize, x0: f32, y0: f32, x1: f32, y1: f32, f: impl Fn(usize, usize) -> Option<[f32; 3]> + Sync) {
    let (xa, xb) = (x0.max(0.0) as usize, (x1.max(0.0) as usize).min(w));
    let (ya, yb) = (y0.max(0.0) as usize, (y1.max(0.0) as usize).min(h));
    if xa >= xb || ya >= yb {
        return;
    }
    b[ya * w * 3..yb * w * 3].par_chunks_mut(w * 3).enumerate().for_each(|(dy, row)| {
        for x in xa..xb {
            if let Some(v) = f(x, ya + dy) {
                row[x * 3..x * 3 + 3].copy_from_slice(&v);
            }
        }
    });
}

/// Concentric dark/light/dark square with ring widths `r` (5 runs, px).
fn nested_square(x: f32, y: f32, cx: f32, cy: f32, r: [f32; 3], dark: f32, light: f32) -> Option<[f32; 3]> {
    let d = (x - cx).abs().max((y - cy).abs());
    let (core, ring1, ring2) = (r[0], r[0] + r[1], r[0] + r[1] + r[2]);
    if d < core {
        Some([dark; 3])
    } else if d < ring1 {
        Some([light; 3])
    } else if d < ring2 {
        Some([dark; 3])
    } else {
        None
    }
}

/// The room behind / around the laptop, in camera pixels, linear light.
fn background(sc: &Scene, rng: &mut Rng) -> Vec<f32> {
    let (w, h) = (sc.cam_w, sc.cam_h);
    let s = w as f32 / 3840.0;
    let mut b = vec![0f32; w * h * 3];
    if sc.clutter == 0 {
        b.fill(0.0065);
        return b;
    }
    let bright = sc.clutter >= 2;
    let (la, lb) = if bright { (rng.r(0.08, 0.3), rng.r(0.25, 0.7)) } else { (rng.r(0.004, 0.02), rng.r(0.01, 0.06)) };
    let ang = rng.r(0.0, std::f32::consts::TAU);
    let (gx, gy) = (ang.cos(), ang.sin());
    let tint = [1.0 + rng.sym(0.08), 1.0, 1.0 + rng.sym(0.12)];
    let ns = rng.u();
    let hline = h as f32 * rng.r(0.6, 0.88);
    let desk = (la + lb) * 0.5 * rng.r(0.4, 1.3);
    b.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
        for x in 0..w {
            let (xf, yf) = (x as f32, y as f32);
            let l = if yf < hline {
                let t = ((xf / w as f32 - 0.5) * gx + (yf / h as f32 - 0.5) * gy + 0.5).clamp(0.0, 1.0);
                (la + (lb - la) * t) * (1.0 + 0.12 * vnoise(xf / (60.0 * s), yf / (60.0 * s), ns) + 0.04 * (hash2(x as i32, y as i32, ns) - 0.5))
            } else {
                // wood grain: long in x, fine in y
                desk * (1.0 + 0.35 * vnoise(xf / (240.0 * s), yf / (5.0 * s), ns ^ 7) + 0.1 * vnoise(xf / (17.0 * s), yf / (3.0 * s), ns ^ 9))
            };
            for c in 0..3 {
                row[x * 3 + c] = l * tint[c];
            }
        }
    });
    // windows: bright panes with mullions or blinds
    if bright {
        for _ in 0..(1 + (rng.u() % 2) as usize) {
            let (ww, wh) = (w as f32 * rng.r(0.1, 0.3), h as f32 * rng.r(0.15, 0.45));
            let (x0, y0) = (rng.r(-0.05, 0.95) * w as f32, rng.r(-0.05, 0.4) * h as f32);
            let lum = rng.r(2.5, 8.0);
            let blinds = rng.chance(0.5);
            let period = rng.r(8.0, 26.0) * s;
            let (px, py) = (ww / (1 + rng.u() % 3) as f32, wh / (1 + rng.u() % 3) as f32);
            let bar = rng.r(5.0, 12.0) * s;
            fill_rect(&mut b, w, h, x0, y0, x0 + ww, y0 + wh, |x, y| {
                let (dx, dy) = (x as f32 - x0, y as f32 - y0);
                let dark = if blinds { (dy / period).fract() < 0.4 } else { dx % px < bar || dy % py < bar };
                Some(if dark { [lum * 0.04; 3] } else { [lum, lum, lum * 1.05] })
            });
        }
    }
    // a lamp or its reflection
    if rng.chance(if bright { 0.7 } else { 0.35 }) {
        let (cx, cy) = (rng.f() * w as f32, rng.r(0.0, 0.6) * h as f32);
        let rad = rng.r(40.0, 160.0) * s;
        let peak = if bright { rng.r(2.0, 6.0) } else { rng.r(0.6, 3.0) };
        let (xa, xb) = ((cx - 3.0 * rad).max(0.0) as usize, ((cx + 3.0 * rad).max(0.0) as usize).min(w));
        let (ya, yb) = ((cy - 3.0 * rad).max(0.0) as usize, ((cy + 3.0 * rad).max(0.0) as usize).min(h));
        for y in ya..yb {
            for x in xa..xb {
                let d2 = (x as f32 - cx).powi(2) + (y as f32 - cy).powi(2);
                let a = peak * (-d2 / (2.0 * rad * rad)).exp();
                for c in 0..3 {
                    b[(y * w + x) * 3 + c] += a;
                }
            }
        }
    }
    // vertical bars: radiator, books, blinds seen edge-on
    if rng.chance(0.6) {
        let (x0, y0) = (rng.f() * w as f32, rng.f() * h as f32 * 0.7);
        let (bw, bh) = (rng.r(0.05, 0.25) * w as f32, rng.r(0.1, 0.3) * h as f32);
        let period = rng.r(10.0, 44.0) * s;
        let (d, l) = (la * 0.3, lb * rng.r(0.8, 1.6));
        let sd = rng.u();
        fill_rect(&mut b, w, h, x0, y0, x0 + bw, y0 + bh, |x, _| {
            let k = ((x as f32 - x0) / period) as i32;
            let duty = 0.3 + 0.4 * hash2(k, 0, sd);
            Some(if ((x as f32 - x0) / period).fract() < duty { [d; 3] } else { [l; 3] })
        });
    }
    // a second monitor at the side: bright page with text lines and UI glyphs
    if rng.chance(if bright { 0.8 } else { 0.6 }) {
        let (mw, mh) = (rng.r(0.15, 0.32) * w as f32, rng.r(0.25, 0.5) * h as f32);
        let x0 = if rng.chance(0.5) { -mw * rng.r(0.1, 0.5) } else { w as f32 - mw * rng.r(0.5, 0.9) };
        let y0 = rng.r(0.0, 0.5) * h as f32;
        let page = rng.r(0.6, 1.1);
        let lh = rng.r(9.0, 20.0) * s;
        let cwid = lh * 0.5;
        let bz = 14.0 * s;
        let sd = rng.u();
        let inverted = rng.chance(0.25);
        fill_rect(&mut b, w, h, x0, y0, x0 + mw, y0 + mh, |x, y| {
            let (dx, dy) = (x as f32 - x0, y as f32 - y0);
            if dx < bz || dy < bz || dx > mw - bz || dy > mh - bz {
                return Some([0.015; 3]);
            }
            let (li, ci) = ((dy / lh) as i32, (dx / cwid) as i32);
            let (fy, fx) = ((dy / lh).fract(), (dx / cwid).fract());
            // words of 2..9 characters separated by spaces; 20% blank lines
            let word = hash2(ci / 6, li, sd) < 0.8 && hash2(ci, li, sd ^ 3) < 0.85 && hash2(0, li, sd ^ 5) < 0.8;
            let glyph = word && fy > 0.2 && fy < 0.78 && fx < 0.8 && hash2((dx / cwid * 3.0) as i32, (dy / lh * 5.0) as i32, sd ^ 11) < 0.6;
            let ink = glyph != inverted;
            Some(if ink { [page * 0.05; 3] } else { [page, page, page * 1.04] })
        });
        // checkbox / radio-button like nested squares on the page
        for _ in 0..(rng.u() % 5) {
            let m = rng.r(2.5, 9.0) * s;
            let (cx, cy) = (x0 + rng.r(0.15, 0.85) * mw, y0 + rng.r(0.15, 0.85) * mh);
            let r = [m * rng.r(1.0, 2.0), m * rng.r(0.7, 1.4), m * rng.r(0.7, 1.4)];
            let ext = r[0] + r[1] + r[2] + m;
            fill_rect(&mut b, w, h, cx - ext, cy - ext, cx + ext, cy + ext, |x, y| {
                nested_square(x as f32, y as f32, cx, cy, r, page * 0.05, page).or(Some([page; 3]))
            });
        }
    }
    // a printed QR-like code (real finder patterns in the scene) or random-dot sheet
    if rng.chance(0.5) {
        let cell = rng.r(5.0, 14.0) * s;
        let n = 21 + (rng.u() % 20) as i32;
        let (x0, y0) = (rng.f() * (w as f32 - cell * n as f32), rng.f() * (h as f32 - cell * n as f32));
        let (d, l) = (la * 0.25, lb * rng.r(0.9, 1.5));
        let sd = rng.u();
        let qr = rng.chance(0.6);
        fill_rect(&mut b, w, h, x0 - 2.0 * cell, y0 - 2.0 * cell, x0 + (n + 2) as f32 * cell, y0 + (n + 2) as f32 * cell, |x, y| {
            let (cx, cy) = (((x as f32 - x0) / cell).floor() as i32, ((y as f32 - y0) / cell).floor() as i32);
            if cx < 0 || cy < 0 || cx >= n || cy >= n {
                return Some([l; 3]);
            }
            if qr {
                for (fx, fy) in [(0, 0), (n - 7, 0), (0, n - 7)] {
                    let (ux, uy) = (cx - fx, cy - fy);
                    if (-1..8).contains(&ux) && (-1..8).contains(&uy) {
                        let dd = (ux - 3).abs().max((uy - 3).abs());
                        return Some(if dd <= 1 || dd == 3 { [d; 3] } else { [l; 3] });
                    }
                }
            }
            Some(if hash2(cx, cy, sd) < 0.5 { [d; 3] } else { [l; 3] })
        });
    }
    b
}

fn gauss_kernel(sigma: f32) -> (Vec<f32>, usize) {
    let radius = (sigma * 2.6).ceil().max(1.0) as usize;
    let mut k: Vec<f32> = (0..=2 * radius).map(|i| (-((i as f32 - radius as f32).powi(2)) / (2.0 * sigma * sigma)).exp()).collect();
    let sum: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= sum);
    (k, radius)
}

/// Separable Gaussian blur of an interleaved `nc`-channel float image.
pub fn blur(a: &mut Vec<f32>, tmp: &mut Vec<f32>, w: usize, h: usize, nc: usize, sigma: f32) {
    if sigma < 0.05 {
        return;
    }
    let (kernel, radius) = gauss_kernel(sigma);
    tmp.resize(a.len(), 0.0);
    {
        let a = &*a;
        tmp.par_chunks_mut(w * nc).enumerate().for_each(|(v, row)| {
            let src = &a[v * w * nc..(v + 1) * w * nc];
            for u in 0..w {
                for c in 0..nc {
                    let mut acc = 0.0;
                    for (i, k) in kernel.iter().enumerate() {
                        let uu = (u + i).saturating_sub(radius).min(w - 1);
                        acc += k * src[uu * nc + c];
                    }
                    row[u * nc + c] = acc;
                }
            }
        });
    }
    let t = &*tmp;
    a.par_chunks_mut(w * nc).enumerate().for_each(|(v, row)| {
        row.fill(0.0);
        for (i, k) in kernel.iter().enumerate() {
            let vv = (v + i).saturating_sub(radius).min(h - 1);
            for (o, s) in row.iter_mut().zip(&t[vv * w * nc..(vv + 1) * w * nc]) {
                *o += k * s;
            }
        }
    });
}

/// Box motion blur of length `len` px along `angle`.
fn motion_blur(a: &mut Vec<f32>, tmp: &mut Vec<f32>, w: usize, h: usize, len: f32, angle: f32) {
    if len < 0.3 {
        return;
    }
    let n = (len.ceil() as usize + 1).max(2);
    let (dx, dy) = (angle.cos(), angle.sin());
    tmp.resize(a.len(), 0.0);
    {
        let a = &*a;
        tmp.par_chunks_mut(w * 3).enumerate().for_each(|(v, row)| {
            for u in 0..w {
                let mut acc = [0f32; 3];
                for i in 0..n {
                    let t = (i as f32 / (n - 1) as f32 - 0.5) * len;
                    let (x, y) = ((u as f32 + t * dx).clamp(0.0, (w - 1) as f32), (v as f32 + t * dy).clamp(0.0, (h - 1) as f32));
                    let (x0, y0) = (x as usize, y as usize);
                    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
                    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
                    for c in 0..3 {
                        let p = |xx: usize, yy: usize| a[(yy * w + xx) * 3 + c];
                        acc[c] += (p(x0, y0) * (1.0 - fx) + p(x1, y0) * fx) * (1.0 - fy) + (p(x0, y1) * (1.0 - fx) + p(x1, y1) * fx) * fy;
                    }
                }
                for c in 0..3 {
                    row[u * 3 + c] = acc[c] / n as f32;
                }
            }
        });
    }
    std::mem::swap(a, tmp);
}

/// Very wide blur of the luminance, on a 1/8 grid. Returns (grid, gw, gh).
fn wide_lum(a: &[f32], w: usize, h: usize, sigma_px: f32) -> (Vec<f32>, usize, usize) {
    const F: usize = 8;
    let (gw, gh) = (w / F, h / F);
    let mut g = vec![0f32; gw * gh];
    g.par_chunks_mut(gw).enumerate().for_each(|(gy, row)| {
        for (gx, o) in row.iter_mut().enumerate() {
            let mut s = 0.0;
            for y in gy * F..(gy + 1) * F {
                for x in gx * F..(gx + 1) * F {
                    let p = &a[(y * w + x) * 3..];
                    s += 0.25 * p[0] + 0.5 * p[1] + 0.25 * p[2];
                }
            }
            *o = s / (F * F) as f32;
        }
    });
    let mut tmp = Vec::new();
    blur(&mut g, &mut tmp, gw, gh, 1, sigma_px / F as f32);
    (g, gw, gh)
}

#[inline]
fn grid_at(g: &[f32], gw: usize, gh: usize, x: usize, y: usize) -> f32 {
    let (fx, fy) = (((x as f32 + 0.5) / 8.0 - 0.5).clamp(0.0, (gw - 1) as f32), ((y as f32 + 0.5) / 8.0 - 0.5).clamp(0.0, (gh - 1) as f32));
    let (x0, y0) = (fx as usize, fy as usize);
    let (x1, y1) = ((x0 + 1).min(gw - 1), (y0 + 1).min(gh - 1));
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    (g[y0 * gw + x0] * (1.0 - tx) + g[y0 * gw + x1] * tx) * (1.0 - ty) + (g[y1 * gw + x0] * (1.0 - tx) + g[y1 * gw + x1] * tx) * ty
}

/// Photograph `disp` as described by `sc`.
pub fn shoot(sc: &Scene, disp: &Disp) -> Shot {
    let (cw, ch) = (sc.cam_w, sc.cam_h);
    let (dw, dh) = (disp.w as f32, disp.h as f32);
    let (fwd, inv_h) = make_h(sc, disp.w as f64, disp.h as f64);
    let inv = inv_h.0;
    let mut rng = Rng(sc.seed.wrapping_mul(0x2545_F491_4F6C_DD1D) ^ 0xABCD);
    let bg = background(sc, &mut rng);
    let (gx, gy, gs) = (rng.r(0.1, 0.9) * dw, rng.r(0.1, 0.9) * dh, rng.r(0.08, 0.22) * dw);
    let gang = rng.r(0.0, std::f32::consts::TAU);
    let mot_ang = rng.r(0.0, std::f32::consts::PI);
    let (mph_x, mph_y) = (rng.f(), rng.f());
    let body_lum = if sc.bezel_lum > 0.15 { sc.bezel_lum * rng.r(0.8, 1.1) } else { rng.r(0.03, 0.12) };
    let key_lum = rng.r(0.01, 0.04);
    let ks = rng.u();
    let (mx, my, bz, black) = (sc.margin_x, sc.margin_y, sc.bezel, sc.black_level);
    let lin = &disp.lin;
    let (dwu, dhu) = (disp.w, disp.h);
    let glare = |x: f32, y: f32| -> f32 {
        let mut g = 0.0;
        if sc.glare_grad > 0.0 {
            g += sc.glare_grad * (((x / dw - 0.5) * gang.cos() + (y / dh - 0.5) * gang.sin()) + 0.5).clamp(0.0, 1.0);
        }
        if sc.glare_blob > 0.0 {
            g += sc.glare_blob * (-((x - gx).powi(2) + (y - gy).powi(2)) / (2.0 * gs * gs)).exp();
        }
        g
    };
    // everything that lives in the display plane; None = see the room
    let plane = |x: f32, y: f32| -> Option<[f32; 3]> {
        if x >= 0.0 && y >= 0.0 && x < dw && y < dh {
            let (xs, ys) = (x - 0.5, y - 0.5);
            let (x0, y0) = (xs.floor().max(0.0), ys.floor().max(0.0));
            let (fx, fy) = ((xs - x0).clamp(0.0, 1.0), (ys - y0).clamp(0.0, 1.0));
            let (x0, y0) = (x0 as usize, y0 as usize);
            let (x1, y1) = ((x0 + 1).min(dwu - 1), (y0 + 1).min(dhu - 1));
            let g = glare(x, y);
            let mut o = [0f32; 3];
            for (c, v) in o.iter_mut().enumerate() {
                let p = |xx: usize, yy: usize| lin[(yy * dwu + xx) * 3 + c];
                let top = p(x0, y0) * (1.0 - fx) + p(x1, y0) * fx;
                let bot = p(x0, y1) * (1.0 - fx) + p(x1, y1) * fx;
                *v = black + (1.0 - black) * (top * (1.0 - fy) + bot * fy) + g;
            }
            return Some(o);
        }
        if x >= -mx && y >= -my && x < dw + mx && y < dh + my {
            return Some([black + (1.0 - black) * sc.margin_lum + glare(x, y); 3]);
        }
        if bz > 0.0 && x >= -mx - bz && y >= -my - bz && x < dw + mx + bz && y < dh + my + bz {
            return Some([sc.bezel_lum; 3]);
        }
        if sc.keyboard {
            // laptop body below the hinge, foreshortened to half depth
            let yb = (y - (dh + my + bz)) * 2.0;
            let pw = dw + 2.0 * (mx + bz);
            let xb = x + mx + bz;
            if yb >= 0.0 && yb < pw * 0.66 && xb >= 0.0 && xb < pw {
                let pitch = pw / 15.5;
                let (kx, ky) = ((xb - pitch * 0.4) / pitch, (yb - pitch * 0.5) / pitch);
                if kx >= 0.0 && kx < 14.7 && ky >= 0.0 && ky < 5.6 {
                    let (fx, fy) = (kx.fract(), ky.fract());
                    if fx < 0.84 && fy < 0.84 {
                        // legend: a few light strokes in the key centre
                        let lg = (fx - 0.42).abs() < 0.14 && (fy - 0.42).abs() < 0.16 && hash2((fx * 12.0) as i32 + 31 * kx as i32, (fy * 12.0) as i32 + 17 * ky as i32, ks) < 0.55;
                        return Some(if lg { [0.45; 3] } else { [key_lum; 3] });
                    }
                }
                return Some([body_lum; 3]);
            }
        }
        None
    };

    // 1. sample the world (2x2 supersampling)
    let mut a = vec![0f32; cw * ch * 3];
    a.par_chunks_mut(cw * 3).enumerate().for_each(|(v, row)| {
        for u in 0..cw {
            let mut acc = [0f32; 3];
            let bgp = &bg[(v * cw + u) * 3..(v * cw + u) * 3 + 3];
            for (ou, ov) in [(0.25f32, 0.25f32), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let (su, sv) = ((u as f32 + ou) as f64, (v as f32 + ov) as f64);
                let wz = inv[6] * su + inv[7] * sv + inv[8];
                let x = ((inv[0] * su + inv[1] * sv + inv[2]) / wz) as f32;
                let y = ((inv[3] * su + inv[4] * sv + inv[5]) / wz) as f32;
                match if wz > 0.0 { plane(x, y) } else { None } {
                    Some(p) => (0..3).for_each(|c| acc[c] += p[c]),
                    None => (0..3).for_each(|c| acc[c] += bgp[c]),
                }
            }
            for c in 0..3 {
                row[u * 3 + c] = acc[c] * 0.25;
            }
        }
    });
    drop(bg);
    let mut tmp = Vec::new();

    // 2. lens: defocus + motion
    blur(&mut a, &mut tmp, cw, ch, 3, sc.blur);
    motion_blur(&mut a, &mut tmp, cw, ch, sc.motion, mot_ang);

    // 3. pixel-grid moire: the panel's pixel lattice sampled at camera pixel
    //    centres aliases into a beat pattern (per-channel phase = RGB stripes)
    if sc.moire > 0.0 {
        let m = sc.moire;
        a.par_chunks_mut(cw * 3).enumerate().for_each(|(v, row)| {
            for u in 0..cw {
                let (su, sv) = (u as f64 + 0.5, v as f64 + 0.5);
                let wz = inv[6] * su + inv[7] * sv + inv[8];
                let x = ((inv[0] * su + inv[1] * sv + inv[2]) / wz) as f32;
                let y = ((inv[3] * su + inv[4] * sv + inv[5]) / wz) as f32;
                if x >= -mx && y >= -my && x < dw + mx && y < dh + my {
                    let py = (std::f32::consts::TAU * (y + mph_y)).cos();
                    for c in 0..3 {
                        let px = (std::f32::consts::TAU * (x + mph_x - c as f32 / 3.0)).cos();
                        row[u * 3 + c] *= 1.0 + m * 0.5 * (px + py);
                    }
                }
            }
        });
    }

    // 4. veiling glare / bloom
    if sc.veil > 0.0 {
        let (g, gw, gh) = wide_lum(&a, cw, ch, 48.0 * cw as f32 / 3840.0);
        a.par_chunks_mut(cw * 3).enumerate().for_each(|(v, row)| {
            for u in 0..cw {
                let add = sc.veil * grid_at(&g, gw, gh, u, v);
                row[u * 3] += add;
                row[u * 3 + 1] += add;
                row[u * 3 + 2] += add;
            }
        });
    }

    // 5. exposure
    let gain = if sc.ae_mean > 0.0 {
        let (mut s, mut n) = (0f64, 0f64);
        for v in (0..ch).step_by(4) {
            for u in (0..cw).step_by(4) {
                let p = &a[(v * cw + u) * 3..];
                // highlights saturate in the metering too
                s += (0.25 * p[0] + 0.5 * p[1] + 0.25 * p[2]).min(4.0) as f64;
                n += 1.0;
            }
        }
        (sc.ae_mean / (s / n).max(1e-4) as f32).clamp(0.05, 8.0)
    } else {
        sc.white
    };

    // 6. noise + sensor clipping
    let seed = sc.seed ^ 0x51ED_270B;
    let (rn, sn) = (sc.read_noise, sc.shot_noise);
    a.par_chunks_mut(cw * 3).enumerate().for_each(|(v, row)| {
        let mut st = seed ^ ((v as u64) << 24);
        let mut r = Rng(st);
        st = r.u();
        let mut r = Rng(st);
        for u in 0..cw {
            let bits = r.u();
            for c in 0..3 {
                let lin = row[u * 3 + c] * gain;
                let q = |k: u32| ((bits.rotate_left(k) >> (c * 16)) & 0xffff) as f32;
                let g = ((q(0) + q(23) + q(41) + q(7)) / 65536.0 - 2.0) * 1.732;
                let sigma = (rn * rn + sn * lin.max(0.0)).sqrt();
                row[u * 3 + c] = (lin + g * sigma).clamp(0.0, 1.0);
            }
        }
    });

    // 7. local tone mapping
    if sc.ltm > 0.0 {
        let (g, gw, gh) = wide_lum(&a, cw, ch, 64.0 * cw as f32 / 3840.0);
        let mean = g.iter().sum::<f32>() / g.len() as f32;
        a.par_chunks_mut(cw * 3).enumerate().for_each(|(v, row)| {
            for u in 0..cw {
                let k = ((grid_at(&g, gw, gh, u, v) + 0.02) / (mean + 0.02)).powf(-sc.ltm);
                for c in 0..3 {
                    row[u * 3 + c] = (row[u * 3 + c] * k).min(1.0);
                }
            }
        });
    }

    // 8. tone curve -> Y'CbCr (BT.601 full range, 0..255 floats)
    const N: usize = 4096;
    let t = sc.tone;
    let lut: Vec<f32> = (0..=N)
        .map(|i| {
            let mut y = (i as f32 / N as f32).powf(1.0 / 2.2);
            if t.shoulder > 0.0 {
                y = y / (1.0 + t.shoulder * y) * (1.0 + t.shoulder);
            }
            y = y * (1.0 - t.s) + t.s * (y * y * (3.0 - 2.0 * y));
            (t.lift + (1.0 - t.lift) * y) * 255.0
        })
        .collect();
    let mut yp = vec![0f32; cw * ch];
    let mut cbcr = vec![0f32; cw * ch * 2];
    yp.par_chunks_mut(cw).zip(cbcr.par_chunks_mut(cw * 2)).enumerate().for_each(|(v, (yr, cr))| {
        for u in 0..cw {
            let p = &a[(v * cw + u) * 3..];
            let (r, g, b) = (lut[(p[0] * N as f32) as usize], lut[(p[1] * N as f32) as usize], lut[(p[2] * N as f32) as usize]);
            yr[u] = 0.299 * r + 0.587 * g + 0.114 * b;
            cr[u * 2] = -0.168_736 * r - 0.331_264 * g + 0.5 * b;
            cr[u * 2 + 1] = 0.5 * r - 0.418_688 * g - 0.081_312 * b;
        }
    });
    drop(a);

    // 9. noise reduction: edge-preserving 5x5 on luma, plain blur on chroma
    if sc.nr > 0.0 {
        let sr = 10.0 * sc.nr;
        let inv_sr2 = 1.0 / (sr * sr);
        let src = yp.clone();
        yp.par_chunks_mut(cw).enumerate().for_each(|(v, row)| {
            for u in 0..cw {
                let c0 = src[v * cw + u];
                let (mut s, mut wsum) = (0.0, 0.0);
                for dv in -2i32..=2 {
                    let vv = (v as i32 + dv).clamp(0, ch as i32 - 1) as usize;
                    for du in -2i32..=2 {
                        let uu = (u as i32 + du).clamp(0, cw as i32 - 1) as usize;
                        let p = src[vv * cw + uu];
                        let d = p - c0;
                        let k = 1.0 / (1.0 + d * d * inv_sr2);
                        let wgt = k * k;
                        s += wgt * p;
                        wsum += wgt;
                    }
                }
                row[u] = s / wsum;
            }
        });
        blur(&mut cbcr, &mut tmp, cw, ch, 2, 1.2 * sc.nr);
    }

    // 10. unsharp mask on luma, with overshoot
    if sc.sharpen > 0.0 {
        let mut soft = yp.clone();
        blur(&mut soft, &mut tmp, cw, ch, 1, sc.sharpen_sigma);
        let k = sc.sharpen;
        yp.par_iter_mut().zip(soft.par_iter()).for_each(|(y, s)| *y = (*y + k * (*y - *s)).clamp(0.0, 255.0));
    }

    // 11. NV12 (4:2:0), optional chroma misregistration and video range
    let full = !sc.video_range;
    let mut img = OwnedImage::new_nv12(cw as u32, ch as u32, full);
    let cs = img.chroma_stride;
    let (shx, shy) = (sc.chroma_shift, sc.chroma_shift * 0.6);
    let (yp, cbcr) = (&yp, &cbcr);
    img.data.par_chunks_mut(cw * 2).zip(img.chroma.par_chunks_mut(cs)).enumerate().for_each(|(pair, (yrows, crow))| {
        let nrows = yrows.len() / cw;
        for dy in 0..nrows {
            for u in 0..cw {
                let y = yp[(pair * 2 + dy) * cw + u];
                yrows[dy * cw + u] = if full { y + 0.5 } else { 16.0 + y * (219.0 / 255.0) + 0.5 }.clamp(0.0, 255.0) as u8;
            }
        }
        for cu in 0..cw.div_ceil(2) {
            let (mut scb, mut scr, mut n) = (0f32, 0f32, 0f32);
            for dy in 0..nrows {
                for dx in 0..2 {
                    let (x, y) = ((cu * 2 + dx) as f32 + shx, (pair * 2 + dy) as f32 + shy);
                    let (x, y) = (x.clamp(0.0, (cw - 1) as f32), y.clamp(0.0, (ch - 1) as f32));
                    let (x0, y0) = (x as usize, y as usize);
                    let (x1, y1) = ((x0 + 1).min(cw - 1), (y0 + 1).min(ch - 1));
                    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
                    let at = |xx: usize, yy: usize, k: usize| cbcr[(yy * cw + xx) * 2 + k];
                    let bil = |k: usize| (at(x0, y0, k) * (1.0 - fx) + at(x1, y0, k) * fx) * (1.0 - fy) + (at(x0, y1, k) * (1.0 - fx) + at(x1, y1, k) * fx) * fy;
                    scb += bil(0);
                    scr += bil(1);
                    n += 1.0;
                }
            }
            let k = if full { 1.0 } else { 224.0 / 255.0 };
            crow[cu * 2] = (128.0 + scb / n * k + 0.5).clamp(0.0, 255.0) as u8;
            crow[cu * 2 + 1] = (128.0 + scr / n * k + 0.5).clamp(0.0, 255.0) as u8;
        }
    });
    Shot { img, h: fwd, gain }
}
