//! Intermediate symbol generation (RFC 6330 section 5.3.3.4): solve
//! `A * C = D` for the `L` intermediate symbols `C` of one source block.
//!
//! `A` is the constraint matrix: `S` sparse binary LDPC rows, `H` dense
//! GF(256) HDPC rows and `K'` sparse binary LT rows (one per source symbol,
//! padding included). `D` is zero for the constraint rows and the (padded)
//! source symbols for the LT rows. `A` is invertible, so `C` is unique and
//! any correct solver gives the bytes the reference gives. This one is
//! inactivation decoding, arranged so that symbol work stays sparse:
//!
//! 1. **Peel** the binary rows. A row with a single undetermined column
//!    defines that column in terms of columns settled earlier. When no such
//!    row exists a column is *inactivated* (treated as a free unknown). The
//!    `P` permanently inactive columns start out inactive.
//! 2. **Forward pass.** Every peeled column becomes `T + I*y`: a symbol `T`
//!    and a bit vector `I` over the `u` inactive unknowns `y`.
//! 3. The `u - H` binary rows left over and the `H` HDPC rows become a dense
//!    `u x u` system in `y`, which is solved by elimination (XOR for the
//!    binary part, GF(256) only for the last `H x H` corner).
//! 4. **Second pass.** With `y` known, the peeled columns are recomputed
//!    directly from their (sparse) rows.

use crate::gf256;
use crate::rfc::{enc_indices, rand, tuple, Params};

const ACTIVE: u8 = 0;
const PIVOT: u8 = 1;
const INACTIVE: u8 = 2;

/// Statistics of one solve (for tests and benchmarks).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SolveStats {
    /// Columns determined by peeling.
    pub peeled: usize,
    /// Inactive columns (`u`), the `P` permanently inactive ones included.
    pub inactive: usize,
}

/// Set `dst` to source symbol `idx` of `src` (`t` bytes per symbol), zero
/// padded where `src` ends early.
fn load_source(dst: &mut [u64], src: &[u8], idx: usize, t: usize) {
    let start = (idx * t).min(src.len());
    let end = (start + t).min(src.len());
    let bytes = &src[start..end];
    let mut chunks = bytes.chunks_exact(8);
    let mut n = 0;
    for c in chunks.by_ref() {
        dst[n] = u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
        n += 1;
    }
    let rem = chunks.remainder();
    if !rem.is_empty() {
        let mut b = [0u8; 8];
        b[..rem.len()].copy_from_slice(rem);
        dst[n] = u64::from_le_bytes(b);
        n += 1;
    }
    dst[n..].fill(0);
}

/// `v[dst] ^= v[src]` for two distinct rows of `w` words in a flat array.
#[inline]
fn xor_rows(v: &mut [u64], dst: usize, src: usize, w: usize) {
    debug_assert_ne!(dst, src);
    if dst < src {
        let (a, b) = v.split_at_mut(src * w);
        gf256::xor(&mut a[dst * w..dst * w + w], &b[..w]);
    } else {
        let (a, b) = v.split_at_mut(dst * w);
        gf256::xor(&mut b[..w], &a[src * w..src * w + w]);
    }
}

#[inline]
fn bit(row: &[u64], i: usize) -> bool {
    row[i >> 6] >> (i & 63) & 1 != 0
}

#[inline]
fn flip(row: &mut [u64], i: usize) {
    row[i >> 6] ^= 1u64 << (i & 63);
}

/// For every set bit `k` of `bits`, `coef[k] ^= c`.
#[inline]
fn add_bits(coef: &mut [u8], bits: &[u64], c: u8) {
    for (wi, &word) in bits.iter().enumerate() {
        let mut x = word;
        while x != 0 {
            let k = (wi << 6) + x.trailing_zeros() as usize;
            coef[k] ^= c;
            x &= x - 1;
        }
    }
}

