//! Instrumented COPIES of the decoder's acquisition code
//! (`photon-decoder/src/finder.rs`: detect / refine / quads and
//! `demod.rs`: read_descriptor) with switches for the fix hypotheses.
//! `DetOpts::orig()` / `QuadOpts::orig()` / `DescOpts::orig()` reproduce the
//! decoder as it was before the acquisition fixes; the `FIX2-diag` variant in
//! `fixes.rs` is what the shipped code does now (checked by `selfcheck`).

use photon_decoder::finder::{BlobScratch, Candidate};
use photon_decoder::geom::Homography;
use photon_decoder::sample::Sampler;
use photon_fec::ReedSolomon;
use photon_protocol::{geometry as g, FrameDescriptor, DESCRIPTOR_CODED_LEN, DESCRIPTOR_LEN, DESCRIPTOR_PARITY};
use rayon::prelude::*;

#[derive(Clone, Copy, Debug)]
pub struct DetOpts {
    /// Search image is box-downsampled to at most this width (orig 1920).
    pub max_w: usize,
    /// 0 = block min/max midpoint (orig), 1 = local mean (box of `mean_r` blocks).
    pub thr: u8,
    /// Minimum local contrast for a block to be binarised at all (orig 24).
    pub contrast: i32,
    /// Also scan columns (orig: rows only).
    pub cols: bool,
    /// 0 = per-run tolerance (orig), 1 = edge-pitch based (insensitive to
    /// symmetric growth of the light or dark runs: blooming, sharpening).
    pub ratio: u8,
    /// Per-run tolerance factor (orig 0.6).
    pub tol: f32,
    pub min_hits: u32,
    /// 0 = orig flood-fill refine, 1 = flood fill with threshold taken from
    /// the finder's own core/ring instead of the window min/max,
    /// 2 = like 1 and falls back to the scan centre if the fill fails.
    pub refine: u8,
    /// Require 1:1:3:1:1 along both diagonals as well.
    pub diag: bool,
    /// Upsample the search image 2x when it is not being downsampled.
    pub up2: bool,
    /// Union of the shipped threshold and a fine local-mean threshold.
    pub dual: bool,
    /// Additionally a medium-scale (+-18 px) local-mean pass.
    pub tri: bool,
    /// Additionally a wide (+-44 px) local-mean pass.
    pub wide: bool,
}

impl DetOpts {
    pub fn orig() -> DetOpts {
        DetOpts { max_w: 1920, thr: 0, contrast: 24, cols: false, ratio: 0, tol: 0.6, min_hits: 2, refine: 0, diag: false, up2: false, dual: false, tri: false, wide: false }
    }
}

#[derive(Default, Clone)]
pub struct Trace {
    /// Raw row/column hits, full-resolution coordinates (x, y, module).
    pub raw: Vec<(f32, f32, f32)>,
    /// Clusters that reached `min_hits`, before refinement.
    pub clusters: Vec<Candidate>,
    pub factor: f32,
}

fn ratio_ok(runs: &[u32; 5], o: &DetOpts) -> Option<f32> {
    let total: u32 = runs.iter().sum();
    if total < 7 {
        return None;
    }
    let r = runs.map(|v| v as f32);
    if o.ratio == 0 {
        let m = total as f32 / 7.0;
        let tol = m * o.tol + 0.5;
        let ok = (r[0] - m).abs() < tol && (r[1] - m).abs() < tol && (r[2] - 3.0 * m).abs() < 3.0 * tol && (r[3] - m).abs() < tol && (r[4] - m).abs() < tol;
        ok.then_some(m)
    } else {
        // edge pitches: (r0+r1) = 2m, (r1+r2) = 4m, (r2+r3) = 4m, (r3+r4) = 2m
        // whatever the (symmetric) edge shift is.
        let m = (r[0] + 2.0 * r[1] + 2.0 * r[2] + 2.0 * r[3] + r[4]) / 12.0;
        let tol = m * o.tol * 0.75 + 0.75;
        let ok = (r[0] + r[1] - 2.0 * m).abs() < tol
            && (r[3] + r[4] - 2.0 * m).abs() < tol
            && (r[1] + r[2] - 4.0 * m).abs() < 1.5 * tol
            && (r[2] + r[3] - 4.0 * m).abs() < 1.5 * tol
            && r[2] > r[1].max(r[3]) * 0.8
            && (r[1] - r[3]).abs() < tol + 0.5 * m
            && (r[0] - r[4]).abs() < tol + 0.5 * m;
        ok.then_some(m)
    }
}

