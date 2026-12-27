//! Locating the four corner finder patterns.
//!
//! A finder is a 7x7-module concentric square (dark ring, light ring, 3x3
//! dark core) whose cross-section through the centre has the run-length
//! signature 1:1:3:1:1 at any rotation. Acquisition scans a reduced-size
//! luma image for that signature; afterwards the finders are *tracked* from
//! frame to frame by flood-filling the dark core near its last position,
//! which costs microseconds instead of a full-image search.

use crate::geom::Homography;
use crate::sample::Sampler;
use rayon::prelude::*;

/// A connected dark region and its sub-pixel centroid.
#[derive(Debug, Clone, Copy)]
pub struct Blob {
    pub cx: f32,
    pub cy: f32,
    pub w: f32,
    pub h: f32,
    pub area: u32,
    pub lo: f32,
    pub hi: f32,
}

/// Reusable scratch memory for [`dark_blob`].
#[derive(Default)]
pub struct BlobScratch {
    mask: Vec<u8>,
    stack: Vec<(u16, u16)>,
}

/// Flood-fill the dark region containing `(x, y)`.
///
/// The threshold is the midpoint of the darkest and brightest pixel inside a
/// square window of half-size `half` around the seed. Returns `None` if the
/// seed is not dark, the window has no contrast, or the region is not fully
/// enclosed by light pixels inside the window.
pub fn dark_blob(s: &Sampler, x: f32, y: f32, half: i32, scratch: &mut BlobScratch) -> Option<Blob> {
    let (sx, sy) = (x.floor() as i32, y.floor() as i32);
    let (w, h) = (s.width as i32, s.height as i32);
    let (x0, y0) = ((sx - half).max(0), (sy - half).max(0));
    let (x1, y1) = ((sx + half).min(w - 1), (sy + half).min(h - 1));
    if sx < x0 || sx > x1 || sy < y0 || sy > y1 || x1 - x0 < 4 || y1 - y0 < 4 {
        return None;
    }
    let (ww, wh) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
    let (mut lo, mut hi) = (255u8, 0u8);
    for yy in y0..=y1 {
        for xx in x0..=x1 {
            let v = s.luma(xx as usize, yy as usize);
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    if hi - lo < 24 {
        return None;
    }
    let thr = ((lo as u16 + hi as u16) / 2) as u8;
    let dark = |xx: usize, yy: usize| s.luma(x0 as usize + xx, y0 as usize + yy) < thr;
    let (lx, ly) = ((sx - x0) as usize, (sy - y0) as usize);
    if !dark(lx, ly) {
        return None;
    }
    scratch.mask.clear();
    scratch.mask.resize(ww * wh, 0);
    scratch.stack.clear();
    scratch.stack.push((lx as u16, ly as u16));
    scratch.mask[ly * ww + lx] = 1;
    let (mut bx0, mut bx1, mut by0, mut by1) = (lx, lx, ly, ly);
    let mut area = 0u32;
    while let Some((px, py)) = scratch.stack.pop() {
        let (px, py) = (px as usize, py as usize);
        if px == 0 || py == 0 || px == ww - 1 || py == wh - 1 {
            return None; // leaks out of the window: not an enclosed mark
        }
        area += 1;
        bx0 = bx0.min(px);
        bx1 = bx1.max(px);
        by0 = by0.min(py);
        by1 = by1.max(py);
        for (nx, ny) in [(px - 1, py), (px + 1, py), (px, py - 1), (px, py + 1)] {
            let i = ny * ww + nx;
            if scratch.mask[i] == 0 && dark(nx, ny) {
                scratch.mask[i] = 1;
                scratch.stack.push((nx as u16, ny as u16));
            }
        }
    }
    // sub-pixel centroid of "darkness" over the bounding box plus one pixel
    let (cx0, cx1) = (bx0.saturating_sub(1), (bx1 + 1).min(ww - 1));
    let (cy0, cy1) = (by0.saturating_sub(1), (by1 + 1).min(wh - 1));
    let (mut sw, mut swx, mut swy) = (0.0f64, 0.0f64, 0.0f64);
    for yy in cy0..=cy1 {
        for xx in cx0..=cx1 {
            let v = s.luma(x0 as usize + xx, y0 as usize + yy);
            let wgt = (hi - v) as f64;
            sw += wgt;
            swx += wgt * (xx as f64 + 0.5);
            swy += wgt * (yy as f64 + 0.5);
        }
    }
    if sw <= 0.0 {
        return None;
    }
    Some(Blob {
        cx: x0 as f32 + (swx / sw) as f32,
        cy: y0 as f32 + (swy / sw) as f32,
        w: (bx1 - bx0 + 1) as f32,
        h: (by1 - by0 + 1) as f32,
        area,
        lo: lo as f32,
        hi: hi as f32,
    })
}

/// A finder candidate in full-resolution image coordinates.
#[derive(Debug, Clone, Copy)]
pub struct Candidate {
    pub x: f32,
    pub y: f32,
    /// Estimated module side in image pixels.
    pub module: f32,
    pub hits: u32,
}

/// Does a dark-light-dark-light-dark run sequence look like a 1:1:3:1:1 finder
/// cross-section? Returns the module size in pixels.
///
/// Blur, display gamma and the binarisation threshold move both edges of a
/// ring the same way: dark runs shrink and light runs grow (or the reverse)
/// by the same amount. The sum of two adjacent runs (an edge pitch) does not
/// change under such a shift, so the test is made on those sums: 2, 4, 4 and
/// 2 modules. Testing each run on its own rejects true finders at 3 camera
/// pixels per module, where nominal 3:3:9:3:3 runs binarise as 1:5:8:4:1.
fn ratio_ok(runs: &[u32; 5]) -> Option<f32> {
    let total: u32 = runs.iter().sum();
    if total < 7 {
        return None;
    }
    let r = runs.map(|v| v as f32);
    let m = (r[0] + 2.0 * r[1] + 2.0 * r[2] + 2.0 * r[3] + r[4]) / 12.0;
    let tol = m * 0.45 + 0.75;
    let ok = (r[0] + r[1] - 2.0 * m).abs() < tol
        && (r[3] + r[4] - 2.0 * m).abs() < tol
        && (r[1] + r[2] - 4.0 * m).abs() < 1.5 * tol
        && (r[2] + r[3] - 4.0 * m).abs() < 1.5 * tol
        && r[2] > r[1].max(r[3]) * 0.8
        && (r[1] - r[3]).abs() < tol + 0.5 * m
        && (r[0] - r[4]).abs() < tol + 0.5 * m;
    ok.then_some(m)
}

/// Walk from `(x, y)` in direction `(dx, dy)` and its opposite, measuring the
/// five runs dark-light-DARK-light-dark around a dark starting pixel.
/// Returns the runs and the centre offset along the walking direction.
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

/// Binarise with the midpoint of the darkest and brightest pixel in a 5x5
/// neighbourhood of blocks. Unlike a local mean it does not care how much of
/// the neighbourhood is dark surround, which matters for the finders because
/// they sit in the corners of the frame.
fn binarise_blocks(lum: &[u8], w: usize, h: usize) -> Vec<u8> {
    let bs = (w / 120).max(8);
    let (bw, bh) = (w.div_ceil(bs), h.div_ceil(bs));
    let mut bmin = vec![255u8; bw * bh];
    let mut bmax = vec![0u8; bw * bh];
    bmin.par_chunks_mut(bw).zip(bmax.par_chunks_mut(bw)).enumerate().for_each(|(by, (mn, mx))| {
        for y in by * bs..((by + 1) * bs).min(h) {
            for (bx, chunk) in lum[y * w..(y + 1) * w].chunks(bs).enumerate() {
                for &v in chunk {
                    mn[bx] = mn[bx].min(v);
                    mx[bx] = mx[bx].max(v);
                }
            }
        }
    });
    let mut thr = vec![0u8; bw * bh];
    for by in 0..bh {
        for bx in 0..bw {
            let (mut lo, mut hi) = (255u8, 0u8);
            for ny in by.saturating_sub(2)..(by + 3).min(bh) {
                for nx in bx.saturating_sub(2)..(bx + 3).min(bw) {
                    lo = lo.min(bmin[ny * bw + nx]);
                    hi = hi.max(bmax[ny * bw + nx]);
                }
            }
            // flat neighbourhoods contain nothing dark
            thr[by * bw + bx] = if hi - lo >= 24 { ((lo as u16 + hi as u16) / 2) as u8 } else { 0 };
        }
    }
    let mut bin = vec![0u8; w * h];
    bin.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let trow = &thr[(y / bs) * bw..(y / bs + 1) * bw];
        for (x, b) in row.iter_mut().enumerate() {
            *b = u8::from(lum[y * w + x] < trow[x / bs]);
        }
    });
    bin
}

