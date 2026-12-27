//! Inner code of one tile: byte-interleaved Reed-Solomon codewords.
//!
//! A tile carries `coded_len` bytes on the optical channel. They are split
//! into `blocks = ceil(coded_len / 255)` Reed-Solomon codewords of (nearly)
//! equal length whose bytes are interleaved, so that a spatial burst of bad
//! cells is spread evenly across all codewords of the tile.

use crate::rs::{ReedSolomon, RsError};

pub struct TileFec {
    coded_len: usize,
    parity: usize,
    blocks: usize,
    rs: Option<ReedSolomon>,
}

impl TileFec {
    /// `coded_len`: bytes available in the tile; `parity`: RS parity bytes per
    /// codeword (0 disables the inner code; the packet CRC still applies).
    ///
    /// Returns `None` if the tile is too small to carry any data.
    pub fn new(coded_len: usize, parity: usize) -> Option<TileFec> {
        if coded_len == 0 {
            return None;
        }
        if parity == 0 {
            return Some(TileFec { coded_len, parity, blocks: 0, rs: None });
        }
        let blocks = coded_len.div_ceil(255);
        // shortest codeword must still hold at least one data byte
        if coded_len / blocks <= parity {
            return None;
        }
        Some(TileFec { coded_len, parity, blocks, rs: Some(ReedSolomon::new(parity)) })
    }

    pub fn coded_len(&self) -> usize {
        self.coded_len
    }

    /// Number of payload bytes that fit in the tile after parity.
    pub fn data_len(&self) -> usize {
        self.coded_len - self.blocks * self.parity
    }

    pub fn parity(&self) -> usize {
        self.parity
    }

    pub fn blocks(&self) -> usize {
        self.blocks
    }

    #[inline]
    fn cw_len(&self, i: usize) -> usize {
        self.coded_len / self.blocks + usize::from(i < self.coded_len % self.blocks)
    }

    /// Encode `data` (`data_len()` bytes) into `out` (`coded_len()` bytes).
    pub fn encode(&self, data: &[u8], out: &mut [u8]) {
        assert_eq!(data.len(), self.data_len());
        assert_eq!(out.len(), self.coded_len);
        let Some(rs) = &self.rs else {
            out.copy_from_slice(data);
            return;
        };
        let b = self.blocks;
        let mut parity = [0u8; crate::rs::MAX_PARITY];
        let mut off = 0;
        for i in 0..b {
            let n = self.cw_len(i);
            let k = n - self.parity;
            let d = &data[off..off + k];
            off += k;
            rs.encode(d, &mut parity[..self.parity]);
            // codeword byte j of block i lives at interleaved index
            // j*b + i for the rows where every block is still present; the
            // generic formula below also handles the ragged tail.
            for j in 0..n {
                let v = if j < k { d[j] } else { parity[j - k] };
                out[self.interleaved_index(i, j)] = v;
            }
        }
    }

    /// Decode `coded` (`coded_len()` bytes, corrected in a scratch copy) into
    /// `data_out` (`data_len()` bytes). Returns the number of corrected bytes.
    pub fn decode(&self, coded: &[u8], data_out: &mut [u8]) -> Result<usize, RsError> {
        assert_eq!(coded.len(), self.coded_len);
        assert_eq!(data_out.len(), self.data_len());
        let Some(rs) = &self.rs else {
            data_out.copy_from_slice(coded);
            return Ok(0);
        };
        let b = self.blocks;
        let mut cw = [0u8; 255];
        let mut off = 0;
        let mut fixed = 0;
        for i in 0..b {
            let n = self.cw_len(i);
            let k = n - self.parity;
            for j in 0..n {
                cw[j] = coded[self.interleaved_index(i, j)];
            }
            fixed += rs.decode(&mut cw[..n])?;
            data_out[off..off + k].copy_from_slice(&cw[..k]);
            off += k;
        }
        Ok(fixed)
    }

    /// Position in the interleaved stream of byte `j` of codeword `i`.
    ///
    /// Codewords `0..r` have length `q+1`, the rest length `q`
    /// (`q = coded_len / blocks`, `r = coded_len % blocks`). Rows `0..q` hold
    /// one byte of every codeword; the final row holds the extra byte of the
    /// first `r` codewords.
    #[inline]
    fn interleaved_index(&self, i: usize, j: usize) -> usize {
        j * self.blocks + i
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_with_burst_errors() {
        for &(len, parity) in &[(2430usize, 32usize), (255, 16), (256, 16), (1000, 64), (77, 8), (500, 0)] {
            let fec = TileFec::new(len, parity).unwrap();
            let data: Vec<u8> = (0..fec.data_len()).map(|i| (i * 31 + 7) as u8).collect();
            let mut coded = vec![0u8; len];
            fec.encode(&data, &mut coded);
            if parity > 0 {
                // a contiguous burst of blocks*(parity/2) bytes hits every
                // codeword with at most parity/2 errors thanks to interleaving
                let burst = fec.blocks() * (parity / 2);
                let start = len / 3;
                for b in coded[start..(start + burst).min(len)].iter_mut() {
                    *b ^= 0xA5;
                }
            }
            let mut out = vec![0u8; fec.data_len()];
            fec.decode(&coded, &mut out).unwrap();
            assert_eq!(out, data, "len={len} parity={parity}");
        }
    }

    #[test]
    fn interleaving_is_a_permutation() {
        let fec = TileFec::new(1234, 32).unwrap();
        let mut seen = vec![false; 1234];
        for i in 0..fec.blocks() {
            for j in 0..fec.cw_len(i) {
                let idx = fec.interleaved_index(i, j);
                assert!(!seen[idx]);
                seen[idx] = true;
            }
        }
        assert!(seen.iter().all(|&s| s));
    }

    #[test]
    fn rejects_tiles_too_small_for_parity() {
        assert!(TileFec::new(30, 32).is_none());
        assert!(TileFec::new(0, 0).is_none());
    }
}
