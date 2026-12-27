//! Single-image demodulation: camera pixels in, verified tile packets out.
//!
//! Pipeline (each stage only runs if the previous one succeeded):
//!
//! 1. **Lock** – track the four finder patterns from the previous frame, or
//!    search the whole image for them.
//! 2. **Describe** – read the Reed-Solomon protected frame descriptor from
//!    the service strips; it also resolves the 180-degree ambiguity.
//! 3. **Register** – locate every fiducial of the lattice, refit the
//!    homography on all of them and keep the remaining residuals as a warp
//!    mesh (absorbs lens distortion and rolling-shutter skew).
//! 4. **Sample** – read one normalised value per cell and channel; black and
//!    white levels come from the fiducials, so vignetting cancels.
//! 5. **Equalise** – a 5-tap linear equaliser on the cell grid, trained on
//!    the pilot cells, removes most of the inter-cell blur.
//! 6. **Calibrate** – an affine colour unmixing matrix and per-level
//!    centroids, again from the pilots.
//! 7. **Slice + decode** – hard decisions, de-whitening, Reed-Solomon, CRC.

use crate::finder::{self, BlobScratch, Candidate};
use crate::geom::{solve4, Homography};
use crate::sample::Sampler;
use photon_codec::layout::pilot_symbol;
use photon_codec::{FrameLayout, ImageFrame};
use photon_fec::{ReedSolomon, TileFec};
use photon_protocol::{
    geometry as g, gray_to_binary, open_packet, whiten, FrameDescriptor, PacketHeader, DESCRIPTOR_CODED_LEN,
    DESCRIPTOR_LEN, DESCRIPTOR_PARITY, HEADER_LEN,
};
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

/// Tunables of the demodulator.
#[derive(Debug, Clone, Copy)]
pub struct DemodConfig {
    /// Train and apply the pilot-aided cell-grid equaliser.
    pub equalize: bool,
    /// Fit a per-tile gain/offset correction on top of the global calibration.
    pub per_tile_calibration: bool,
    /// Keep the hard-decision channel bytes of every tile (for BER measurement).
    pub keep_coded: bool,
}

impl Default for DemodConfig {
    fn default() -> Self {
        DemodConfig { equalize: true, per_tile_calibration: true, keep_coded: false }
    }
}

/// One tile that passed error correction and its CRC.
#[derive(Debug, Clone)]
pub struct TilePacket {
    pub tile: u16,
    pub header: PacketHeader,
    /// The whole tile slot: `header | symbol | crc | padding`.
    pub slot: Vec<u8>,
    symbol_size: usize,
}

impl TilePacket {
    /// The fountain symbol carried by this tile.
    pub fn payload(&self) -> &[u8] {
        &self.slot[HEADER_LEN..HEADER_LEN + self.symbol_size]
    }
}

/// Wall-clock cost of each stage, in microseconds.
#[derive(Debug, Default, Clone, Copy)]
pub struct StageTiming {
    pub lock_us: u32,
    pub register_us: u32,
    pub sample_us: u32,
    pub decode_us: u32,
}

/// Everything learned from one captured image.
#[derive(Debug, Default, Clone)]
pub struct FrameResult {
    /// The four finders were found and a descriptor is known.
    pub locked: bool,
    /// The lock was carried over from the previous frame (no full search).
    pub tracked: bool,
    /// Finder centres in image pixels: top-left, top-right, bottom-right, bottom-left.
    pub corners: [[f32; 2]; 4],
    pub descriptor: Option<FrameDescriptor>,
    /// Camera pixels per display pixel at the frame centre.
    pub scale: f32,
    pub tiles_total: usize,
    pub tiles_ok: usize,
    /// Channel bytes repaired by Reed-Solomon in the tiles that decoded.
    pub corrected_bytes: usize,
    /// Channel bytes carried by the tiles that decoded.
    pub coded_bytes: usize,
    pub packets: Vec<TilePacket>,
    /// Hard-decision (still whitened) channel bytes per tile, if requested.
    pub coded: Vec<Vec<u8>>,
    pub fiducials_ok: usize,
    pub fiducials_total: usize,
    /// Trained equaliser tap per channel.
    pub eq_beta: [f32; 3],
    pub timing: StageTiming,
}

struct Track {
    corners: [[f32; 2]; 4],
    module: f32,
    misses: u32,
}

