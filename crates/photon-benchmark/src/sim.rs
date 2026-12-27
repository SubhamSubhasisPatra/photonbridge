//! Synthetic display -> camera channel.
//!
//! This is a *model*, not a measurement. It reproduces the impairments that
//! the screen-camera literature identifies as dominant, with explicit,
//! adjustable parameters:
//!
//! * projective geometry of a pinhole camera looking at a flat panel
//!   (distance via the fill factor, yaw / pitch / roll), radial distortion,
//! * display gamma and black level, ambient light,
//! * lens and sensor blur (Gaussian point-spread function),
//! * vignetting and colour crosstalk between the display primaries and the
//!   camera's colour channels,
//! * signal-dependent (shot) and signal-independent (read) noise,
//! * the camera transfer curve, 8-bit quantisation and 4:2:0 chroma
//!   subsampling (NV12, exactly what `AVCaptureVideoDataOutput` delivers),
//! * time: progressive panel scan-out, exponential pixel response, exposure
//!   time and rolling-shutter read-out, which together produce frames that
//!   mix two (or three) displayed images.
//!
//! Not modelled: the RGB sub-pixel structure of the panel (moire), PWM
//! backlight flicker, the camera's proprietary sharpening / noise reduction,
//! defocus that varies across the field, and reflections on the screen.

use photon_codec::{OwnedImage, PixelFormat, PixelOrder};
use photon_decoder::geom::Homography;
use photon_protocol::splitmix64;
use rayon::prelude::*;

/// A display frame in linear light, 3 floats (R, G, B) per pixel.
pub struct LinearFrame {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<f32>,
}

fn srgb_lut() -> [f32; 256] {
    let mut lut = [0f32; 256];
    for (i, v) in lut.iter_mut().enumerate() {
        *v = (i as f32 / 255.0).powf(2.2);
    }
    lut
}

impl LinearFrame {
    pub fn new(w: usize, h: usize) -> LinearFrame {
        LinearFrame { w, h, rgb: vec![0.0; w * h * 3] }
    }

    /// Convert rendered 8-bit pixels (gamma 2.2 panel) to linear light.
    pub fn from_pixels(px: &[u8], w: usize, h: usize, stride: usize, order: PixelOrder) -> LinearFrame {
        let lut = srgb_lut();
        let (ri, bi) = match order {
            PixelOrder::Rgba => (0, 2),
            PixelOrder::Bgra => (2, 0),
        };
        let mut f = LinearFrame::new(w, h);
        f.rgb.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
            let src = &px[y * stride..y * stride + w * 4];
            for x in 0..w {
                row[x * 3] = lut[src[x * 4 + ri] as usize];
                row[x * 3 + 1] = lut[src[x * 4 + 1] as usize];
                row[x * 3 + 2] = lut[src[x * 4 + bi] as usize];
            }
        });
        f
    }
}

/// Pixel format delivered by the simulated camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CamFormat {
    Nv12Full,
    Nv12Video,
    Bgra,
}

/// Static (spatial + radiometric) channel parameters.
#[derive(Debug, Clone)]
pub struct Optics {
    pub cam_width: u32,
    pub cam_height: u32,
    /// Share of the camera frame width covered by the optical region.
    pub fill: f32,
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    pub roll_deg: f32,
    /// Offset of the region centre from the image centre (fraction of frame).
    pub offset_x: f32,
    pub offset_y: f32,
    /// Standard deviation of the Gaussian point-spread function, camera pixels.
    pub blur_sigma: f32,
    /// Read noise (standard deviation, fraction of full-scale linear signal).
    pub read_noise: f32,
    /// Shot noise coefficient: variance = `shot_noise` x linear signal.
    pub shot_noise: f32,
    /// Panel black level plus veiling glare, as a fraction of white.
    pub black_level: f32,
    /// Uniform ambient light reflected by the panel, fraction of white.
    pub ambient: f32,
    /// Relative brightness loss in the image corners.
    pub vignette: f32,
    /// Fraction of each colour channel leaking into each of the other two.
    pub crosstalk: f32,
    /// Radial distortion coefficient (positive = pincushion).
    pub lens_k1: f32,
    /// Linear exposure of panel white relative to sensor full scale.
    pub white_level: f32,
    pub format: CamFormat,
    pub seed: u64,
}