/// The binary rows of the constraint matrix as sorted column lists:
/// rows `0..S` are the LDPC rows, rows `S..S+K'` the LT rows of ISI 0..K'.
fn binary_rows(p: &Params) -> Vec<Vec<u32>> {
    let (s, w, kp, pp, b) = (p.s as usize, p.w as usize, p.kp as usize, p.p as usize, p.b as usize);
    let mut rows: Vec<Vec<u32>> = vec![Vec::new(); s + kp];
    // G_LDPC,1
    for i in 0..b {
        let a = 1 + i / s;
        let mut r = i % s;
        rows[r].push(i as u32);
        r = (r + a) % s;
        rows[r].push(i as u32);
        r = (r + a) % s;
        rows[r].push(i as u32);
    }
    // I_S and G_LDPC,2
    for (i, row) in rows.iter_mut().enumerate().take(s) {
        row.push((b + i) as u32);
        row.push((w + i % pp) as u32);
        row.push((w + (i + 1) % pp) as u32);
    }
    // G_ENC
    for x in 0..kp {
        let row = &mut rows[s + x];
        enc_indices(p, tuple(p, x as u32), |j| row.push(j as u32));
    }
    // matrix entries are set, not toggled: a repeated index is one entry
    for row in rows.iter_mut() {
        row.sort_unstable();
        row.dedup();
    }
    rows
}