/// Per-descriptor data that never changes between frames.
struct Prepared {
    layout: Arc<FrameLayout>,
    fec: TileFec,
    /// `(cell index, symbol)` of every pilot, tile after tile.
    pilots: Vec<(u32, u8)>,
    /// Range of `pilots` belonging to each tile.
    pilot_ranges: Vec<(usize, usize)>,
    /// Mesh interval and interpolation weight of every cell column / row.
    col_node: Vec<(u16, f32)>,
    row_node: Vec<(u16, f32)>,
    channels: usize,
    levels: usize,
    bits_per_channel: u32,
}

fn node_table(fid: &[u32], fid_cells: u32, count: u32) -> Vec<(u16, f32)> {
    let centre = |i: usize| fid[i] as f32 + fid_cells as f32 * 0.5;
    let last = fid.len() - 2;
    (0..count)
        .map(|c| {
            let p = c as f32 + 0.5;
            let mut i = 0usize;
            while i < last && centre(i + 1) <= p {
                i += 1;
            }
            (i as u16, (p - centre(i)) / (centre(i + 1) - centre(i)))
        })
        .collect()
}

impl Prepared {
    fn new(desc: FrameDescriptor) -> Option<Prepared> {
        let layout = Arc::new(FrameLayout::new(desc).ok()?);
        let modu = desc.modulation;
        let m = modu.palette_size();
        let mut pilots = Vec::new();
        let mut pilot_ranges = Vec::new();
        for (ti, t) in layout.tiles.iter().enumerate() {
            let start = pilots.len();
            for (k, &ci) in t.pilot_cells.iter().enumerate() {
                pilots.push((ci, pilot_symbol(ti, k, m)));
            }
            pilot_ranges.push((start, pilots.len()));
        }
        let channels = if modu.is_color() { 3 } else { 1 };
        let bits_per_channel = modu.bits_per_cell() / channels as u32;
        Some(Prepared {
            fec: layout.tile_fec(),
            col_node: node_table(&layout.fid_x, layout.fid_cells, layout.cols),
            row_node: node_table(&layout.fid_y, layout.fid_cells, layout.rows),
            pilots,
            pilot_ranges,
            channels,
            levels: 1 << bits_per_channel,
            bits_per_channel,
            layout,
        })
    }