/// Summed-area table of `lum` with a zero first row and column:
/// `(w + 1) x (h + 1)` entries.
fn integral_image(lum: &[u8], w: usize, h: usize) -> Vec<u32> {
    let iw = w + 1;
    let mut ii = vec![0u32; iw * (h + 1)];
    ii[iw..].par_chunks_mut(iw).zip(lum.par_chunks(w)).for_each(|(out, row)| {
        let mut acc = 0u32;
        for (o, &v) in out[1..].iter_mut().zip(row) {
            acc += v as u32;
            *o = acc;
        }
    });
    for y in 2..=h {
        let (prev, cur) = ii.split_at_mut(y * iw);
        for (c, p) in cur[..iw].iter_mut().zip(&prev[(y - 1) * iw..]) {
            *c += *p;
        }
    }
    ii
}

/// Binarise against the mean of a `(2r + 1)`-pixel box: dark if more than 2
/// below it. `ii` is the [`integral_image`] of `lum`.
fn binarise_local_mean(lum: &[u8], ii: &[u32], w: usize, h: usize, r: usize) -> Vec<u8> {
    let iw = w + 1;
    let mut bin = vec![0u8; w * h];
    bin.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
        let (top, bot) = (&ii[y0 * iw..(y0 + 1) * iw], &ii[y1 * iw..(y1 + 1) * iw]);
        let lrow = &lum[y * w..(y + 1) * w];
        let rows = (y1 - y0) as u32;
        for (x, b) in row.iter_mut().enumerate() {
            let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
            let sum = bot[x1] + top[x0] - top[x1] - bot[x0];
            let n = (x1 - x0) as u32 * rows;
            *b = u8::from((lrow[x] as u32 + 2) * n < sum);
        }
    });
    bin
}

