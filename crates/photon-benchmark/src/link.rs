//! End-to-end link harness: transmitter -> simulated camera -> receiver.

use crate::sim::{blend_rows, Camera, LinearFrame, Optics, Timing};
use photon_codec::PixelOrder;
use photon_decoder::{DemodConfig, Demodulator, RxConfig, RxSession, RxState, RxStatus};
use photon_protocol::splitmix64;
use photon_renderer::{TxScratch, TxSession};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

/// Renders data frames on demand and keeps the most recent ones in linear light.
pub struct FrameSource<'a> {
    tx: &'a TxSession,
    scratch: TxScratch,
    pixels: Vec<u8>,
    cache: HashMap<u32, Arc<LinearFrame>>,
    /// Channel-coded bytes of every cached frame (BER ground truth).
    coded: HashMap<u32, Arc<Vec<u8>>>,
    pub render_seconds: f64,
    pub rendered: u64,
}

impl<'a> FrameSource<'a> {
    pub fn new(tx: &'a TxSession) -> FrameSource<'a> {
        let l = tx.layout();
        FrameSource {
            tx,
            scratch: tx.scratch(),
            pixels: vec![0; (l.width * l.height * 4) as usize],
            cache: HashMap::new(),
            coded: HashMap::new(),
            render_seconds: 0.0,
            rendered: 0,
        }
    }

    pub fn get(&mut self, frame: u32) -> Arc<LinearFrame> {
        if let Some(f) = self.cache.get(&frame) {
            return f.clone();
        }
        let l = self.tx.layout();
        let (w, h) = (l.width as usize, l.height as usize);
        let t0 = Instant::now();
        self.tx.render(frame, &mut self.scratch, &mut self.pixels, w * 4);
        self.render_seconds += t0.elapsed().as_secs_f64();
        self.rendered += 1;
        let lin = Arc::new(LinearFrame::from_pixels(&self.pixels, w, h, w * 4, PixelOrder::Bgra));
        self.cache.retain(|k, _| *k + 4 > frame);
        self.coded.retain(|k, _| *k + 4 > frame);
        self.cache.insert(frame, lin.clone());
        self.coded.insert(frame, Arc::new(self.scratch.coded.clone()));
        lin
    }

    pub fn coded(&self, frame: u32) -> Option<Arc<Vec<u8>>> {
        self.coded.get(&frame).cloned()
    }
}

#[derive(Debug, Clone)]
pub struct LinkConfig {
    pub optics: Optics,
    /// `None`: one clean capture per data frame (no temporal effects).
    pub timing: Option<Timing>,
    /// Data frame rate assumed when `timing` is `None`.
    pub static_fps: f64,
    pub demod: DemodConfig,
    /// Give up after this much simulated time.
    pub max_seconds: f64,
    /// Skip this many seconds of the stream before the camera starts
    /// (a receiver that joins late misses the systematic symbols).
    pub join_after_s: f64,
}

impl LinkConfig {
    pub fn static_link(optics: Optics, fps: f64) -> LinkConfig {
        LinkConfig { optics, timing: None, static_fps: fps, demod: DemodConfig::default(), max_seconds: 600.0, join_after_s: 0.0 }
    }

    pub fn timed(optics: Optics, timing: Timing) -> LinkConfig {
        LinkConfig { optics, static_fps: timing.data_fps(), timing: Some(timing), demod: DemodConfig::default(), max_seconds: 600.0, join_after_s: 0.0 }
    }