fn cross_check(bin: &[u8], w: usize, h: usize, x: usize, y: usize, dx: i32, dy: i32, max_run: u32) -> Option<([u32; 5], f32)> {
    let at = |i: i32| -> Option<bool> {
        let (px, py) = (x as i32 + dx * i, y as i32 + dy * i);
        (px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h).then(|| bin[py as usize * w + px as usize] != 0)
    };
    if at(0) != Some(true) {
        return None;
    }
    let walk = |sign: i32| -> Option<[u32; 3]> {
        let mut i = sign;
        let mut out = [0u32; 3];
        for (k, want_dark) in [(0usize, true), (1, false), (2, true)] {
            while at(i) == Some(want_dark) {
                out[k] += 1;
                i += sign;
                if out[k] > max_run {
                    return None;
                }
            }
            if k > 0 && out[k] == 0 {
                return None;
            }
        }
        Some(out)
    };
    let neg = walk(-1)?;
    let pos = walk(1)?;
    let runs = [neg[2], neg[1], neg[0] + pos[0] + 1, pos[1], pos[2]];
    let centre = (pos[0] as f32 - neg[0] as f32) * 0.5;
    Some((runs, centre))
}

/// The search image: box-downsampled to at most `max_w` wide, or (with
/// `up2`, when no downsampling is needed) bilinearly upsampled 2x.
/// Returns (luma, w, h, full-resolution pixels per search pixel).
pub fn search_image(s: &Sampler, o: &DetOpts) -> (Vec<u8>, usize, usize, f32) {
    let factor = s.width.div_ceil(o.max_w).max(1);
    if factor == 1 && o.up2 {
        let (w, h) = (s.width * 2, s.height * 2);
        let mut lum = vec![0u8; w * h];
        lum.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            let fy = ((y as f32 + 0.5) * 0.5 - 0.5).clamp(0.0, (s.height - 1) as f32);
            let (y0, ty) = (fy as usize, fy - fy.floor());
            let y1 = (y0 + 1).min(s.height - 1);
            for (x, o) in row.iter_mut().enumerate() {
                let fx = ((x as f32 + 0.5) * 0.5 - 0.5).clamp(0.0, (s.width - 1) as f32);
                let (x0, tx) = (fx as usize, fx - fx.floor());
                let x1 = (x0 + 1).min(s.width - 1);
                let p = |xx: usize, yy: usize| s.luma(xx, yy) as f32;
                *o = ((p(x0, y0) * (1.0 - tx) + p(x1, y0) * tx) * (1.0 - ty) + (p(x0, y1) * (1.0 - tx) + p(x1, y1) * tx) * ty + 0.5) as u8;
            }
        });
        return (lum, w, h, 0.5);
    }
    let (lum, w, h) = s.downsample(factor);
    (lum, w, h, factor as f32)
}