/// Horizontal run-length scan of a binarised image for the finder signature,
/// confirmed by a vertical and a second horizontal cross-section.
/// Returns `(x, y, module)` per hit, in scan order.
fn scan_rows(bin: &[u8], w: usize, h: usize) -> Vec<(f32, f32, f32)> {
    let rows: Vec<Vec<(f32, f32, f32)>> = (0..h)
        .into_par_iter()
        .map(|y| {
            let row = &bin[y * w..(y + 1) * w];
            let mut found = Vec::new();
            // run starts: positions where the value changes
            let mut starts: Vec<u32> = vec![0];
            for x in 1..w {
                if row[x] != row[x - 1] {
                    starts.push(x as u32);
                }
            }
            starts.push(w as u32);
            let nruns = starts.len() - 1;
            for i in 0..nruns.saturating_sub(4) {
                if row[starts[i] as usize] == 0 {
                    continue;
                }
                let runs = [
                    starts[i + 1] - starts[i],
                    starts[i + 2] - starts[i + 1],
                    starts[i + 3] - starts[i + 2],
                    starts[i + 4] - starts[i + 3],
                    starts[i + 5] - starts[i + 4],
                ];
                let Some(mh) = ratio_ok(&runs) else { continue };
                let total: u32 = runs.iter().sum();
                let cx = ((starts[i + 2] + starts[i + 3]) / 2) as usize;
                let Some((vr, voff)) = cross_check(bin, w, h, cx, y, 0, 1, total) else { continue };
                let Some(mv) = ratio_ok(&vr) else { continue };
                if mv > mh * 2.0 || mh > mv * 2.0 {
                    continue;
                }
                let cy = (y as f32 + voff).round().clamp(0.0, (h - 1) as f32) as usize;
                let Some((hr, hoff)) = cross_check(bin, w, h, cx, cy, 1, 0, total * 2) else { continue };
                if ratio_ok(&hr).is_none() {
                    continue;
                }
                found.push((cx as f32 + hoff + 0.5, cy as f32 + 0.5, (mh + mv) * 0.5));
            }
            found
        })
        .collect();
    rows.into_iter().flatten().collect()
}