    pub fn data_fps(&self) -> f64 {
        self.timing.as_ref().map(|t| t.data_fps()).unwrap_or(self.static_fps)
    }
}

#[derive(Debug, Clone, Default)]
pub struct TransferResult {
    pub status: RxStatus,
    pub success: bool,
    /// Simulated seconds from the start of the stream to completion.
    pub stream_seconds: f64,
    pub captures: u64,
    pub data_frames_shown: u64,
    /// Host wall-clock costs (not part of the simulated link time).
    pub wall_seconds: f64,
    pub render_ms_per_frame: f64,
    pub decode_ms_per_capture: f64,
    pub camera_ms_per_capture: f64,
    pub cpu_seconds: f64,
    pub peak_rss_mb: f64,
    pub scale: f64,
}

/// Process CPU time (user + system) and peak resident set size.
pub fn resource_usage() -> (f64, f64) {
    // SAFETY: getrusage only writes into the struct we hand it.
    unsafe {
        let mut ru: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &mut ru) != 0 {
            return (0.0, 0.0);
        }
        let cpu = ru.ru_utime.tv_sec as f64
            + ru.ru_utime.tv_usec as f64 * 1e-6
            + ru.ru_stime.tv_sec as f64
            + ru.ru_stime.tv_usec as f64 * 1e-6;
        // macOS reports bytes, Linux kilobytes
        let rss = if cfg!(target_os = "macos") { ru.ru_maxrss as f64 / (1 << 20) as f64 } else { ru.ru_maxrss as f64 / 1024.0 };
        (cpu, rss)
    }
}