impl Optics {
    /// A 3840x2160 camera with the region filling 90% of the frame width,
    /// slightly off-axis, with moderate blur and noise.
    pub fn nominal_4k() -> Optics {
        Optics {
            cam_width: 3840,
            cam_height: 2160,
            fill: 0.9,
            yaw_deg: 2.0,
            pitch_deg: -1.5,
            roll_deg: 0.7,
            offset_x: 0.004,
            offset_y: -0.006,
            blur_sigma: 1.0,
            read_noise: 0.002,
            shot_noise: 0.0002,
            black_level: 0.01,
            ambient: 0.005,
            vignette: 0.15,
            crosstalk: 0.06,
            lens_k1: 0.004,
            white_level: 0.85,
            format: CamFormat::Nv12Full,
            seed: 1,
        }
    }

    /// An idealised camera: no blur, noise, distortion or colour mixing.
    pub fn ideal(cam_width: u32, cam_height: u32) -> Optics {
        Optics {
            cam_width,
            cam_height,
            fill: 0.9,
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            roll_deg: 0.0,
            offset_x: 0.0,
            offset_y: 0.0,
            blur_sigma: 0.0,
            read_noise: 0.0,
            shot_noise: 0.0,
            black_level: 0.0,
            ambient: 0.0,
            vignette: 0.0,
            crosstalk: 0.0,
            lens_k1: 0.0,
            white_level: 0.9,
            format: CamFormat::Nv12Full,
            seed: 1,
        }
    }
}

/// Temporal channel parameters.
#[derive(Debug, Clone)]
pub struct Timing {
    /// Panel refresh rate.
    pub refresh_hz: f64,
    /// Refreshes each data frame is held for (data rate = refresh / hold).
    pub hold: u32,
    pub camera_fps: f64,
    pub exposure_s: f64,
    /// Rolling-shutter read-out time, first to last row.
    pub readout_s: f64,
    /// Time constant of the panel's (exponential) pixel response.
    pub lcd_tau_s: f64,
    /// Share of the refresh period over which the panel is scanned out.
    pub scan_fraction: f64,
    /// Camera clock offset, seconds.
    pub phase_s: f64,
    /// Relative clock error of the camera (e.g. 0.001 = 0.1 % fast).
    pub drift: f64,
    /// Peak hand-shake displacement between frames, camera pixels.
    pub shake_px: f32,
}

impl Timing {
    /// 60 Hz panel, each data frame held for two refreshes, 60 fps camera.
    pub fn hold2_cam60() -> Timing {
        Timing {
            refresh_hz: 60.0,
            hold: 2,
            camera_fps: 60.0,
            exposure_s: 1.0 / 500.0,
            readout_s: 0.008,
            lcd_tau_s: 0.003,
            scan_fraction: 0.95,
            phase_s: 0.0041,
            drift: 0.0007,
            shake_px: 0.6,
        }
    }

    /// 60 Hz panel showing a new data frame every refresh, 120 fps camera.
    pub fn hold1_cam120() -> Timing {
        Timing { hold: 1, camera_fps: 120.0, readout_s: 0.004, exposure_s: 1.0 / 1000.0, ..Self::hold2_cam60() }
    }

    pub fn data_fps(&self) -> f64 {
        self.refresh_hz / self.hold as f64
    }