    /// Level index (per channel) displayed for symbol `sym`.
    #[inline]
    fn levels_of(&self, sym: u8) -> [usize; 3] {
        let b = self.bits_per_channel;
        let mask = (1u32 << b) - 1;
        let s = sym as u32;
        if self.channels == 3 {
            [
                gray_to_binary((s >> (2 * b)) & mask) as usize,
                gray_to_binary((s >> b) & mask) as usize,
                gray_to_binary(s & mask) as usize,
            ]
        } else {
            [gray_to_binary(s) as usize, 0, 0]
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Node {
    dx: f32,
    dy: f32,
    black: f32,
    gain: f32,
    ok: bool,
}

/// Stateful single-stream demodulator. Feed it consecutive camera frames.
pub struct Demodulator {
    cfg: DemodConfig,
    track: Option<Track>,
    last_desc: Option<FrameDescriptor>,
    prepared: HashMap<FrameDescriptor, Arc<Prepared>>,
    scratch: BlobScratch,
    grid: Vec<f32>,
    grid_eq: Vec<f32>,
}

impl Default for Demodulator {
    fn default() -> Self {
        Self::new(DemodConfig::default())
    }
}

use finder::CORNER_MODULES;

fn corner_homography(corners: &[[f32; 2]; 4]) -> Option<Homography> {
    let dst: Vec<[f64; 2]> = corners.iter().map(|c| [c[0] as f64, c[1] as f64]).collect();
    Homography::fit(&CORNER_MODULES, &dst)
}

impl Demodulator {
    pub fn new(cfg: DemodConfig) -> Demodulator {
        Demodulator {
            cfg,
            track: None,
            last_desc: None,
            prepared: HashMap::new(),
            scratch: BlobScratch::default(),
            grid: Vec::new(),
            grid_eq: Vec::new(),
        }
    }

    pub fn config(&self) -> DemodConfig {
        self.cfg
    }

    /// Forget the geometric lock and the cached descriptor.
    pub fn reset(&mut self) {
        self.track = None;
        self.last_desc = None;
    }

    /// Read the 256-cell descriptor block (either copy) through `h`
    /// (module coordinates -> image pixels), averaging a box of half a module
    /// per cell and slicing at one global midpoint. Used while tracking,
    /// where the geometry is known to be good and averaging suppresses noise.
    fn read_descriptor_box(s: &Sampler, h: &Homography) -> Option<FrameDescriptor> {
        let scale = h.scale_at(g::MODULES_X as f64 / 2.0, g::MODULES_Y as f64 / 2.0) as f32;
        let n = ((scale * 0.5).round() as usize).clamp(1, 6);
        let rs = ReedSolomon::new(DESCRIPTOR_PARITY);
        let cells = (g::DESC_COLS * g::DESC_ROWS) as usize;
        let mut vals = vec![0f32; cells];
        for (ox, oy) in [(g::DESC_TOP_X, g::DESC_TOP_Y), (g::DESC_BOT_X, g::DESC_BOT_Y)] {
            for (i, v) in vals.iter_mut().enumerate() {
                let (c, r) = (i as u32 % g::DESC_COLS, i as u32 / g::DESC_COLS);
                let (u, w) = h.apply((ox + c) as f64 + 0.5, (oy + r) as f64 + 0.5);
                *v = s.luma_box(u as f32, w as f32, n);
            }
            let mut sorted = vals.clone();
            sorted.sort_by(|a, b| a.total_cmp(b));
            let (lo, hi) = (sorted[cells / 20], sorted[cells - 1 - cells / 20]);
            if hi - lo < 16.0 {
                continue;
            }
            let thr = (lo + hi) * 0.5;
            let mut cw = [0u8; DESCRIPTOR_CODED_LEN];
            for (i, v) in vals.iter().enumerate() {
                if *v > thr {
                    cw[i / 8] |= 0x80 >> (i % 8);
                }
            }
            if rs.decode(&mut cw).is_ok() {
                if let Ok(d) = FrameDescriptor::from_bytes(&cw[..DESCRIPTOR_LEN]) {
                    return Some(d);
                }
            }
        }
        None
    }

    /// Read the descriptor block (either copy) through `h` by sampling one
    /// pixel at each cell centre and slicing each 8-column group at the
    /// midpoint of the 10 % / 90 % levels of its 24-column neighbourhood.
    ///
    /// At 3 camera pixels per module a box average mixes a cell with its
    /// neighbours, and one global midpoint fails under glare, vignetting or a
    /// clipped screen. This is the read used for acquisition; Reed-Solomon,
    /// the magic and the CRC reject a read through a wrong quad.
    fn read_descriptor(s: &Sampler, h: &Homography) -> Option<FrameDescriptor> {
        let rs = ReedSolomon::new(DESCRIPTOR_PARITY);
        let (cols, rows) = (g::DESC_COLS as usize, g::DESC_ROWS as usize);
        let mut vals = vec![0f32; cols * rows];
        let mut near: Vec<f32> = Vec::with_capacity(24 * rows);
        for (ox, oy) in [(g::DESC_TOP_X, g::DESC_TOP_Y), (g::DESC_BOT_X, g::DESC_BOT_Y)] {
            for (i, v) in vals.iter_mut().enumerate() {
                let (c, r) = ((i % cols) as u32, (i / cols) as u32);
                let (u, w) = h.apply((ox + c) as f64 + 0.5, (oy + r) as f64 + 0.5);
                *v = s.luma_box(u as f32, w as f32, 1);
            }
            let mut cw = [0u8; DESCRIPTOR_CODED_LEN];
            for b in 0..cols / 8 {
                let (c0, c1) = (b.saturating_sub(1) * 8, ((b + 2) * 8).min(cols));
                near.clear();
                for r in 0..rows {
                    near.extend_from_slice(&vals[r * cols + c0..r * cols + c1]);
                }
                near.sort_by(|a, b| a.total_cmp(b));
                let (lo, hi) = (near[near.len() / 10], near[near.len() - 1 - near.len() / 10]);
                if hi - lo < 12.0 {
                    continue; // flat group: leave its bits clear
                }
                let thr = (lo + hi) * 0.5;
                for r in 0..rows {
                    for c in b * 8..(b + 1) * 8 {
                        let i = r * cols + c;
                        if vals[i] > thr {
                            cw[i / 8] |= 0x80 >> (i % 8);
                        }
                    }
                }
            }
            if rs.decode(&mut cw).is_ok() {
                if let Ok(d) = FrameDescriptor::from_bytes(&cw[..DESCRIPTOR_LEN]) {
                    return Some(d);
                }
            }
        }
        None
    }

    /// Stage 1 + 2: geometry and descriptor.
    fn lock(&mut self, s: &Sampler) -> Option<([[f32; 2]; 4], f32, Homography, FrameDescriptor, bool)> {
        // tracking
        if let Some(t) = &mut self.track {
            let mut corners = [[0f32; 2]; 4];
            let mut module = 0.0;
            let mut ok = true;
            for (i, c) in t.corners.iter().enumerate() {
                match finder::refine(s, c[0], c[1], t.module, &mut self.scratch) {
                    Some(r) => {
                        corners[i] = [r.x, r.y];
                        module += r.module / 4.0;
                    }
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                if let Some(h) = corner_homography(&corners) {
                    let desc = match Self::read_descriptor_box(s, &h).or_else(|| Self::read_descriptor(s, &h)) {
                        Some(d) => {
                            t.misses = 0;
                            Some(d)
                        }
                        None => {
                            t.misses += 1;
                            if t.misses <= 30 { self.last_desc } else { None }
                        }
                    };
                    if let Some(d) = desc {
                        t.corners = corners;
                        t.module = module;
                        return Some((corners, module, h, d, true));
                    }
                }
            }
            self.track = None;
        }
        // acquisition: the cheap block-threshold candidates first, the pooled
        // candidates of all threshold passes only if those give no lock
        let search = finder::Search::new(s)?;
        for stage in 0..2 {
            let cands = if stage == 0 { search.quick(s) } else { search.full(s) };
            for q in finder::quads(&cands) {
                let side = |a: &Candidate, b: &Candidate| (a.x - b.x).powi(2) + (a.y - b.y).powi(2);
                let first = if side(&q[0], &q[1]) >= side(&q[1], &q[2]) { 0 } else { 1 };
                for rot in [first, first + 2, first + 1, first + 3] {
                    let mut corners = [[0f32; 2]; 4];
                    for i in 0..4 {
                        let p = q[(rot + i) % 4];
                        corners[i] = [p.x, p.y];
                    }
                    let Some(h) = corner_homography(&corners) else { continue };
                    if let Some(d) = Self::read_descriptor(s, &h) {
                        let module = q.iter().map(|c| c.module).sum::<f32>() / 4.0;
                        self.track = Some(Track { corners, module, misses: 0 });
                        return Some((corners, module, h, d, false));
                    }
                }
            }
        }
        None
    }

    /// Demodulate one camera image.
    pub fn process(&mut self, img: &ImageFrame) -> FrameResult {
        let mut res = FrameResult::default();
        if img.width < 64 || img.height < 64 {
            return res;
        }
        let s = Sampler::new(img);
        let t0 = Instant::now();
        let Some((corners, _module, h0, desc, tracked)) = self.lock(&s) else {
            res.timing.lock_us = t0.elapsed().as_micros() as u32;
            return res;
        };
        res.timing.lock_us = t0.elapsed().as_micros() as u32;
        res.corners = corners;
        res.tracked = tracked;
        let prep = match self.prepared.get(&desc) {
            Some(p) => p.clone(),
            None => {
                let Some(p) = Prepared::new(desc) else { return res };
                let p = Arc::new(p);
                self.prepared.insert(desc, p.clone());
                p
            }
        };
        self.last_desc = Some(desc);
        res.locked = true;
        res.descriptor = Some(desc);
        let l = &*prep.layout;
        res.tiles_total = l.tiles.len();
        if prep.channels == 3 && !s.has_color() {
            return res; // colour modulation cannot be read from a luma-only image
        }

        // ---- stage 3: fiducial registration -------------------------------
        let t1 = Instant::now();
        let m = l.m as f64;
        let cell = l.cell as f64;
        let (nxn, nyn) = (l.fid_x.len(), l.fid_y.len());
        let node_mod = |i: usize, j: usize| -> (f64, f64) {
            let half = l.fid_cells as f64 * 0.5;
            (
                (l.grid_x0 as f64 + (l.fid_x[i] as f64 + half) * cell) / m,
                (l.grid_y0 as f64 + (l.fid_y[j] as f64 + half) * cell) / m,
            )
        };
        let scale_px = (h0.scale_at(g::MODULES_X as f64 / 2.0, g::MODULES_Y as f64 / 2.0) / m) as f32;
        res.scale = scale_px;
        let fpx = l.fid_cells as f32 * l.cell as f32 * scale_px;
        let core = fpx * 0.5;
        let half_win = (fpx * 0.75).ceil() as i32 + 1;
        let mut measured: Vec<Option<(f32, f32)>> = vec![None; nxn * nyn];
        let locate = |h: &Homography, i: usize, j: usize, scratch: &mut BlobScratch| -> Option<(f32, f32)> {
            let (xm, ym) = node_mod(i, j);
            let (pu, pv) = h.apply(xm, ym);
            let b = finder::dark_blob(&s, pu as f32, pv as f32, half_win, scratch)?;
            let sized = b.w > core * 0.45 && b.w < core * 1.7 && b.h > core * 0.45 && b.h < core * 1.7;
            let near = (b.cx - pu as f32).abs() < fpx * 0.5 && (b.cy - pv as f32).abs() < fpx * 0.5;
            (sized && near && b.area as f32 > 0.5 * b.w * b.h).then_some((b.cx, b.cy))
        };
        for j in 0..nyn {
            for i in 0..nxn {
                measured[j * nxn + i] = locate(&h0, i, j, &mut self.scratch);
            }
        }
        let fit_from = |measured: &[Option<(f32, f32)>]| -> Option<Homography> {
            let mut src: Vec<[f64; 2]> = CORNER_MODULES.to_vec();
            let mut dst: Vec<[f64; 2]> = corners.iter().map(|c| [c[0] as f64, c[1] as f64]).collect();
            for j in 0..nyn {
                for i in 0..nxn {
                    if let Some((u, v)) = measured[j * nxn + i] {
                        let (xm, ym) = node_mod(i, j);
                        src.push([xm, ym]);
                        dst.push([u as f64, v as f64]);
                    }
                }
            }
            (src.len() >= 12).then(|| Homography::fit(&src, &dst)).flatten()
        };
        let mut h = h0;
        if let Some(h1) = fit_from(&measured) {
            h = h1;
            let mut retried = false;
            for j in 0..nyn {
                for i in 0..nxn {
                    if measured[j * nxn + i].is_none() {
                        measured[j * nxn + i] = locate(&h, i, j, &mut self.scratch);
                        retried |= measured[j * nxn + i].is_some();
                    }
                }
            }
            if retried {
                if let Some(h2) = fit_from(&measured) {
                    h = h2;
                }
            }
        }
        // residual mesh + local black / white levels
        let mut nodes = vec![Node::default(); nxn * nyn];
        let nb = ((core * 0.5).round() as usize).clamp(1, 8);
        let nw = ((fpx * 0.125).round() as usize).clamp(1, 4);
        for j in 0..nyn {
            for i in 0..nxn {
                let Some((u, v)) = measured[j * nxn + i] else { continue };
                let (xm, ym) = node_mod(i, j);
                let (pu, pv) = h.apply(xm, ym);
                let black = s.luma_box(u, v, nb);
                let r = fpx * 0.375;
                let white = (s.luma_box(u - r, v, nw) + s.luma_box(u + r, v, nw) + s.luma_box(u, v - r, nw) + s.luma_box(u, v + r, nw)) * 0.25;
                if white - black < 8.0 {
                    continue;
                }
                nodes[j * nxn + i] = Node { dx: u - pu as f32, dy: v - pv as f32, black, gain: white - black, ok: true };
            }
        }
        // reject geometric outliers against the median of their neighbours
        let limit = (fpx * 0.12).max(1.5);
        let snapshot = nodes.clone();
        for j in 0..nyn {
            for i in 0..nxn {
                if !snapshot[j * nxn + i].ok {
                    continue;
                }
                let (mut xs, mut ys) = (Vec::with_capacity(8), Vec::with_capacity(8));
                for (dj, di) in [(-1i32, -1i32), (-1, 0), (-1, 1), (0, -1), (0, 1), (1, -1), (1, 0), (1, 1)] {
                    let (ni, nj) = (i as i32 + di, j as i32 + dj);
                    if ni < 0 || nj < 0 || ni >= nxn as i32 || nj >= nyn as i32 {
                        continue;
                    }
                    let n = snapshot[nj as usize * nxn + ni as usize];
                    if n.ok {
                        xs.push(n.dx);
                        ys.push(n.dy);
                    }
                }
                if xs.len() >= 3 {
                    xs.sort_by(|a, b| a.total_cmp(b));
                    ys.sort_by(|a, b| a.total_cmp(b));
                    let n = snapshot[j * nxn + i];
                    if (n.dx - xs[xs.len() / 2]).abs() > limit || (n.dy - ys[ys.len() / 2]).abs() > limit {
                        nodes[j * nxn + i].ok = false;
                    }
                }
            }
        }
        res.fiducials_total = nodes.len();
        res.fiducials_ok = nodes.iter().filter(|n| n.ok).count();
        res.timing.register_us = t1.elapsed().as_micros() as u32;
        if res.fiducials_ok * 3 < res.fiducials_total {
            return res;
        }
        // fill the gaps from valid neighbours (a few relaxation sweeps)
        for _ in 0..(nxn + nyn) {
            if nodes.iter().all(|n| n.ok) {
                break;
            }
            let prev = nodes.clone();
            for j in 0..nyn {
                for i in 0..nxn {
                    if prev[j * nxn + i].ok {
                        continue;
                    }
                    let mut acc = Node::default();
                    let mut cnt = 0.0f32;
                    for (dj, di) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
                        let (ni, nj) = (i as i32 + di, j as i32 + dj);
                        if ni < 0 || nj < 0 || ni >= nxn as i32 || nj >= nyn as i32 {
                            continue;
                        }
                        let n = prev[nj as usize * nxn + ni as usize];
                        if n.ok {
                            acc.dx += n.dx;
                            acc.dy += n.dy;
                            acc.black += n.black;
                            acc.gain += n.gain;
                            cnt += 1.0;
                        }
                    }
                    if cnt > 0.0 {
                        nodes[j * nxn + i] =
                            Node { dx: acc.dx / cnt, dy: acc.dy / cnt, black: acc.black / cnt, gain: acc.gain / cnt, ok: true };
                    }
                }
            }
        }

        // ---- stage 4: cell sampling ---------------------------------------
        let t2 = Instant::now();
        let nch = prep.channels;
        let (cols, rows) = (l.cols as usize, l.rows as usize);
        let cell_img = l.cell as f32 * scale_px;
        let nbox = ((cell_img * 0.6).round() as usize).clamp(1, 6);
        self.grid.resize(cols * rows * nch, 0.0);
        let hm = h.0;
        let nodes_ref = &nodes;
        let prep_ref = &*prep;
        self.grid.par_chunks_mut(cols * nch).enumerate().for_each(|(r, out)| {
            let (j, sy) = prep_ref.row_node[r];
            let j = j as usize;
            let ym = (l.grid_y0 as f64 + (r as f64 + 0.5) * cell) / m;
            let (au, av, aw) = (hm[1] * ym + hm[2], hm[4] * ym + hm[5], hm[7] * ym + hm[8]);
            for c in 0..cols {
                let (i, sx) = prep_ref.col_node[c];
                let i = i as usize;
                let n00 = nodes_ref[j * nxn + i];
                let n10 = nodes_ref[j * nxn + i + 1];
                let n01 = nodes_ref[(j + 1) * nxn + i];
                let n11 = nodes_ref[(j + 1) * nxn + i + 1];
                let (w00, w10, w01, w11) = ((1.0 - sx) * (1.0 - sy), sx * (1.0 - sy), (1.0 - sx) * sy, sx * sy);
                let mix = |a: f32, b: f32, c: f32, d: f32| a * w00 + b * w10 + c * w01 + d * w11;
                let xm = (l.grid_x0 as f64 + (c as f64 + 0.5) * cell) / m;
                let w = hm[6] * xm + aw;
                let u = ((hm[0] * xm + au) / w) as f32 + mix(n00.dx, n10.dx, n01.dx, n11.dx);
                let v = ((hm[3] * xm + av) / w) as f32 + mix(n00.dy, n10.dy, n01.dy, n11.dy);
                let black = mix(n00.black, n10.black, n01.black, n11.black);
                let inv = 1.0 / mix(n00.gain, n10.gain, n01.gain, n11.gain).max(4.0);
                if nch == 1 {
                    out[c] = (s.luma_box(u, v, nbox) - black) * inv;
                } else {
                    let p = s.ycc(u, v, nbox);
                    out[c * 3] = (p[0] - black) * inv;
                    out[c * 3 + 1] = p[1] * inv;
                    out[c * 3 + 2] = p[2] * inv;
                }
            }
        });
        res.timing.sample_us = t2.elapsed().as_micros() as u32;

        // ---- stage 5: pilot-trained equaliser -----------------------------
        let t3 = Instant::now();
        let grid = &self.grid;
        let lap = |ci: usize, k: usize| -> f32 {
            let (c, r) = (ci % cols, ci / cols);
            let v = grid[ci * nch + k];
            let at = |cc: usize, rr: usize| grid[(rr * cols + cc) * nch + k];
            let left = if c > 0 { at(c - 1, r) } else { v };
            let right = if c + 1 < cols { at(c + 1, r) } else { v };
            let up = if r > 0 { at(c, r - 1) } else { v };
            let down = if r + 1 < rows { at(c, r + 1) } else { v };
            4.0 * v - left - right - up - down
        };
        let palette = l.desc.modulation.palette_size();
        let mut beta = [0f32; 3];
        if self.cfg.equalize {
            for (k, b) in beta.iter_mut().enumerate().take(nch) {
                // within-class statistics of value v and Laplacian L per pilot symbol
                let mut st = vec![[0f64; 5]; palette]; // n, sum v, sum L, sum vL, sum LL
                for &(ci, sym) in &prep.pilots {
                    let v = grid[ci as usize * nch + k] as f64;
                    let lp = lap(ci as usize, k) as f64;
                    let e = &mut st[sym as usize];
                    e[0] += 1.0;
                    e[1] += v;
                    e[2] += lp;
                    e[3] += v * lp;
                    e[4] += lp * lp;
                }
                let (mut cov, mut var) = (0.0, 0.0);
                for e in &st {
                    if e[0] >= 2.0 {
                        cov += e[3] - e[1] * e[2] / e[0];
                        var += e[4] - e[2] * e[2] / e[0];
                    }
                }
                if var > 1e-9 {
                    *b = ((-cov / var) as f32).clamp(0.0, 0.6);
                }
            }
        }
        res.eq_beta = beta;
        let eq: &[f32] = if beta.iter().any(|b| *b > 0.0) {
            self.grid_eq.resize(grid.len(), 0.0);
            self.grid_eq.par_chunks_mut(cols * nch).enumerate().for_each(|(r, out)| {
                for c in 0..cols {
                    let ci = r * cols + c;
                    for k in 0..nch {
                        out[c * nch + k] = grid[ci * nch + k] + beta[k] * lap(ci, k);
                    }
                }
            });
            &self.grid_eq
        } else {
            grid
        };

        // ---- stage 6: calibration from pilots -----------------------------
        let levels = prep.levels;
        let lvl_scale = 1.0 / (levels - 1) as f64;
        let mut ata = [[0f64; 4]; 4];
        let mut atb = [[0f64; 4]; 3];
        for &(ci, sym) in &prep.pilots {
            let mut x = [0f64, 0.0, 0.0, 1.0];
            for k in 0..nch {
                x[k] = eq[ci as usize * nch + k] as f64;
            }
            let lv = prep.levels_of(sym);
            for a in 0..4 {
                for b in 0..4 {
                    ata[a][b] += x[a] * x[b];
                }
                for k in 0..nch {
                    atb[k][a] += x[a] * lv[k] as f64 * lvl_scale;
                }
            }
        }
        for k in nch..3 {
            ata[k][k] = 1.0; // unused inputs: keep the system regular
        }
        for (a, row) in ata.iter_mut().enumerate() {
            row[a] += 1e-9;
        }
        let mut unmix = [[0f32; 4]; 3];
        for k in 0..nch {
            let mut a = ata;
            let mut b = atb[k];
            let Some(sol) = solve4(&mut a, &mut b) else { return res };
            for i in 0..4 {
                unmix[k][i] = sol[i] as f32;
            }
        }
        let apply = |mx: &[[f32; 4]; 3], ci: usize, k: usize| -> f32 {
            let mut y = mx[k][3];
            for i in 0..nch {
                y += mx[k][i] * eq[ci * nch + i];
            }
            y
        };
        // per-level centroids and decision thresholds
        let mut cent = vec![[0f64; 2]; 3 * levels];
        for &(ci, sym) in &prep.pilots {
            let lv = prep.levels_of(sym);
            for k in 0..nch {
                let e = &mut cent[k * levels + lv[k]];
                e[0] += apply(&unmix, ci as usize, k) as f64;
                e[1] += 1.0;
            }
        }
        let centroid = |k: usize, lv: usize| -> f32 {
            let e = cent[k * levels + lv];
            if e[1] > 0.0 { (e[0] / e[1]) as f32 } else { (lv as f64 * lvl_scale) as f32 }
        };
        let mut thr = vec![0f32; 3 * (levels - 1)];
        for k in 0..nch {
            for lv in 0..levels - 1 {
                thr[k * (levels - 1) + lv] = (centroid(k, lv) + centroid(k, lv + 1)) * 0.5;
            }
        }

        // ---- stage 7: slicing, Reed-Solomon, CRC --------------------------
        let bpc = prep.bits_per_channel;
        let bits = l.bits_per_cell;
        let keep = self.cfg.keep_coded;
        let per_tile = self.cfg.per_tile_calibration;
        let packet_len = l.packet_len();
        let decoded: Vec<(Option<(TilePacket, usize)>, Vec<u8>)> = l
            .tiles
            .par_iter()
            .enumerate()
            .map(|(ti, tile)| {
                // optional per-tile gain/offset trim against the global centroids
                let mut mx = unmix;
                if per_tile {
                    let (p0, p1) = prep.pilot_ranges[ti];
                    for k in 0..nch {
                        let (mut n, mut sy, mut st, mut syy, mut syt) = (0f64, 0f64, 0f64, 0f64, 0f64);
                        for &(ci, sym) in &prep.pilots[p0..p1] {
                            let y = apply(&unmix, ci as usize, k) as f64;
                            let t = centroid(k, prep.levels_of(sym)[k]) as f64;
                            n += 1.0;
                            sy += y;
                            st += t;
                            syy += y * y;
                            syt += y * t;
                        }
                        if n < 8.0 {
                            continue;
                        }
                        let var = syy - sy * sy / n;
                        let mut a = if var > 1e-6 { (syt - sy * st / n) / var } else { 1.0 };
                        if !(0.6..=1.6).contains(&a) {
                            a = 1.0;
                        }
                        let b = ((st - a * sy) / n).clamp(-0.3, 0.3);
                        for i in 0..4 {
                            mx[k][i] *= a as f32;
                        }
                        mx[k][3] += b as f32;
                    }
                }
                let mut coded = vec![0u8; l.tile_coded_len];
                let (mut acc, mut nbits, mut next) = (0u32, 0u32, 0usize);
                for &ci in &tile.data_cells[..l.tile_cells_used] {
                    let mut sym = 0u32;
                    for k in 0..nch {
                        let y = apply(&mx, ci as usize, k);
                        let t = &thr[k * (levels - 1)..(k + 1) * (levels - 1)];
                        let mut lv = 0u32;
                        for &edge in t {
                            lv += u32::from(y > edge);
                        }
                        sym = (sym << bpc) | (lv ^ (lv >> 1));
                    }
                    acc = (acc << bits) | sym;
                    nbits += bits;
                    while nbits >= 8 && next < coded.len() {
                        coded[next] = (acc >> (nbits - 8)) as u8;
                        next += 1;
                        nbits -= 8;
                    }
                }
                let kept = if keep { coded.clone() } else { Vec::new() };
                whiten(&mut coded, ti as u16);
                let mut slot = vec![0u8; l.slot_len];
                let out = match prep.fec.decode(&coded, &mut slot) {
                    Ok(fixed) => match open_packet(&slot[..packet_len]) {
                        Ok((header, _)) if header.tile_index as usize == ti => {
                            Some((TilePacket { tile: ti as u16, header, slot, symbol_size: l.symbol_size }, fixed))
                        }
                        _ => None,
                    },
                    Err(_) => None,
                };
                (out, kept)
            })
            .collect();
        for (out, kept) in decoded {
            if let Some((pkt, fixed)) = out {
                res.tiles_ok += 1;
                res.corrected_bytes += fixed;
                res.coded_bytes += l.tile_coded_len;
                res.packets.push(pkt);
            }
            if keep {
                res.coded.push(kept);
            }
        }
        res.timing.decode_us = t3.elapsed().as_micros() as u32;
        res
    }
}