/// Send the session's object through the simulated link and reconstruct it
/// under `out_dir`.
pub fn run_transfer(tx: &TxSession, cfg: &LinkConfig, out_dir: &Path) -> TransferResult {
    let l = tx.layout().clone();
    let (w, h) = (l.width as usize, l.height as usize);
    let mut cam = Camera::new(cfg.optics.clone(), w, h);
    let mut rx = RxSession::new(RxConfig { output_dir: out_dir.to_path_buf(), demod: cfg.demod });
    let mut src = FrameSource::new(tx);
    let mut blended = LinearFrame::new(w, h);
    let mut res = TransferResult { scale: cam.scale(), ..Default::default() };
    let (cpu0, _) = resource_usage();
    let wall0 = Instant::now();
    let (mut decode_s, mut camera_s) = (0.0f64, 0.0f64);
    let mut rng = cfg.optics.seed ^ 0xD1B5_4A32_D192_ED03;
    let t_end;
    let mut k = 0u64;
    loop {
        let (time, img) = match &cfg.timing {
            None => {
                let time = cfg.join_after_s + k as f64 / cfg.static_fps;
                let frame = (time * cfg.static_fps).round() as u32;
                let lin = src.get(frame);
                let t0 = Instant::now();
                let img = cam.capture(&lin, (0.0, 0.0));
                camera_s += t0.elapsed().as_secs_f64();
                res.data_frames_shown = frame as u64 + 1;
                (time, img)
            }
            Some(tm) => {
                let time = cfg.join_after_s + tm.phase_s + k as f64 / (tm.camera_fps * (1.0 + tm.drift));
                let weights = tm.row_weights(time, h, |y| cam.cam_row_of(y));
                let mut merged: Vec<(u32, Vec<f32>)> = Vec::new();
                for (refresh, wt) in weights {
                    let frame = (refresh.max(0) as u64 / tm.hold as u64) as u32;
                    match merged.iter_mut().find(|(f, _)| *f == frame) {
                        Some((_, acc)) => acc.iter_mut().zip(&wt).for_each(|(a, b)| *a += b),
                        None => merged.push((frame, wt)),
                    }
                }
                let frames: Vec<Arc<LinearFrame>> = {
                    let mut ids: Vec<u32> = merged.iter().map(|(f, _)| *f).collect();
                    ids.sort_unstable();
                    let fetched: HashMap<u32, Arc<LinearFrame>> = ids.iter().map(|&f| (f, src.get(f))).collect();
                    merged.iter().map(|(f, _)| fetched[f].clone()).collect()
                };
                res.data_frames_shown = merged.iter().map(|(f, _)| *f as u64 + 1).max().unwrap_or(0);
                let shake = {
                    let a = (splitmix64(&mut rng) >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
                    let b = (splitmix64(&mut rng) >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
                    (a * 2.0 * tm.shake_px, b * 2.0 * tm.shake_px)
                };
                let t0 = Instant::now();
                let img = if merged.len() == 1 {
                    cam.capture(&frames[0], shake)
                } else {
                    let parts: Vec<(&LinearFrame, &[f32])> = frames.iter().zip(&merged).map(|(f, (_, wt))| (&**f, &wt[..])).collect();
                    blend_rows(&parts, &mut blended);
                    cam.capture(&blended, shake)
                };
                camera_s += t0.elapsed().as_secs_f64();
                (time, img)
            }
        };
        let t0 = Instant::now();
        let report = rx.push_frame(&img.view(), time);
        decode_s += t0.elapsed().as_secs_f64();
        k += 1;
        if matches!(report.state, RxState::Complete | RxState::Failed) || time - cfg.join_after_s > cfg.max_seconds {
            t_end = time;
            break;
        }
    }
    let (cpu1, rss) = resource_usage();
    res.status = rx.status().clone();
    res.success = res.status.state == RxState::Complete;
    res.stream_seconds = t_end;
    res.captures = k;
    res.wall_seconds = wall0.elapsed().as_secs_f64();
    res.render_ms_per_frame = src.render_seconds * 1e3 / src.rendered.max(1) as f64;
    res.decode_ms_per_capture = decode_s * 1e3 / k.max(1) as f64;
    res.camera_ms_per_capture = camera_s * 1e3 / k.max(1) as f64;
    res.cpu_seconds = cpu1 - cpu0;
    res.peak_rss_mb = rss;
    res
}

/// Result of photographing single frames through a static channel.
#[derive(Debug, Clone, Default)]
pub struct ProbeResult {
    pub frames: u32,
    pub locked: u32,
    pub tiles_total: u64,
    pub tiles_ok: u64,
    /// Bit errors / bits compared, before any error correction.
    pub bit_errors: u64,
    pub bits: u64,
    pub scale: f64,
    pub eq_beta: f32,
    pub decode_ms: f64,
}

impl ProbeResult {
    pub fn ber(&self) -> f64 {
        if self.bits == 0 { f64::NAN } else { self.bit_errors as f64 / self.bits as f64 }
    }
    pub fn tile_rate(&self) -> f64 {
        if self.tiles_total == 0 { 0.0 } else { self.tiles_ok as f64 / self.tiles_total as f64 }
    }
}

/// Photograph `frames` consecutive data frames one at a time (no temporal
/// mixing) and compare the hard decisions with what was displayed.
pub fn probe(tx: &TxSession, optics: &Optics, demod: DemodConfig, frames: u32) -> ProbeResult {
    let l = tx.layout().clone();
    let mut cam = Camera::new(optics.clone(), l.width as usize, l.height as usize);
    let mut src = FrameSource::new(tx);
    let mut out = ProbeResult { frames, scale: cam.scale(), ..Default::default() };
    let mut decode_s = 0.0;
    for f in 0..frames {
        let lin = src.get(f);
        let img = cam.capture(&lin, (0.0, 0.0));
        // a fresh demodulator per frame: every frame pays for acquisition
        let mut dem = Demodulator::new(DemodConfig { keep_coded: true, ..demod });
        let t0 = Instant::now();
        let r = dem.process(&img.view());
        decode_s += t0.elapsed().as_secs_f64();
        out.tiles_total += l.tile_count() as u64;
        if !r.locked {
            continue;
        }
        out.locked += 1;
        out.tiles_ok += r.tiles_ok as u64;
        out.eq_beta = r.eq_beta[0];
        let truth = src.coded(f).expect("just rendered");
        for (ti, got) in r.coded.iter().enumerate() {
            let want = &truth[ti * l.tile_coded_len..(ti + 1) * l.tile_coded_len];
            out.bit_errors += got.iter().zip(want).map(|(a, b)| (a ^ b).count_ones() as u64).sum::<u64>();
            out.bits += want.len() as u64 * 8;
        }
    }
    out.decode_ms = decode_s * 1e3 / frames.max(1) as f64;
    out
}
