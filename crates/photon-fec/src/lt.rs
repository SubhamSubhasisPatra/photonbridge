//! Reference LT fountain code (Luby 2002) with the robust soliton degree
//! distribution and a peeling (belief-propagation) decoder.
//!
//! PhotonBridge does **not** use this on the wire. It exists so that the
//! benchmark suite can *measure* the reception overhead of a classic LT code
//! against RaptorQ on identical loss patterns, instead of quoting numbers.
//! The decoder works on symbol indices only (no payload bytes), which is all
//! that is needed to determine when decoding would complete.

/// Robust soliton parameters.
#[derive(Debug, Clone, Copy)]
pub struct LtParams {
    pub c: f64,
    pub delta: f64,
}

impl Default for LtParams {
    fn default() -> Self {
        LtParams { c: 0.05, delta: 0.05 }
    }
}

/// Cumulative degree distribution for `k` source symbols.
pub fn robust_soliton_cdf(k: usize, p: LtParams) -> Vec<f64> {
    let kf = k as f64;
    let r = (p.c * (kf / p.delta).ln() * kf.sqrt()).max(1.0);
    let spike = ((kf / r).round() as usize).clamp(1, k);
    let mut pdf = vec![0.0f64; k + 1];
    for d in 1..=k {
        let rho = if d == 1 { 1.0 / kf } else { 1.0 / (d as f64 * (d as f64 - 1.0)) };
        let tau = if d < spike {
            r / (d as f64 * kf)
        } else if d == spike {
            r * (r / p.delta).ln() / kf
        } else {
            0.0
        };
        pdf[d] = rho + tau.max(0.0);
    }
    let z: f64 = pdf.iter().sum();
    let mut cdf = Vec::with_capacity(k + 1);
    let mut acc = 0.0;
    for v in pdf {
        acc += v / z;
        cdf.push(acc);
    }
    cdf
}

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Source-symbol neighbours of encoded symbol `id`.
pub fn neighbours(k: usize, id: u64, cdf: &[f64]) -> Vec<u32> {
    let mut s = id.wrapping_mul(0xD6E8_FEB8_6659_FD93) ^ 0x1234_5678;
    let u = (next(&mut s) >> 11) as f64 / (1u64 << 53) as f64;
    let degree = cdf.partition_point(|&c| c < u).clamp(1, k);
    let mut out: Vec<u32> = Vec::with_capacity(degree);
    while out.len() < degree {
        let v = (next(&mut s) % k as u64) as u32;
        if !out.contains(&v) {
            out.push(v);
        }
    }
    out
}

/// Index-only peeling decoder.
pub struct LtDecoder {
    k: usize,
    cdf: Vec<f64>,
    known: Vec<bool>,
    known_count: usize,
    /// pending encoded symbols: remaining unknown neighbours
    pending: Vec<Vec<u32>>,
    /// for each source symbol: pending symbols that reference it
    refs: Vec<Vec<u32>>,
    received: u64,
}

impl LtDecoder {
    pub fn new(k: usize, params: LtParams) -> LtDecoder {
        LtDecoder {
            k,
            cdf: robust_soliton_cdf(k, params),
            known: vec![false; k],
            known_count: 0,
            pending: Vec::new(),
            refs: vec![Vec::new(); k],
            received: 0,
        }
    }

    pub fn received(&self) -> u64 {
        self.received
    }

    pub fn is_complete(&self) -> bool {
        self.known_count == self.k
    }

    /// Receive encoded symbol `id`; returns true when everything is decoded.
    pub fn push(&mut self, id: u64) -> bool {
        self.received += 1;
        let mut nb = neighbours(self.k, id, &self.cdf);
        nb.retain(|&n| !self.known[n as usize]);
        let mut ripple: Vec<u32> = Vec::new();
        match nb.len() {
            0 => {}
            1 => ripple.push(nb[0]),
            _ => {
                let idx = self.pending.len() as u32;
                for &n in &nb {
                    self.refs[n as usize].push(idx);
                }
                self.pending.push(nb);
            }
        }
        while let Some(src) = ripple.pop() {
            if self.known[src as usize] {
                continue;
            }
            self.known[src as usize] = true;
            self.known_count += 1;
            for p in std::mem::take(&mut self.refs[src as usize]) {
                let pend = &mut self.pending[p as usize];
                pend.retain(|&n| n != src);
                if pend.len() == 1 {
                    ripple.push(pend[0]);
                }
            }
        }
        self.is_complete()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cdf_is_normalised_and_monotone() {
        let cdf = robust_soliton_cdf(1000, LtParams::default());
        assert!((cdf.last().unwrap() - 1.0).abs() < 1e-9);
        assert!(cdf.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn decodes_with_moderate_overhead() {
        let k = 2000;
        let mut dec = LtDecoder::new(k, LtParams::default());
        let mut id = 0u64;
        while !dec.push(id) {
            id += 1;
            assert!(id < 4 * k as u64, "LT failed to converge");
        }
        let overhead = dec.received() as f64 / k as f64 - 1.0;
        assert!(overhead > 0.0 && overhead < 0.6, "overhead {overhead}");
    }
}