/// Binarise the search image with threshold method `thr`:
/// 0 = midpoint of min/max over 5x5 blocks (shipped), 1 = mean of 3x3 blocks,
/// 2 = fine local mean (box of +-`r` px) minus a small bias.
pub fn binarise(lum: &[u8], w: usize, h: usize, thr_mode: u8, contrast: i32) -> Vec<u8> {
    let mut bin = vec![0u8; w * h];
    if thr_mode >= 2 {
        // integral image; mode 2 = +-5 px box, mode n > 2 = +-n px box
        let r = if thr_mode == 2 { 5usize } else { thr_mode as usize };
        let mut ii = vec![0u32; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut acc = 0u32;
            for x in 0..w {
                acc += lum[y * w + x] as u32;
                ii[(y + 1) * (w + 1) + x + 1] = ii[y * (w + 1) + x + 1] + acc;
            }
        }
        let ii = &ii;
        bin.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
            for (x, b) in row.iter_mut().enumerate() {
                let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
                let sum = ii[y1 * (w + 1) + x1] + ii[y0 * (w + 1) + x0] - ii[y0 * (w + 1) + x1] - ii[y1 * (w + 1) + x0];
                let n = ((x1 - x0) * (y1 - y0)) as u32;
                *b = u8::from((lum[y * w + x] as u32 + 2) * n < sum);
            }
        });
        return bin;
    }
    let bs = (w / 120).max(8);
    let (bw, bh) = (w.div_ceil(bs), h.div_ceil(bs));
    let mut bmin = vec![255u8; bw * bh];
    let mut bmax = vec![0u8; bw * bh];
    let mut bsum = vec![0u32; bw * bh];
    let mut bcnt = vec![0u32; bw * bh];
    for y in 0..h {
        let row = &lum[y * w..(y + 1) * w];
        for (bx, chunk) in row.chunks(bs).enumerate() {
            let i = (y / bs) * bw + bx;
            for &v in chunk {
                bmin[i] = bmin[i].min(v);
                bmax[i] = bmax[i].max(v);
                bsum[i] += v as u32;
            }
            bcnt[i] += chunk.len() as u32;
        }
    }
    let mut thr = vec![0u8; bw * bh];
    for by in 0..bh {
        for bx in 0..bw {
            let (mut lo, mut hi) = (255u8, 0u8);
            let (mut sum, mut cnt) = (0u32, 0u32);
            for ny in by.saturating_sub(2)..(by + 3).min(bh) {
                for nx in bx.saturating_sub(2)..(bx + 3).min(bw) {
                    lo = lo.min(bmin[ny * bw + nx]);
                    hi = hi.max(bmax[ny * bw + nx]);
                }
            }
            for ny in by.saturating_sub(1)..(by + 2).min(bh) {
                for nx in bx.saturating_sub(1)..(bx + 2).min(bw) {
                    sum += bsum[ny * bw + nx];
                    cnt += bcnt[ny * bw + nx];
                }
            }
            let flat = (hi as i32 - lo as i32) < contrast;
            thr[by * bw + bx] = if flat {
                0
            } else if thr_mode == 0 {
                ((lo as u16 + hi as u16) / 2) as u8
            } else {
                (sum / cnt.max(1)) as u8
            };
        }
    }
    bin.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let trow = &thr[(y / bs) * bw..(y / bs + 1) * bw];
        for (x, b) in row.iter_mut().enumerate() {
            *b = u8::from(lum[y * w + x] < trow[x / bs]);
        }
    });
    bin
}

pub fn detect_x(s: &Sampler, o: &DetOpts) -> (Vec<Candidate>, Trace) {
    let mut tr = Trace::default();
    let (lum, w, h, f) = search_image(s, o);
    tr.factor = f;
    if w < 32 || h < 32 {
        return (Vec::new(), tr);
    }
    let mut hits = scan_bin(&binarise(&lum, w, h, o.thr, o.contrast), w, h, o);
    if o.dual {
        // second pass with the fine local threshold: finds finders whose
        // 1-module rings no longer reach the min/max midpoint
        hits.extend(scan_bin(&binarise(&lum, w, h, 2, o.contrast), w, h, o));
    }
    if o.tri {
        // third pass, medium-scale local mean: large finders under glare or
        // next to a much darker / brighter surround
        hits.extend(scan_bin(&binarise(&lum, w, h, 18, o.contrast), w, h, o));
    }
    if o.wide {
        // fourth pass, +-44 px: finder cores up to ~80 search pixels wide
        hits.extend(scan_bin(&binarise(&lum, w, h, 44, o.contrast), w, h, o));
    }
    finish(s, o, hits, f, tr)
}

