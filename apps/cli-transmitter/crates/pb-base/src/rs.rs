//! Systematic Reed-Solomon codec over GF(2^8).
//!
//! Codeword layout: `data || parity`, length `n <= 255` (shortened codes are
//! supported transparently). The generator polynomial has roots
//! `alpha^0 .. alpha^(p-1)`. A code with `p` parity bytes corrects up to
//! `p / 2` byte errors anywhere in the codeword.

use crate::gf256::{div, exp, mul};

/// Maximum supported parity bytes per codeword.
pub const MAX_PARITY: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RsError {
    Uncorrectable,
}

impl std::fmt::Display for RsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RsError::Uncorrectable => f.write_str("too many errors to correct"),
        }
    }
}

impl std::error::Error for RsError {}

pub struct ReedSolomon {
    parity: usize,
    /// `enc_tab[f]` = `f * g(x)` coefficients (excluding the leading 1),
    /// highest degree first; used by the LFSR encoder.
    enc_tab: Vec<u8>,
    /// `syn_tab[j][s]` = `s * alpha^j`.
    syn_tab: Vec<[u8; 256]>,
}

impl ReedSolomon {
    /// Create a codec with `parity` parity bytes (even, `2..=128`).
    pub fn new(parity: usize) -> ReedSolomon {
        assert!(parity >= 2 && parity <= MAX_PARITY && parity % 2 == 0);
        // g(x) = prod_{j=0}^{p-1} (x - alpha^j); gen[0] is the x^p coefficient.
        let mut gen = vec![0u8; parity + 1];
        gen[0] = 1;
        for j in 0..parity {
            let root = exp(j);
            for k in (1..=j + 1).rev() {
                gen[k] ^= mul(gen[k - 1], root);
            }
        }
        let mut enc_tab = vec![0u8; 256 * parity];
        for f in 0..256usize {
            for k in 0..parity {
                enc_tab[f * parity + k] = mul(f as u8, gen[k + 1]);
            }
        }
        let mut syn_tab = vec![[0u8; 256]; parity];
        for (j, tab) in syn_tab.iter_mut().enumerate() {
            let a = exp(j);
            for (s, t) in tab.iter_mut().enumerate() {
                *t = mul(s as u8, a);
            }
        }
        ReedSolomon { parity, enc_tab, syn_tab }
    }

    pub fn parity(&self) -> usize {
        self.parity
    }

    /// Compute the parity bytes for `data` into `parity_out` (`len == parity`).
    pub fn encode(&self, data: &[u8], parity_out: &mut [u8]) {
        let p = self.parity;
        assert_eq!(parity_out.len(), p);
        assert!(data.len() + p <= 255);
        parity_out.fill(0);
        for &d in data {
            let f = (d ^ parity_out[0]) as usize;
            let row = &self.enc_tab[f * p..(f + 1) * p];
            for k in 0..p - 1 {
                parity_out[k] = parity_out[k + 1] ^ row[k];
            }
            parity_out[p - 1] = row[p - 1];
        }
    }