    /// Row-by-row blending weights of the panel refreshes that contribute to
    /// the capture starting at `t` seconds.
    ///
    /// Returns `(refresh index, weight per display row)` for the three most
    /// recent refreshes. `cam_row_of(display_row)` gives the camera row
    /// (0..1 of the frame height) that images that display row.
    pub fn row_weights(&self, t: f64, rows: usize, cam_row_of: impl Fn(usize) -> f64) -> Vec<(i64, Vec<f32>)> {
        let period = 1.0 / self.refresh_hz;
        let tau = self.lcd_tau_s.max(1e-9);
        let carry = (-period / tau).exp();
        const STEPS: usize = 8;
        let mut lo = i64::MAX;
        let mut per_row: Vec<[(i64, f32); 3]> = Vec::with_capacity(rows);
        for y in 0..rows {
            let start = t + self.readout_s * cam_row_of(y).clamp(0.0, 1.0);
            let lag = y as f64 / rows as f64 * self.scan_fraction * period;
            // weights keyed relative to the newest refresh touched by this row
            let newest = ((start + self.exposure_s - lag) / period).floor() as i64;
            let mut w = [0f64; 3]; // newest, newest-1, newest-2 (and older)
            for s in 0..STEPS {
                let ts = start + self.exposure_s * (s as f64 + 0.5) / STEPS as f64;
                let n = ((ts - lag) / period).floor() as i64;
                let since = ts - lag - n as f64 * period;
                let a = (-since / tau).exp();
                let k = (newest - n) as usize; // 0 or 1
                let parts = [1.0 - a, a * (1.0 - carry), a * carry];
                for (j, p) in parts.iter().enumerate() {
                    w[(k + j).min(2)] += p / STEPS as f64;
                }
            }
            lo = lo.min(newest - 2);
            per_row.push([(newest, w[0] as f32), (newest - 1, w[1] as f32), (newest - 2, w[2] as f32)]);
        }
        let hi = per_row.iter().map(|r| r[0].0).max().unwrap_or(0);
        let mut out: Vec<(i64, Vec<f32>)> = (lo..=hi).map(|n| (n, vec![0f32; rows])).collect();
        for (y, r) in per_row.iter().enumerate() {
            for &(n, w) in r {
                out[(n - lo) as usize].1[y] += w;
            }
        }
        out.retain(|(_, w)| w.iter().any(|v| *v > 1e-4));
        out
    }
}

/// Blend display frames row by row: `out = sum(weight_i[row] * frame_i)`.
pub fn blend_rows(parts: &[(&LinearFrame, &[f32])], out: &mut LinearFrame) {
    let w = out.w;
    out.rgb.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
        row.fill(0.0);
        for (f, wt) in parts {
            let k = wt[y];
            if k > 0.0 {
                for (o, s) in row.iter_mut().zip(&f.rgb[y * w * 3..(y + 1) * w * 3]) {
                    *o += k * s;
                }
            }
        }
    });
}

/// The simulated camera.
pub struct Camera {
    pub optics: Optics,
    disp_w: usize,
    disp_h: usize,
    forward: Homography,
    inverse: Homography,
    a: Vec<f32>,
    b: Vec<f32>,
    oetf: Vec<u8>,
    shots: u64,
}

const OETF_STEPS: usize = 4096;