fn scan_bin(bin: &[u8], w: usize, h: usize, o: &DetOpts) -> Vec<(f32, f32, f32)> {
    let diag_ok = |cx: usize, cy: usize, total: u32| -> bool {
        if !o.diag {
            return true;
        }
        [(1, 1), (1, -1)].iter().all(|&(dx, dy)| cross_check(&bin, w, h, cx, cy, dx, dy, total * 2).and_then(|(r, _)| ratio_ok(&r, o)).is_some())
    };
    // generic line scan: `line(i)` yields the i-th row or column
    let scan = |horizontal: bool| -> Vec<(f32, f32, f32)> {
        let (n_lines, len) = if horizontal { (h, w) } else { (w, h) };
        (0..n_lines)
            .into_par_iter()
            .map(|y| {
                let px = |x: usize| if horizontal { bin[y * w + x] } else { bin[x * w + y] };
                let mut found = Vec::new();
                let mut starts: Vec<u32> = vec![0];
                for x in 1..len {
                    if px(x) != px(x - 1) {
                        starts.push(x as u32);
                    }
                }
                starts.push(len as u32);
                let nruns = starts.len() - 1;
                for i in 0..nruns.saturating_sub(4) {
                    if px(starts[i] as usize) == 0 {
                        continue;
                    }
                    let runs = [
                        starts[i + 1] - starts[i],
                        starts[i + 2] - starts[i + 1],
                        starts[i + 3] - starts[i + 2],
                        starts[i + 4] - starts[i + 3],
                        starts[i + 5] - starts[i + 4],
                    ];
                    let Some(mh) = ratio_ok(&runs, o) else { continue };
                    let total: u32 = runs.iter().sum();
                    let cx = ((starts[i + 2] + starts[i + 3]) / 2) as usize;
                    // image coordinates of the line point
                    let (ix, iy) = if horizontal { (cx, y) } else { (y, cx) };
                    let (pdx, pdy) = if horizontal { (0, 1) } else { (1, 0) };
                    let Some((vr, voff)) = cross_check(&bin, w, h, ix, iy, pdx, pdy, total) else { continue };
                    let Some(mv) = ratio_ok(&vr, o) else { continue };
                    if mv > mh * 2.0 || mh > mv * 2.0 {
                        continue;
                    }
                    let (lim_x, lim_y) = ((w - 1) as f32, (h - 1) as f32);
                    let (jx, jy) = if horizontal {
                        (ix, (iy as f32 + voff).round().clamp(0.0, lim_y) as usize)
                    } else {
                        ((ix as f32 + voff).round().clamp(0.0, lim_x) as usize, iy)
                    };
                    let Some((hr, hoff)) = cross_check(&bin, w, h, jx, jy, pdy, pdx, total * 2) else { continue };
                    if ratio_ok(&hr, o).is_none() {
                        continue;
                    }
                    if !diag_ok(jx, jy, total) {
                        continue;
                    }
                    if horizontal {
                        found.push((jx as f32 + hoff + 0.5, jy as f32 + 0.5, (mh + mv) * 0.5));
                    } else {
                        found.push((jx as f32 + 0.5, jy as f32 + hoff + 0.5, (mh + mv) * 0.5));
                    }
                }
                found
            })
            .flatten_iter()
            .collect()
    };
    let mut hits = scan(true);
    if o.cols {
        hits.extend(scan(false));
    }
    hits
}