/// Box radii, in search-image pixels, of the local-mean threshold passes that
/// run beside the block min/max pass.
///
/// * 5: a one-module ring at 3 camera pixels per module only dips part of
///   the way to black and never crosses a min/max midpoint.
/// * 18 and 44: large finders next to glare, a bright room or a much darker
///   bezel, where the block min or max comes from outside the screen.
const MEAN_RADII: [usize; 3] = [5, 18, 44];

/// The reduced-size search image of one camera frame together with the scan
/// hits of the block-threshold pass.
///
/// Acquisition is staged because it runs on every frame until a lock is
/// found: [`Search::quick`] costs about as much as the whole search did
/// before the local-mean passes existed and is enough for a sharp, well
/// framed screen; [`Search::full`] adds the three local-mean passes and is
/// only needed when the quick candidates do not lead to a lock.
pub struct Search {
    lum: Vec<u8>,
    w: usize,
    h: usize,
    factor: usize,
    block_hits: Vec<(f32, f32, f32)>,
}

impl Search {
    /// Downsample `s` and run the block min/max pass. `None` if the image is
    /// too small to search.
    pub fn new(s: &Sampler) -> Option<Search> {
        let factor = s.width.div_ceil(1920).max(1);
        let (lum, w, h) = s.downsample(factor);
        if w < 32 || h < 32 {
            return None;
        }
        let block_hits = scan_rows(&binarise_blocks(&lum, w, h), w, h);
        Some(Search { lum, w, h, factor, block_hits })
    }

    /// Candidates from the block-threshold pass alone.
    pub fn quick(&self, s: &Sampler) -> Vec<Candidate> {
        candidates(s, self.factor, self.block_hits.iter().copied())
    }

    /// Candidates from all four threshold passes (block min/max and the
    /// three local-mean scales). The scan hits of all passes are pooled
    /// before clustering, so a finder only has to survive one of them.
    pub fn full(&self, s: &Sampler) -> Vec<Candidate> {
        let (lum, w, h) = (&self.lum[..], self.w, self.h);
        // The summed-area table is u32: skip the local-mean passes for images
        // whose total could overflow it (far larger than any camera frame).
        if (w as u64) * (h as u64) * 255 > u32::MAX as u64 {
            return self.quick(s);
        }
        let ii = integral_image(lum, w, h);
        let mean_hits: Vec<Vec<(f32, f32, f32)>> =
            MEAN_RADII.par_iter().map(|&r| scan_rows(&binarise_local_mean(lum, &ii, w, h, r), w, h)).collect();
        // pooled in pass order: block, then the local means by radius
        candidates(s, self.factor, self.block_hits.iter().copied().chain(mean_hits.into_iter().flatten()))
    }
}