impl Camera {
    pub fn new(optics: Optics, disp_w: usize, disp_h: usize) -> Camera {
        let (cw, ch) = (optics.cam_width as f64, optics.cam_height as f64);
        // pinhole with a 70 degree horizontal field of view
        let focal = (cw * 0.5) / (35.0f64).to_radians().tan();
        let dist = focal * disp_w as f64 / (optics.fill as f64 * cw);
        let (yaw, pitch, roll) =
            ((optics.yaw_deg as f64).to_radians(), (optics.pitch_deg as f64).to_radians(), (optics.roll_deg as f64).to_radians());
        let project = |x: f64, y: f64| -> [f64; 2] {
            let (px, py, pz) = (x - disp_w as f64 * 0.5, y - disp_h as f64 * 0.5, 0.0);
            // Rx(pitch)
            let (y1, z1) = (py * pitch.cos() - pz * pitch.sin(), py * pitch.sin() + pz * pitch.cos());
            // Ry(yaw)
            let (x2, z2) = (px * yaw.cos() + z1 * yaw.sin(), -px * yaw.sin() + z1 * yaw.cos());
            // Rz(roll)
            let (x3, y3) = (x2 * roll.cos() - y1 * roll.sin(), x2 * roll.sin() + y1 * roll.cos());
            let z = z2 + dist;
            [cw * (0.5 + optics.offset_x as f64) + focal * x3 / z, ch * (0.5 + optics.offset_y as f64) + focal * y3 / z]
        };
        let (w, h) = (disp_w as f64, disp_h as f64);
        let src = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]];
        let dst: Vec<[f64; 2]> = src.iter().map(|p| project(p[0], p[1])).collect();
        let forward = Homography::fit(&src, &dst).expect("non-degenerate view");
        let inverse = Homography::fit(&dst, &src).expect("non-degenerate view");
        let n = optics.cam_width as usize * optics.cam_height as usize * 3;
        let oetf = (0..=OETF_STEPS).map(|i| ((i as f32 / OETF_STEPS as f32).powf(1.0 / 2.2) * 255.0 + 0.5) as u8).collect();
        Camera { optics, disp_w, disp_h, forward, inverse, a: vec![0.0; n], b: vec![0.0; n], oetf, shots: 0 }
    }

    /// Display pixels -> camera pixels (before lens distortion).
    pub fn homography(&self) -> &Homography {
        &self.forward
    }

    /// Camera pixels per display pixel at the centre of the region.
    pub fn scale(&self) -> f64 {
        self.forward.scale_at(self.disp_w as f64 * 0.5, self.disp_h as f64 * 0.5)
    }

    /// Camera row (0..1) that images display row `y` at the region's centre column.
    pub fn cam_row_of(&self, y: usize) -> f64 {
        self.forward.apply(self.disp_w as f64 * 0.5, y as f64 + 0.5).1 / self.optics.cam_height as f64
    }

    /// Photograph `scene` (linear light, display resolution). `shake` shifts
    /// the whole image by that many camera pixels.
    pub fn capture(&mut self, scene: &LinearFrame, shake: (f32, f32)) -> OwnedImage {
        assert_eq!((scene.w, scene.h), (self.disp_w, self.disp_h));
        let o = &self.optics;
        let (cw, ch) = (o.cam_width as usize, o.cam_height as usize);
        let (cx, cy) = (cw as f32 * 0.5, ch as f32 * 0.5);
        let rnorm = 1.0 / (cx * cx + cy * cy);
        let inv = self.inverse.0;
        let (dw, dh) = (self.disp_w, self.disp_h);
        let k1 = o.lens_k1;
        let floor = o.black_level + o.ambient;
        let span = 1.0 - o.black_level;
        let background = o.ambient * 0.5 + 0.004;

        // 1. resample the panel onto the sensor (2x2 supersampling)
        self.a.par_chunks_mut(cw * 3).enumerate().for_each(|(v, row)| {
            for u in 0..cw {
                let mut acc = [0f32; 3];
                for (ou, ov) in [(0.25f32, 0.25f32), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                    let (pu, pv) = (u as f32 + ou - shake.0, v as f32 + ov - shake.1);
                    let (du, dv) = (pu - cx, pv - cy);
                    let k = 1.0 + k1 * (du * du + dv * dv) * rnorm;
                    let (su, sv) = ((cx + du * k) as f64, (cy + dv * k) as f64);
                    let wz = inv[6] * su + inv[7] * sv + inv[8];
                    let x = ((inv[0] * su + inv[1] * sv + inv[2]) / wz) as f32 - 0.5;
                    let y = ((inv[3] * su + inv[4] * sv + inv[5]) / wz) as f32 - 0.5;
                    if x < -0.5 || y < -0.5 || x > dw as f32 - 0.5 || y > dh as f32 - 0.5 {
                        for a in &mut acc {
                            *a += background;
                        }
                        continue;
                    }
                    let (x0, y0) = (x.floor().max(0.0), y.floor().max(0.0));
                    let (fx, fy) = ((x - x0).clamp(0.0, 1.0), (y - y0).clamp(0.0, 1.0));
                    let (x0, y0) = (x0 as usize, y0 as usize);
                    let (x1, y1) = ((x0 + 1).min(dw - 1), (y0 + 1).min(dh - 1));
                    let p = |xx: usize, yy: usize, c: usize| scene.rgb[(yy * dw + xx) * 3 + c];
                    for (c, a) in acc.iter_mut().enumerate() {
                        let top = p(x0, y0, c) * (1.0 - fx) + p(x1, y0, c) * fx;
                        let bot = p(x0, y1, c) * (1.0 - fx) + p(x1, y1, c) * fx;
                        *a += floor + span * (top * (1.0 - fy) + bot * fy);
                    }
                }
                for c in 0..3 {
                    row[u * 3 + c] = acc[c] * 0.25;
                }
            }
        });

        // 2. point-spread function
        if o.blur_sigma > 0.05 {
            let radius = (o.blur_sigma * 2.6).ceil() as usize;
            let mut kernel: Vec<f32> =
                (0..=2 * radius).map(|i| (-((i as f32 - radius as f32).powi(2)) / (2.0 * o.blur_sigma * o.blur_sigma)).exp()).collect();
            let sum: f32 = kernel.iter().sum();
            kernel.iter_mut().for_each(|k| *k /= sum);
            let a = &self.a;
            self.b.par_chunks_mut(cw * 3).enumerate().for_each(|(v, row)| {
                let src = &a[v * cw * 3..(v + 1) * cw * 3];
                for u in 0..cw {
                    let mut acc = [0f32; 3];
                    for (i, k) in kernel.iter().enumerate() {
                        let uu = (u + i).saturating_sub(radius).min(cw - 1);
                        for c in 0..3 {
                            acc[c] += k * src[uu * 3 + c];
                        }
                    }
                    row[u * 3..u * 3 + 3].copy_from_slice(&acc);
                }
            });
            let b = &self.b;
            self.a.par_chunks_mut(cw * 3).enumerate().for_each(|(v, row)| {
                row.fill(0.0);
                for (i, k) in kernel.iter().enumerate() {
                    let vv = (v + i).saturating_sub(radius).min(ch - 1);
                    for (o, s) in row.iter_mut().zip(&b[vv * cw * 3..(vv + 1) * cw * 3]) {
                        *o += k * s;
                    }
                }
            });
        }

        // 3. radiometry, noise, transfer curve, pixel format
        self.shots += 1;
        let seed = o.seed ^ self.shots.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let xt = o.crosstalk;
        let oetf = &self.oetf;
        let a = &self.a;
        let finish = |u: usize, v: usize, rng: &mut u64| -> [u8; 3] {
            let p = &a[(v * cw + u) * 3..(v * cw + u) * 3 + 3];
            let (du, dv) = (u as f32 - cx, v as f32 - cy);
            let gain = o.white_level * (1.0 - o.vignette * (du * du + dv * dv) * rnorm);
            let mean = (p[0] + p[1] + p[2]) * xt;
            let mut out = [0u8; 3];
            let bits = splitmix64(rng);
            for c in 0..3 {
                let lin = (p[c] * (1.0 - 3.0 * xt) + mean) * gain;
                // sum of four 16-bit uniforms: a cheap, near-Gaussian deviate
                let r = (bits >> (c * 16)) & 0xffff;
                let r2 = (bits.rotate_left(23) >> (c * 16)) & 0xffff;
                let r3 = (bits.rotate_left(41) >> (c * 16)) & 0xffff;
                let r4 = (bits.rotate_left(7) >> (c * 16)) & 0xffff;
                let g = ((r + r2 + r3 + r4) as f32 / 65536.0 - 2.0) * 1.732;
                let sigma = (o.read_noise * o.read_noise + o.shot_noise * lin.max(0.0)).sqrt();
                let val = (lin + g * sigma).clamp(0.0, 1.0);
                out[c] = oetf[(val * OETF_STEPS as f32) as usize];
            }
            out
        };
        match o.format {
            CamFormat::Bgra => {
                let mut img = OwnedImage::new_packed(cw as u32, ch as u32, PixelFormat::Bgra8);
                img.data.par_chunks_mut(cw * 4).enumerate().for_each(|(v, row)| {
                    let mut rng = seed ^ (v as u64) << 20;
                    for u in 0..cw {
                        let p = finish(u, v, &mut rng);
                        row[u * 4..u * 4 + 4].copy_from_slice(&[p[2], p[1], p[0], 255]);
                    }
                });
                img
            }
            CamFormat::Nv12Full | CamFormat::Nv12Video => {
                let full = o.format == CamFormat::Nv12Full;
                let mut img = OwnedImage::new_nv12(cw as u32, ch as u32, full);
                let cs = img.chroma_stride;
                img.data.par_chunks_mut(cw * 2).zip(img.chroma.par_chunks_mut(cs)).enumerate().for_each(|(pair, (yrows, crow))| {
                    let mut rng = seed ^ (pair as u64) << 20;
                    let nrows = yrows.len() / cw;
                    for cu in 0..cw.div_ceil(2) {
                        let (mut scb, mut scr, mut n) = (0f32, 0f32, 0f32);
                        for dy in 0..nrows {
                            for dx in 0..2 {
                                let u = cu * 2 + dx;
                                if u >= cw {
                                    continue;
                                }
                                let p = finish(u, pair * 2 + dy, &mut rng);
                                let (r, g, b) = (p[0] as f32, p[1] as f32, p[2] as f32);
                                let y = 0.299 * r + 0.587 * g + 0.114 * b;
                                scb += -0.168_736 * r - 0.331_264 * g + 0.5 * b;
                                scr += 0.5 * r - 0.418_688 * g - 0.081_312 * b;
                                n += 1.0;
                                yrows[dy * cw + u] = if full { y + 0.5 } else { 16.0 + y * (219.0 / 255.0) + 0.5 } as u8;
                            }
                        }
                        let k = if full { 1.0 } else { 224.0 / 255.0 };
                        crow[cu * 2] = (128.0 + scb / n * k + 0.5).clamp(0.0, 255.0) as u8;
                        crow[cu * 2 + 1] = (128.0 + scr / n * k + 0.5).clamp(0.0, 255.0) as u8;
                    }
                });
                img
            }
        }
    }
}