fn finish(s: &Sampler, o: &DetOpts, hits: Vec<(f32, f32, f32)>, f: f32, mut tr: Trace) -> (Vec<Candidate>, Trace) {
    tr.raw = hits.iter().map(|&(x, y, m)| (x * f, y * f, m * f)).collect();
    let mut cands: Vec<Candidate> = Vec::new();
    for (x, y, m) in hits {
        if let Some(c) = cands.iter_mut().find(|c| (c.x - x).abs() < c.module * 1.5 && (c.y - y).abs() < c.module * 1.5) {
            let n = c.hits as f32;
            c.x = (c.x * n + x) / (n + 1.0);
            c.y = (c.y * n + y) / (n + 1.0);
            c.module = (c.module * n + m) / (n + 1.0);
            c.hits += 1;
        } else {
            cands.push(Candidate { x, y, module: m, hits: 1 });
        }
    }
    let mut scratch = BlobScratch::default();
    let mut out: Vec<Candidate> = Vec::new();
    for c in cands.into_iter().filter(|c| c.hits >= o.min_hits) {
        let module = c.module * f;
        tr.clusters.push(Candidate { x: c.x * f, y: c.y * f, module, hits: c.hits });
        let r = match o.refine {
            0 => photon_decoder::finder::refine(s, c.x * f, c.y * f, module, &mut scratch),
            1 => refine_local(s, c.x * f, c.y * f, module),
            _ => refine_local(s, c.x * f, c.y * f, module).or(Some(Candidate { x: c.x * f, y: c.y * f, module, hits: 1 })),
        };
        if let Some(r) = r {
            if !out.iter().any(|o| (o.x - r.x).abs() < module && (o.y - r.y).abs() < module) {
                out.push(Candidate { hits: c.hits, ..r });
            }
        }
    }
    out.sort_by(|a, b| b.hits.cmp(&a.hits));
    (out, tr)
}

/// Refinement that thresholds between the finder's own core and light ring
/// (sampled around the seed) rather than between the darkest and brightest
/// pixel of a window that also sees whatever is next to the screen.
pub fn refine_local(s: &Sampler, x: f32, y: f32, module: f32) -> Option<Candidate> {
    let (w, h) = (s.width as i32, s.height as i32);
    let lum = |px: f32, py: f32| -> Option<f32> {
        let (ix, iy) = (px.floor() as i32, py.floor() as i32);
        (ix >= 0 && iy >= 0 && ix < w && iy < h).then(|| s.luma(ix as usize, iy as usize) as f32)
    };
    let core = lum(x, y)?;
    // brightest of the samples on a ring of radius 2 modules (the light ring
    // is at 1.5..2.5 modules along the axes, further along the diagonals)
    let mut ring: Vec<f32> = Vec::new();
    for k in 0..16 {
        let a = k as f32 * std::f32::consts::TAU / 16.0;
        for rr in [1.9f32, 2.3, 2.8] {
            if let Some(v) = lum(x + a.cos() * module * rr, y + a.sin() * module * rr) {
                ring.push(v);
            }
        }
    }
    if ring.len() < 24 {
        return None;
    }
    ring.sort_by(|a, b| a.total_cmp(b));
    let light = ring[ring.len() * 3 / 4];
    if light - core < 20.0 {
        return None;
    }
    let thr = (core + light) * 0.5;
    // flood fill of the core below `thr`, limited to a 4.5 module window
    let half = (module * 4.5).ceil() as i32 + 2;
    let (sx, sy) = (x.floor() as i32, y.floor() as i32);
    let (x0, y0, x1, y1) = ((sx - half).max(0), (sy - half).max(0), (sx + half).min(w - 1), (sy + half).min(h - 1));
    let (ww, wh) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
    if ww < 5 || wh < 5 {
        return None;
    }
    let dark = |xx: usize, yy: usize| (s.luma(x0 as usize + xx, y0 as usize + yy) as f32) < thr;
    let (lx, ly) = ((sx - x0) as usize, (sy - y0) as usize);
    if !dark(lx, ly) {
        return None;
    }
    let mut mask = vec![0u8; ww * wh];
    let mut stack = vec![(lx, ly)];
    mask[ly * ww + lx] = 1;
    let (mut bx0, mut bx1, mut by0, mut by1) = (lx, lx, ly, ly);
    let mut area = 0u32;
    while let Some((px, py)) = stack.pop() {
        if px == 0 || py == 0 || px == ww - 1 || py == wh - 1 {
            return None;
        }
        area += 1;
        bx0 = bx0.min(px);
        bx1 = bx1.max(px);
        by0 = by0.min(py);
        by1 = by1.max(py);
        for (nx, ny) in [(px - 1, py), (px + 1, py), (px, py - 1), (px, py + 1)] {
            let i = ny * ww + nx;
            if mask[i] == 0 && dark(nx, ny) {
                mask[i] = 1;
                stack.push((nx, ny));
            }
        }
    }
    let (bw, bh) = ((bx1 - bx0 + 1) as f32, (by1 - by0 + 1) as f32);
    let side = 3.0 * module;
    if !(bw < bh * 2.0 && bh < bw * 2.0 && bw > side * 0.45 && bw < side * 1.8 && bh > side * 0.45 && bh < side * 1.8 && area as f32 > 0.45 * bw * bh) {
        return None;
    }
    let (cx0, cx1, cy0, cy1) = (bx0.saturating_sub(1), (bx1 + 1).min(ww - 1), by0.saturating_sub(1), (by1 + 1).min(wh - 1));
    let (mut sw, mut swx, mut swy) = (0.0f64, 0.0f64, 0.0f64);
    for yy in cy0..=cy1 {
        for xx in cx0..=cx1 {
            let v = s.luma(x0 as usize + xx, y0 as usize + yy) as f32;
            let wgt = (light - v).max(0.0) as f64;
            sw += wgt;
            swx += wgt * (xx as f64 + 0.5);
            swy += wgt * (yy as f64 + 0.5);
        }
    }
    if sw <= 0.0 {
        return None;
    }
    // module from the scan (the blob side shrinks under blooming)
    Some(Candidate { x: x0 as f32 + (swx / sw) as f32, y: y0 as f32 + (swy / sw) as f32, module, hits: 1 })
}