/// Full-image acquisition in one call: every plausible finder pattern in the
/// frame, from all threshold passes ([`Search::full`]).
pub fn detect(s: &Sampler) -> Vec<Candidate> {
    Search::new(s).map(|search| search.full(s)).unwrap_or_default()
}

/// Cluster scan hits (search-image coordinates) and refine each cluster with
/// at least two hits at full resolution. Strongest candidates first.
fn candidates(s: &Sampler, factor: usize, hits: impl Iterator<Item = (f32, f32, f32)>) -> Vec<Candidate> {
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
    // Refine at full resolution; this also rejects most accidental matches.
    // The local-mean passes produce hundreds of clusters in the data area,
    // so the flood fills run in parallel; the order is kept.
    let f = factor as f32;
    cands.retain(|c| c.hits >= 2);
    let refined: Vec<Option<Candidate>> =
        cands.par_iter().map_init(BlobScratch::default, |scratch, c| refine(s, c.x * f, c.y * f, c.module * f, scratch)).collect();
    let mut out: Vec<Candidate> = Vec::new();
    for (c, r) in cands.iter().zip(refined) {
        let module = c.module * f;
        if let Some(r) = r {
            if !out.iter().any(|o| (o.x - r.x).abs() < module && (o.y - r.y).abs() < module) {
                out.push(Candidate { hits: c.hits, ..r });
            }
        }
    }
    out.sort_by(|a, b| b.hits.cmp(&a.hits));
    out
}

/// Sub-pixel centre of the finder whose 3x3-module core contains (or lies
/// within about one module of) `(x, y)`.
pub fn refine(s: &Sampler, x: f32, y: f32, module: f32, scratch: &mut BlobScratch) -> Option<Candidate> {
    let half = (module * 4.5).ceil() as i32 + 2;
    let step = module * 1.1;
    const SEEDS: [(f32, f32); 9] =
        [(0.0, 0.0), (1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)];
    for (ox, oy) in SEEDS {
        let Some(b) = dark_blob(s, x + ox * step, y + oy * step, half, scratch) else { continue };
        let side = 3.0 * module;
        let square = b.w < b.h * 2.0 && b.h < b.w * 2.0;
        let sized = b.w > side * 0.55 && b.w < side * 1.7 && b.h > side * 0.55 && b.h < side * 1.7;
        if square && sized && b.area as f32 > 0.5 * b.w * b.h {
            return Some(Candidate { x: b.cx, y: b.cy, module: (b.w + b.h) / 6.0, hits: 1 });
        }
    }
    None
}

/// Finder centres in module coordinates: top-left, top-right, bottom-right,
/// bottom-left.
pub const CORNER_MODULES: [[f64; 2]; 4] = {
    use photon_protocol::geometry as g;
    let (fc, mx, my) = (g::FINDER_CENTER as f64, g::MODULES_X as f64, g::MODULES_Y as f64);
    [[fc, fc], [mx - fc, fc], [mx - fc, my - fc], [fc, my - fc]]
};

/// Candidates considered by [`quads`], strongest first.
const QUAD_CANDIDATES: usize = 40;
/// Quads returned by [`quads`].
const QUAD_LIMIT: usize = 60;
/// Largest accepted `|ln(measured module / module predicted by the quad)|`
/// at any corner.
const QUAD_MODULE_TOLERANCE: f32 = 0.45;