/// Write an image as an 8-bit RGB PNG (for documentation and debugging).
pub fn write_png(path: &std::path::Path, img: &OwnedImage) -> std::io::Result<()> {
    let (w, h) = (img.width as usize, img.height as usize);
    let mut rgb = vec![0u8; w * h * 3];
    match img.format {
        PixelFormat::Gray8 => {
            for i in 0..w * h {
                rgb[i * 3..i * 3 + 3].fill(img.data[i]);
            }
        }
        PixelFormat::Rgb8 => rgb.copy_from_slice(&img.data),
        PixelFormat::Rgba8 | PixelFormat::Bgra8 => {
            let swap = img.format == PixelFormat::Bgra8;
            for i in 0..w * h {
                let p = &img.data[i * 4..i * 4 + 4];
                rgb[i * 3..i * 3 + 3].copy_from_slice(&if swap { [p[2], p[1], p[0]] } else { [p[0], p[1], p[2]] });
            }
        }
        PixelFormat::Nv12 { full_range } => {
            for y in 0..h {
                for x in 0..w {
                    let mut yy = img.data[y * img.stride + x] as f32;
                    let c = &img.chroma[(y / 2) * img.chroma_stride + (x / 2) * 2..];
                    let (mut cb, mut cr) = (c[0] as f32 - 128.0, c[1] as f32 - 128.0);
                    if !full_range {
                        yy = (yy - 16.0) * (255.0 / 219.0);
                        cb *= 255.0 / 224.0;
                        cr *= 255.0 / 224.0;
                    }
                    let px = [yy + 1.402 * cr, yy - 0.344_136 * cb - 0.714_136 * cr, yy + 1.772 * cb];
                    for c in 0..3 {
                        rgb[(y * w + x) * 3 + c] = px[c].clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut enc = png::Encoder::new(file, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut writer = enc.write_header().map_err(std::io::Error::other)?;
    writer.write_image_data(&rgb).map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_weights_sum_to_one_and_tear_in_time() {
        let t = Timing { lcd_tau_s: 0.002, ..Timing::hold2_cam60() };
        for k in 0..40 {
            let w = t.row_weights(k as f64 * 0.0031, 540, |y| y as f64 / 540.0);
            for y in (0..540).step_by(37) {
                let sum: f32 = w.iter().map(|(_, r)| r[y]).sum();
                assert!((sum - 1.0).abs() < 1e-3, "row {y}: {sum}");
            }
            assert!(!w.is_empty() && w.len() <= 4);
        }
        // an instantaneous panel with a global shutter never mixes frames
        let ideal = Timing { lcd_tau_s: 0.0, readout_s: 0.0, exposure_s: 1e-5, scan_fraction: 0.0, ..t };
        let w = ideal.row_weights(0.004, 100, |_| 0.5);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].0, 0);
    }

    #[test]
    fn ideal_camera_reproduces_flat_fields() {
        let mut scene = LinearFrame::new(320, 180);
        for p in scene.rgb.chunks_exact_mut(3) {
            p.copy_from_slice(&[1.0, 0.0, 0.0]);
        }
        let mut cam = Camera::new(Optics { format: CamFormat::Bgra, ..Optics::ideal(640, 360) }, 320, 180);
        assert!((cam.scale() - 1.8).abs() < 0.01);
        let img = cam.capture(&scene, (0.0, 0.0));
        let centre = &img.data[(180 * 640 + 320) * 4..];
        assert!(centre[2] > 235 && centre[1] < 5 && centre[0] < 5, "{:?}", &centre[..4]);
        // outside the panel the image is dark
        assert!(img.data[2] < 30);
    }
}