#[derive(Clone, Copy, Debug)]
pub struct QuadOpts {
    /// Candidates considered (orig 14, sorted by hits).
    pub n_max: usize,
    /// Quads returned (orig 6).
    pub top: usize,
    /// Finder centre offset from the frame corner in modules (orig 4.5) and
    /// finder scale (1 = 7-module finder).
    pub fc: f32,
    pub fscale: f32,
    /// Extra consistency test: the module size predicted at each corner by
    /// the quad's own homography must match the measured finder size.
    pub consistent: bool,
}

impl QuadOpts {
    pub fn orig() -> QuadOpts {
        QuadOpts { n_max: 14, top: 6, fc: 4.5, fscale: 1.0, consistent: false }
    }
}

pub fn corner_modules(fc: f64) -> [[f64; 2]; 4] {
    let (mx, my) = (g::MODULES_X as f64, g::MODULES_Y as f64);
    [[fc, fc], [mx - fc, fc], [mx - fc, my - fc], [fc, my - fc]]
}

pub fn quads_x(cands: &[Candidate], o: &QuadOpts) -> Vec<[Candidate; 4]> {
    let long = g::MODULES_X as f32 - 2.0 * o.fc;
    let short = g::MODULES_Y as f32 - 2.0 * o.fc;
    let n = cands.len().min(o.n_max);
    let mut scored: Vec<(f32, [Candidate; 4])> = Vec::new();
    for a in 0..n {
        for b in a + 1..n {
            for c in b + 1..n {
                for d in c + 1..n {
                    let mut q = [cands[a], cands[b], cands[c], cands[d]];
                    let (mn, mx) = q.iter().fold((f32::MAX, 0.0f32), |(mn, mx), p| (mn.min(p.module), mx.max(p.module)));
                    if mx > mn * 2.5 {
                        continue;
                    }
                    let (cx, cy) = (q.iter().map(|p| p.x).sum::<f32>() / 4.0, q.iter().map(|p| p.y).sum::<f32>() / 4.0);
                    q.sort_by(|p, r| (p.y - cy).atan2(p.x - cx).total_cmp(&(r.y - cy).atan2(r.x - cx)));
                    let side = |i: usize| {
                        let (p, r) = (q[i], q[(i + 1) % 4]);
                        ((p.x - r.x).powi(2) + (p.y - r.y).powi(2)).sqrt()
                    };
                    let (s0, s1, s2, s3) = (side(0), side(1), side(2), side(3));
                    let cross = |i: usize| {
                        let (p, r, t) = (q[i], q[(i + 1) % 4], q[(i + 2) % 4]);
                        (r.x - p.x) * (t.y - r.y) - (r.y - p.y) * (t.x - r.x)
                    };
                    if !(0..4).all(|i| cross(i) > 0.0) {
                        continue;
                    }
                    let m = (mn + mx) * 0.5 / o.fscale;
                    let (la, lb) = if s0 + s2 > s1 + s3 { ((s0 + s2) * 0.5, (s1 + s3) * 0.5) } else { ((s1 + s3) * 0.5, (s0 + s2) * 0.5) };
                    let (el, es) = (la / (long * m), lb / (short * m));
                    if !(0.5..2.0).contains(&el) || !(0.4..2.0).contains(&es) {
                        continue;
                    }
                    let weakest = q.iter().map(|p| p.hits).min().unwrap_or(1).max(1) as f32;
                    let mut score = el.ln().abs() + es.ln().abs() + 0.5 * (mx / mn).ln() + 2.0 / weakest;
                    if o.consistent {
                        // homography from the quad (long side first), then local scale at each corner
                        let first = if s0 >= s1 { 0 } else { 1 };
                        let dst: Vec<[f64; 2]> = (0..4).map(|i| [q[(first + i) % 4].x as f64, q[(first + i) % 4].y as f64]).collect();
                        let cm = corner_modules(o.fc as f64);
                        let Some(hm) = Homography::fit(&cm, &dst) else { continue };
                        let mut worst = 0f32;
                        for i in 0..4 {
                            let pred = hm.scale_at(cm[i][0], cm[i][1]) as f32 * o.fscale;
                            worst = worst.max((q[(first + i) % 4].module / pred).ln().abs());
                        }
                        if worst > 0.45 {
                            continue;
                        }
                        score = worst + 0.5 / weakest;
                    }
                    scored.push((score, q));
                }
            }
        }
    }
    scored.sort_by(|a, b| a.0.total_cmp(&b.0));
    scored.into_iter().take(o.top).map(|(_, q)| q).collect()
}