/// Candidate corner quadrilaterals, best first. Each quad lists its points
/// clockwise on screen, starting at an arbitrary corner.
///
/// Four points only form a frame if the perspective they imply agrees with
/// the size of each finder: the homography fitted to the quad predicts a
/// module size at every corner, and a quad is dropped when any finder's
/// measured module differs from that prediction by more than a factor of
/// e^0.45. The remaining quads are ordered by that error. This is what keeps
/// the larger candidate pool of the pooled threshold passes from producing
/// wrong quads.
pub fn quads(cands: &[Candidate]) -> Vec<[Candidate; 4]> {
    use photon_protocol::geometry as g;
    let long = g::MODULES_X as f32 - 2.0 * g::FINDER_CENTER;
    let short = g::MODULES_Y as f32 - 2.0 * g::FINDER_CENTER;
    let n = cands.len().min(QUAD_CANDIDATES);
    let mut scored: Vec<(f32, [Candidate; 4])> = Vec::new();
    for a in 0..n {
        for b in a + 1..n {
            for c in b + 1..n {
                for d in c + 1..n {
                    let mut q = [cands[a], cands[b], cands[c], cands[d]];
                    let (mn, mx) = q.iter().fold((f32::MAX, 0.0f32), |(mn, mx), p| (mn.min(p.module), mx.max(p.module)));
                    // perspective makes the near finders larger than the far ones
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
                    // convexity: all turns have the same sign
                    let cross = |i: usize| {
                        let (p, r, t) = (q[i], q[(i + 1) % 4], q[(i + 2) % 4]);
                        (r.x - p.x) * (t.y - r.y) - (r.y - p.y) * (t.x - r.x)
                    };
                    if !(0..4).all(|i| cross(i) > 0.0) {
                        continue;
                    }
                    let m = (mn + mx) * 0.5;
                    let (la, lb) = if s0 + s2 > s1 + s3 { ((s0 + s2) * 0.5, (s1 + s3) * 0.5) } else { ((s1 + s3) * 0.5, (s0 + s2) * 0.5) };
                    let (el, es) = (la / (long * m), lb / (short * m));
                    if !(0.5..2.0).contains(&el) || !(0.4..2.0).contains(&es) {
                        continue;
                    }
                    // homography of the quad (long side first; the 180 degree
                    // ambiguity does not change the local scale at the corners)
                    let first = if s0 >= s1 { 0 } else { 1 };
                    let dst: [[f64; 2]; 4] = std::array::from_fn(|i| [q[(first + i) % 4].x as f64, q[(first + i) % 4].y as f64]);
                    let Some(hm) = Homography::fit(&CORNER_MODULES, &dst) else { continue };
                    let mut worst = 0f32;
                    for (i, cm) in CORNER_MODULES.iter().enumerate() {
                        let pred = hm.scale_at(cm[0], cm[1]) as f32;
                        worst = worst.max((q[(first + i) % 4].module / pred).ln().abs());
                    }
                    // NaN (degenerate fit) fails this comparison too
                    if !(worst <= QUAD_MODULE_TOLERANCE) {
                        continue;
                    }
                    // Real finders are crossed by many scan lines; chance 1:1:3:1:1
                    // runs in the data area by two or three.
                    let weakest = q.iter().map(|p| p.hits).min().unwrap_or(1).max(1) as f32;
                    scored.push((worst + 0.5 / weakest, q));
                }
            }
        }
    }
    scored.sort_by(|a, b| a.0.total_cmp(&b.0));
    scored.into_iter().take(QUAD_LIMIT).map(|(_, q)| q).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use photon_codec::{OwnedImage, PixelFormat};

    fn draw_finder(img: &mut OwnedImage, x: usize, y: usize, m: usize) {
        let w = img.width as usize;
        let mut rect = |x0: usize, y0: usize, n: usize, v: u8| {
            for yy in y0..y0 + n {
                for xx in x0..x0 + n {
                    img.data[yy * w + xx] = v;
                }
            }
        };
        rect(x, y, 9 * m, 230);
        rect(x + m, y + m, 7 * m, 20);
        rect(x + 2 * m, y + 2 * m, 5 * m, 230);
        rect(x + 3 * m, y + 3 * m, 3 * m, 20);
    }

    #[test]
    fn finds_four_finders_and_orders_them() {
        let mut img = OwnedImage::new_packed(1300, 760, PixelFormat::Gray8);
        img.data.fill(90);
        let m = 4;
        // finder centres 311 x 171 modules apart, like a real frame
        let (x0, y0) = (10usize, 12usize);
        let pts = [(x0, y0), (x0 + 311 * m, y0), (x0 + 311 * m, y0 + 171 * m), (x0, y0 + 171 * m)];
        for &(x, y) in &pts {
            draw_finder(&mut img, x, y, m);
        }
        let view = img.view();
        let s = Sampler::new(&view);
        let cands = detect(&s);
        assert_eq!(cands.len(), 4, "{cands:?}");
        for &(x, y) in &pts {
            let (ex, ey) = (x as f32 + 4.5 * m as f32, y as f32 + 4.5 * m as f32);
            let c = cands.iter().find(|c| (c.x - ex).abs() < 0.3 && (c.y - ey).abs() < 0.3);
            assert!(c.is_some(), "no candidate at ({ex},{ey}): {cands:?}");
            assert!((c.unwrap().module - m as f32).abs() < 0.5);
        }
        let q = quads(&cands);
        assert!(!q.is_empty());
        // clockwise on screen: consecutive points turn right (positive cross with y down)
        let a = q[0];
        assert!((a[1].x - a[0].x) * (a[2].y - a[1].y) - (a[1].y - a[0].y) * (a[2].x - a[1].x) > 0.0);
    }

    #[test]
    fn ratio_test_tolerates_symmetric_edge_shifts() {
        assert_eq!(ratio_ok(&[3, 3, 9, 3, 3]), Some(3.0));
        // 3 px per module after blur and a midpoint threshold: dark runs
        // shrink, light runs grow, the edge pitches stay 6, 12, 12, 6
        assert_eq!(ratio_ok(&[1, 5, 8, 4, 1]), Some(3.0));
        assert_eq!(ratio_ok(&[5, 1, 11, 1, 5]), Some(3.0));
        // not a finder: equal runs, a wide outer ring, a small core
        assert!(ratio_ok(&[3, 3, 3, 3, 3]).is_none());
        assert!(ratio_ok(&[9, 3, 9, 3, 9]).is_none());
        assert!(ratio_ok(&[3, 7, 4, 7, 3]).is_none());
    }

    #[test]
    fn quads_need_finder_sizes_that_fit_the_geometry() {
        let m = 4.0f32;
        let at = |x: f32, y: f32, module: f32| Candidate { x, y, module, hits: 10 };
        let quad = |module: f32| {
            [at(100.0, 100.0, module), at(100.0 + 311.0 * m, 100.0, module), at(100.0 + 311.0 * m, 100.0 + 171.0 * m, module), at(100.0, 100.0 + 171.0 * m, module)]
        };
        assert_eq!(quads(&quad(m)).len(), 1);
        assert_eq!(quads(&quad(m * 1.4)).len(), 1);
        // spacing says 4 px modules, the finders measure 7 px: not a frame
        assert!(quads(&quad(m * 1.75)).is_empty());
        assert!(quads(&quad(m / 1.75)).is_empty());
        // one finder of the wrong size is enough
        let mut q = quad(m);
        q[2].module = m * 1.75;
        assert!(quads(&q).is_empty());
    }

    #[test]
    fn tracking_survives_a_shift_of_more_than_a_module() {
        let mut img = OwnedImage::new_packed(400, 300, PixelFormat::Gray8);
        img.data.fill(120);
        draw_finder(&mut img, 100, 80, 8);
        let view = img.view();
        let s = Sampler::new(&view);
        let mut sc = BlobScratch::default();
        let truth = (100.0 + 36.0, 80.0 + 36.0);
        for (dx, dy) in [(0.0, 0.0), (9.0, -7.0), (-14.0, 13.0), (17.0, 0.0)] {
            let c = refine(&s, truth.0 + dx, truth.1 + dy, 8.0, &mut sc).expect("tracked");
            assert!((c.x - truth.0).abs() < 0.2 && (c.y - truth.1).abs() < 0.2, "{c:?}");
        }
        assert!(refine(&s, 300.0, 200.0, 8.0, &mut sc).is_none());
    }
}