/// Solve for the intermediate symbols of a block.
///
/// `src` holds the block's source symbols, `t` bytes each (`t % 8 == 0`); it
/// may end early, the rest counts as zero. Returns `L * t/8` words: symbol
/// `i` is words `i*t/8 .. (i+1)*t/8`, little-endian.
pub fn intermediate_symbols(p: &Params, src: &[u8], t: usize) -> (Vec<u64>, SolveStats) {
    assert!(t > 0 && t % 8 == 0);
    let tw = t / 8;
    let (k, kp, s, h, w, l) = (p.k as usize, p.kp as usize, p.s as usize, p.h as usize, p.w as usize, p.l as usize);
    let nb = s + kp;

    let rows = binary_rows(p);
    let mut col_rows: Vec<Vec<u32>> = vec![Vec::new(); l];
    for (r, row) in rows.iter().enumerate() {
        for &c in row {
            col_rows[c as usize].push(r as u32);
        }
    }

    // ---- 1. peel -----------------------------------------------------------
    let mut state = vec![ACTIVE; l];
    let mut index = vec![0u32; l]; // pivot order, or number among the inactive
    let mut inactive: Vec<u32> = Vec::new();
    for c in w..l {
        state[c] = INACTIVE;
        index[c] = inactive.len() as u32;
        inactive.push(c as u32);
    }
    let mut row_deg: Vec<u32> =
        rows.iter().map(|row| row.iter().filter(|&&c| state[c as usize] == ACTIVE).count() as u32).collect();
    let mut col_deg: Vec<u32> = col_rows.iter().map(|v| v.len() as u32).collect();
    let mut chosen = vec![false; nb];
    let mut pivots: Vec<(u32, u32)> = Vec::with_capacity(w);
    let mut ready: Vec<u32> = (0..nb as u32).rev().filter(|&r| row_deg[r as usize] == 1).collect();
    let mut active_left = w;
    loop {
        while let Some(r) = ready.pop() {
            let r = r as usize;
            if chosen[r] || row_deg[r] != 1 {
                continue;
            }
            let c = *rows[r].iter().find(|&&c| state[c as usize] == ACTIVE).expect("one active column") as usize;
            state[c] = PIVOT;
            index[c] = pivots.len() as u32;
            pivots.push((r as u32, c as u32));
            chosen[r] = true;
            active_left -= 1;
            for &cc in &rows[r] {
                col_deg[cc as usize] -= 1;
            }
            for &r2 in &col_rows[c] {
                let r2 = r2 as usize;
                if !chosen[r2] {
                    row_deg[r2] -= 1;
                    if row_deg[r2] == 1 {
                        ready.push(r2 as u32);
                    }
                }
            }
        }
        if active_left == 0 {
            break;
        }
        // stuck: inactivate the active column that the most open rows use
        let mut best = usize::MAX;
        let mut best_deg = 0u32;
        for c in 0..w {
            if state[c] == ACTIVE && (best == usize::MAX || col_deg[c] > best_deg) {
                best = c;
                best_deg = col_deg[c];
            }
        }
        let c = best;
        state[c] = INACTIVE;
        index[c] = inactive.len() as u32;
        inactive.push(c as u32);
        active_left -= 1;
        for &r2 in &col_rows[c] {
            let r2 = r2 as usize;
            if !chosen[r2] {
                row_deg[r2] -= 1;
                if row_deg[r2] == 1 {
                    ready.push(r2 as u32);
                }
            }
        }
    }
    let n1 = pivots.len();
    let u = inactive.len();
    assert_eq!(n1 + u, l);
    assert!(u >= h, "constraint matrix is singular");
    let m = u - h; // binary rows left over
    let uw = u.div_ceil(64);
    let stats = SolveStats { peeled: n1, inactive: u };

    // D for a binary row: zero for LDPC rows and padding, else a source symbol
    let load_d = |dst: &mut [u64], r: usize| {
        if r >= s && r - s < k {
            load_source(dst, src, r - s, t);
        } else {
            dst.fill(0);
        }
    };

    // ---- 2. forward pass: column = T + I*y ---------------------------------
    let mut c = vec![0u64; l * tw];
    let mut ib = vec![0u64; n1 * uw];
    let mut sym = vec![0u64; tw];
    let mut bits = vec![0u64; uw];
    for (i, &(r, pc)) in pivots.iter().enumerate() {
        let (r, pc) = (r as usize, pc as usize);
        load_d(&mut sym, r);
        bits.fill(0);
        for &cc in &rows[r] {
            let cc = cc as usize;
            if cc == pc {
                continue;
            }
            if state[cc] == PIVOT {
                let j = index[cc] as usize;
                debug_assert!(j < i);
                gf256::xor(&mut sym, &c[cc * tw..cc * tw + tw]);
                gf256::xor(&mut bits, &ib[j * uw..j * uw + uw]);
            } else {
                flip(&mut bits, index[cc] as usize);
            }
        }
        c[pc * tw..pc * tw + tw].copy_from_slice(&sym);
        ib[i * uw..i * uw + uw].copy_from_slice(&bits);
    }

    // ---- 3a. the left-over binary rows as equations in y --------------------
    let mut e = vec![0u64; m * uw];
    let mut rhs = vec![0u64; m * tw];
    let mut q = 0;
    for r in 0..nb {
        if chosen[r] {
            continue;
        }
        load_d(&mut sym, r);
        bits.fill(0);
        for &cc in &rows[r] {
            let cc = cc as usize;
            if state[cc] == PIVOT {
                let j = index[cc] as usize;
                gf256::xor(&mut sym, &c[cc * tw..cc * tw + tw]);
                gf256::xor(&mut bits, &ib[j * uw..j * uw + uw]);
            } else {
                flip(&mut bits, index[cc] as usize);
            }
        }
        rhs[q * tw..q * tw + tw].copy_from_slice(&sym);
        e[q * uw..q * uw + uw].copy_from_slice(&bits);
        q += 1;
    }
    assert_eq!(q, m);

    // ---- 3b. the HDPC rows as equations in y --------------------------------
    // G_HDPC = MT * GAMMA (section 5.3.3.3). GAMMA applied to the column
    // vector X is the running value Y_j = alpha * Y_(j-1) + X_j; column j of
    // MT then adds Y_j to two rows (to all rows, times alpha^i, for the last).
    let mut g = vec![0u8; h * u]; // coefficients of y
    let mut hq = vec![0u64; h * tw]; // right-hand sides
    {
        let n = kp + s;
        let mut ysym = vec![0u64; tw];
        let mut ycoef = vec![0u8; u];
        for j in 0..n {
            gf256::mul_alpha(&mut ysym);
            for v in ycoef.iter_mut() {
                *v = gf256::mul_alpha_byte(*v);
            }
            if state[j] == PIVOT {
                let i = index[j] as usize;
                gf256::xor(&mut ysym, &c[j * tw..j * tw + tw]);
                add_bits(&mut ycoef, &ib[i * uw..i * uw + uw], 1);
            } else {
                ycoef[index[j] as usize] ^= 1;
            }
            if j + 1 < n {
                let i1 = rand(j as u32 + 1, 6, h as u32) as usize;
                let i2 = (i1 + rand(j as u32 + 1, 7, h as u32 - 1) as usize + 1) % h;
                for i in [i1, i2] {
                    gf256::xor(&mut hq[i * tw..i * tw + tw], &ysym);
                    for (d, &v) in g[i * u..i * u + u].iter_mut().zip(&ycoef) {
                        *d ^= v;
                    }
                }
            } else {
                for i in 0..h {
                    let a = gf256::alpha_pow(i);
                    gf256::mul_add(&mut hq[i * tw..i * tw + tw], &ysym, a);
                    let row = gf256::mul_row(a);
                    for (d, &v) in g[i * u..i * u + u].iter_mut().zip(&ycoef) {
                        *d ^= row[v as usize];
                    }
                }
            }
        }
        // I_H
        for i in 0..h {
            let col = n + i;
            if state[col] == PIVOT {
                let j = index[col] as usize;
                gf256::xor(&mut hq[i * tw..i * tw + tw], &c[col * tw..col * tw + tw]);
                add_bits(&mut g[i * u..i * u + u], &ib[j * uw..j * uw + uw], 1);
            } else {
                g[i * u + index[col] as usize] ^= 1;
            }
        }
    }

    // ---- 3c. reduce the binary equations (Gauss-Jordan over GF(2)) ----------
    let mut perm: Vec<usize> = (0..m).collect(); // perm[rank] = physical row
    let mut pivot_col: Vec<usize> = Vec::with_capacity(m);
    let mut is_free = vec![true; u];
    for col in 0..u {
        let rank = pivot_col.len();
        if rank == m {
            break;
        }
        let Some(found) = (rank..m).find(|&x| bit(&e[perm[x] * uw..perm[x] * uw + uw], col)) else {
            continue;
        };
        perm.swap(rank, found);
        let pr = perm[rank];
        for x in 0..m {
            if x != pr && bit(&e[x * uw..x * uw + uw], col) {
                xor_rows(&mut e, x, pr, uw);
                xor_rows(&mut rhs, x, pr, tw);
            }
        }
        is_free[col] = false;
        pivot_col.push(col);
    }
    assert_eq!(pivot_col.len(), m, "constraint matrix is singular");
    let free: Vec<usize> = (0..u).filter(|&x| is_free[x]).collect();
    assert_eq!(free.len(), h);

    // ---- 3d. substitute into the HDPC rows, solve the H x H corner ----------
    let mut mm = vec![0u8; h * h];
    for i in 0..h {
        let grow = &mut g[i * u..i * u + u];
        for (rank, &pc) in pivot_col.iter().enumerate() {
            let gc = grow[pc];
            if gc == 0 {
                continue;
            }
            let pr = perm[rank];
            gf256::mul_add(&mut hq[i * tw..i * tw + tw], &rhs[pr * tw..pr * tw + tw], gc);
            let erow = &e[pr * uw..pr * uw + uw];
            for &f in &free {
                if bit(erow, f) {
                    grow[f] ^= gc;
                }
            }
        }
        for (a, &f) in free.iter().enumerate() {
            mm[i * h + a] = grow[f];
        }
    }
    for a in 0..h {
        let pr = (a..h).find(|&i| mm[i * h + a] != 0).expect("constraint matrix is singular");
        if pr != a {
            for x in 0..h {
                mm.swap(a * h + x, pr * h + x);
            }
            for x in 0..tw {
                hq.swap(a * tw + x, pr * tw + x);
            }
        }
        let iv = gf256::inv(mm[a * h + a]);
        for x in 0..h {
            mm[a * h + x] = gf256::mul(mm[a * h + x], iv);
        }
        gf256::scale(&mut hq[a * tw..a * tw + tw], iv);
        for i in 0..h {
            let f = mm[i * h + a];
            if i == a || f == 0 {
                continue;
            }
            for x in 0..h {
                let v = gf256::mul(f, mm[a * h + x]);
                mm[i * h + x] ^= v;
            }
            // hq[i] ^= f * hq[a]
            sym.copy_from_slice(&hq[a * tw..a * tw + tw]);
            gf256::mul_add(&mut hq[i * tw..i * tw + tw], &sym, f);
        }
    }

    // ---- 3e. the inactive columns -------------------------------------------
    for (a, &f) in free.iter().enumerate() {
        let col = inactive[f] as usize;
        c[col * tw..col * tw + tw].copy_from_slice(&hq[a * tw..a * tw + tw]);
    }
    for (rank, &pc) in pivot_col.iter().enumerate() {
        let pr = perm[rank];
        sym.copy_from_slice(&rhs[pr * tw..pr * tw + tw]);
        let erow = &e[pr * uw..pr * uw + uw];
        for (a, &f) in free.iter().enumerate() {
            if bit(erow, f) {
                gf256::xor(&mut sym, &hq[a * tw..a * tw + tw]);
            }
        }
        let col = inactive[pc] as usize;
        c[col * tw..col * tw + tw].copy_from_slice(&sym);
    }

    // ---- 4. second pass: the peeled columns, now with y known ---------------
    for &(r, pc) in pivots.iter() {
        let (r, pc) = (r as usize, pc as usize);
        load_d(&mut sym, r);
        for &cc in &rows[r] {
            let cc = cc as usize;
            if cc != pc {
                gf256::xor(&mut sym, &c[cc * tw..cc * tw + tw]);
            }
        }
        c[pc * tw..pc * tw + tw].copy_from_slice(&sym);
    }

    (c, stats)
}