#[derive(Clone, Copy, Debug)]
pub struct DescOpts {
    pub fc: f32,
    /// 0 = global 5%/95% midpoint (orig); 1 = per-column-block local threshold.
    pub thr: u8,
    /// Sample one pixel per descriptor cell instead of a box of half a module.
    pub point: bool,
    /// 0 = shipped descriptor layout; otherwise cell size in modules of the
    /// experimental centred layout (see `desc_cell_centre_custom`).
    pub cell: f32,
}

impl DescOpts {
    pub fn orig() -> DescOpts {
        DescOpts { fc: 4.5, thr: 0, cell: 0.0, point: false }
    }
}

/// Module coordinates of descriptor cell (c, r) of copy `k` (0 top, 1 bottom).
/// `cell == 0`: the shipped layout. Otherwise the experimental layout:
/// 64 x 4 cells of `cell` modules centred in each strip.
pub fn desc_cell_centre(k: usize, c: u32, r: u32, cell: f32) -> (f64, f64) {
    if cell == 0.0 {
        let (ox, oy) = if k == 0 { (g::DESC_TOP_X, g::DESC_TOP_Y) } else { (g::DESC_BOT_X, g::DESC_BOT_Y) };
        ((ox + c) as f64 + 0.5, (oy + r) as f64 + 0.5)
    } else {
        desc_cell_centre_custom(k, c, r, cell)
    }
}

pub fn desc_cell_centre_custom(k: usize, c: u32, r: u32, cell: f32) -> (f64, f64) {
    let (wm, hm) = (64.0 * cell as f64, 4.0 * cell as f64);
    let ox = (g::MODULES_X as f64 - wm) * 0.5;
    let oy = if k == 0 { (g::STRIP as f64 - hm) * 0.5 } else { g::MODULES_Y as f64 - g::STRIP as f64 + (g::STRIP as f64 - hm) * 0.5 };
    (ox + (c as f64 + 0.5) * cell as f64, oy + (r as f64 + 0.5) * cell as f64)
}