    /// Correct `codeword` (`data || parity`) in place.
    ///
    /// Returns the number of byte errors corrected.
    pub fn decode(&self, codeword: &mut [u8]) -> Result<usize, RsError> {
        let p = self.parity;
        let n = codeword.len();
        assert!(n > p && n <= 255);

        // Syndromes S_j = r(alpha^j) by Horner's rule, all p chains in lockstep.
        let mut synd = [0u8; MAX_PARITY];
        for &b in codeword.iter() {
            for j in 0..p {
                synd[j] = self.syn_tab[j][synd[j] as usize] ^ b;
            }
        }
        if synd[..p].iter().all(|&s| s == 0) {
            return Ok(0);
        }

        // Berlekamp-Massey: find the error locator C(x) = prod (1 - X_k x).
        let mut c = [0u8; MAX_PARITY + 1];
        let mut b = [0u8; MAX_PARITY + 1];
        c[0] = 1;
        b[0] = 1;
        let mut l = 0usize;
        let mut m = 1usize;
        let mut bb = 1u8;
        for i in 0..p {
            let mut d = synd[i];
            for k in 1..=l {
                d ^= mul(c[k], synd[i - k]);
            }
            if d == 0 {
                m += 1;
            } else {
                let coef = div(d, bb);
                let update = |c: &mut [u8; MAX_PARITY + 1], b: &[u8; MAX_PARITY + 1]| {
                    if m <= p {
                        for k in 0..=(p - m) {
                            c[k + m] ^= mul(coef, b[k]);
                        }
                    }
                };
                if 2 * l <= i {
                    let t = c;
                    update(&mut c, &b);
                    l = i + 1 - l;
                    b = t;
                    bb = d;
                    m = 1;
                } else {
                    update(&mut c, &b);
                    m += 1;
                }
            }
        }
        if l == 0 || l > p / 2 {
            return Err(RsError::Uncorrectable);
        }

        // Chien search over the n valid positions.
        let mut err_pos = [0usize; MAX_PARITY / 2];
        let mut err_xinv = [0u8; MAX_PARITY / 2];
        let mut found = 0usize;
        for i in 0..n {
            let pexp = n - 1 - i; // X = alpha^pexp
            let xinv = exp(255 - (pexp % 255));
            // evaluate C(xinv)
            let mut acc = 0u8;
            for k in (0..=l).rev() {
                acc = mul(acc, xinv) ^ c[k];
            }
            if acc == 0 {
                if found == l {
                    return Err(RsError::Uncorrectable);
                }
                err_pos[found] = i;
                err_xinv[found] = xinv;
                found += 1;
            }
        }
        if found != l {
            return Err(RsError::Uncorrectable);
        }

        // Omega(x) = S(x) C(x) mod x^p
        let mut omega = [0u8; MAX_PARITY];
        for k in 0..p {
            let mut acc = 0u8;
            let jmin = k.saturating_sub(l);
            for j in jmin..=k {
                acc ^= mul(synd[j], c[k - j]);
            }
            omega[k] = acc;
        }

        // Forney: e_k = X_k * Omega(X_k^-1) / C'(X_k^-1)
        for e in 0..found {
            let xinv = err_xinv[e];
            let mut num = 0u8;
            for k in (0..p).rev() {
                num = mul(num, xinv) ^ omega[k];
            }
            // formal derivative: odd-degree terms only
            let mut den = 0u8;
            let x2 = mul(xinv, xinv);
            let mut k = if l % 2 == 1 { l } else { l - 1 };
            loop {
                den = mul(den, x2) ^ c[k];
                if k < 2 {
                    break;
                }
                k -= 2;
            }
            if den == 0 {
                return Err(RsError::Uncorrectable);
            }
            let x = crate::gf256::inv(xinv);
            let mag = mul(x, div(num, den));
            codeword[err_pos[e]] ^= mag;
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rng(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    #[test]
    fn corrects_up_to_t_errors_for_many_shapes() {
        let mut s = 0x1234_5678_9abc_def1u64;
        for &parity in &[2usize, 8, 16, 32, 64, 128] {
            let rs = ReedSolomon::new(parity);
            for &n in &[parity + 1, parity + 17, 200, 255] {
                if n <= parity || n > 255 {
                    continue;
                }
                let k = n - parity;
                for trial in 0..40 {
                    let mut cw = vec![0u8; n];
                    for b in cw[..k].iter_mut() {
                        *b = rng(&mut s) as u8;
                    }
                    let (d, p) = cw.split_at_mut(k);
                    rs.encode(d, p);
                    let orig = cw.clone();
                    let nerr = if trial == 0 { 0 } else { 1 + (rng(&mut s) as usize) % (parity / 2) };
                    let mut pos: Vec<usize> = Vec::new();
                    while pos.len() < nerr.min(n) {
                        let q = (rng(&mut s) as usize) % n;
                        if !pos.contains(&q) {
                            pos.push(q);
                        }
                    }
                    for &q in &pos {
                        cw[q] ^= 1 + (rng(&mut s) % 255) as u8;
                    }
                    let fixed = rs.decode(&mut cw).expect("must decode");
                    assert_eq!(fixed, pos.len());
                    assert_eq!(cw, orig, "parity={parity} n={n} nerr={nerr}");
                }
            }
        }
    }

    #[test]
    fn never_silently_accepts_wrong_data_beyond_t_most_of_the_time() {
        // Beyond t errors the decoder must either fail or (rarely) miscorrect
        // to a *different valid codeword*; it must never return the original.
        let rs = ReedSolomon::new(16);
        let mut s = 0xfeed_beefu64;
        let mut failures = 0;
        for _ in 0..500 {
            let mut cw = vec![0u8; 255];
            for b in cw[..239].iter_mut() {
                *b = rng(&mut s) as u8;
            }
            let (d, p) = cw.split_at_mut(239);
            rs.encode(d, p);
            let orig = cw.clone();
            for q in 0..20 {
                cw[q * 11] ^= 1 + (rng(&mut s) % 255) as u8;
            }
            match rs.decode(&mut cw) {
                Err(_) => failures += 1,
                Ok(_) => assert_ne!(cw, orig),
            }
        }
        assert!(failures > 480, "detected {failures}/500");
    }
}