pub fn read_descriptor_x(s: &Sampler, h: &Homography, o: &DescOpts) -> Option<FrameDescriptor> {
    let scale = h.scale_at(g::MODULES_X as f64 / 2.0, g::MODULES_Y as f64 / 2.0) as f32;
    let n = if o.point { 1 } else { ((scale * o.cell.max(1.0) * 0.5).round() as usize).clamp(1, 6) };
    let rs = ReedSolomon::new(DESCRIPTOR_PARITY);
    let cells = (g::DESC_COLS * g::DESC_ROWS) as usize;
    let mut vals = vec![0f32; cells];
    for k in 0..2 {
        for (i, v) in vals.iter_mut().enumerate() {
            let (c, r) = (i as u32 % g::DESC_COLS, i as u32 / g::DESC_COLS);
            let (xm, ym) = desc_cell_centre(k, c, r, o.cell);
            let (u, w) = h.apply(xm, ym);
            *v = s.luma_box(u as f32, w as f32, n);
        }
        let mut cw = [0u8; DESCRIPTOR_CODED_LEN];
        if o.thr == 0 {
            let mut sorted = vals.clone();
            sorted.sort_by(|a, b| a.total_cmp(b));
            let (lo, hi) = (sorted[cells / 20], sorted[cells - 1 - cells / 20]);
            if hi - lo < 16.0 {
                continue;
            }
            let thr = (lo + hi) * 0.5;
            for (i, v) in vals.iter().enumerate() {
                if *v > thr {
                    cw[i / 8] |= 0x80 >> (i % 8);
                }
            }
        } else {
            // threshold per 8-column block (glare / vignetting gradients)
            let cols = g::DESC_COLS as usize;
            for b in 0..cols / 8 {
                let c0 = b.saturating_sub(1) * 8;
                let c1 = ((b + 2) * 8).min(cols);
                let mut loc: Vec<f32> = (0..g::DESC_ROWS as usize).flat_map(|r| (c0..c1).map(move |c| (r, c))).map(|(r, c)| vals[r * cols + c]).collect();
                loc.sort_by(|a, b| a.total_cmp(b));
                let (lo, hi) = (loc[loc.len() / 10], loc[loc.len() - 1 - loc.len() / 10]);
                let thr = (lo + hi) * 0.5;
                for r in 0..g::DESC_ROWS as usize {
                    for c in b * 8..(b + 1) * 8 {
                        let i = r * cols + c;
                        if hi - lo >= 12.0 && vals[i] > thr {
                            cw[i / 8] |= 0x80 >> (i % 8);
                        }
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

/// Acquisition as in `Demodulator::lock`: quads, four rotations, descriptor.
/// Returns corners (TL, TR, BR, BL), the descriptor and the index of the quad used.
pub fn lock_x(s: &Sampler, cands: &[Candidate], qo: &QuadOpts, dopt: &DescOpts) -> Option<([[f32; 2]; 4], FrameDescriptor, usize)> {
    let cm = corner_modules(qo.fc as f64);
    for (qi, q) in quads_x(cands, qo).iter().enumerate() {
        let side = |a: &Candidate, b: &Candidate| (a.x - b.x).powi(2) + (a.y - b.y).powi(2);
        let first = if side(&q[0], &q[1]) >= side(&q[1], &q[2]) { 0 } else { 1 };
        for rot in [first, first + 2, first + 1, first + 3] {
            let mut corners = [[0f32; 2]; 4];
            for i in 0..4 {
                let p = q[(rot + i) % 4];
                corners[i] = [p.x, p.y];
            }
            let dst: Vec<[f64; 2]> = corners.iter().map(|c| [c[0] as f64, c[1] as f64]).collect();
            let Some(h) = Homography::fit(&cm, &dst) else { continue };
            if let Some(d) = read_descriptor_x(s, &h, dopt) {
                return Some((corners, d, qi));
            }
        }
    }
    None
}
