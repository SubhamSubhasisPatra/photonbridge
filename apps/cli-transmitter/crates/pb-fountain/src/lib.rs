//! Outer erasure code: a RaptorQ (RFC 6330) **encoder** on the standard
//! library alone.
//!
//! This mirrors the encoder side of `photon_fec::fountain` (which wraps the
//! `raptorq` crate) and produces the same bytes for every stream index: the
//! same object transmission information, the same partitioning into source
//! blocks, the same source symbols and the same repair symbols.
//!
//! The session object is cut into `K` source symbols of `T` bytes. The
//! transmitter emits an endless, deterministic *stream* of encoding symbols:
//! first every source symbol once, then repair symbols, round-robin over the
//! source blocks, for as long as the transmission runs.
//!
//! Modules: [`tables`] (RFC constants), [`rfc`] (parameters, Rand, Deg,
//! Tuple, Enc indices), [`gf256`] (field and symbol arithmetic), [`solver`]
//! (intermediate symbols).

#![forbid(unsafe_code)]

pub mod gf256;
pub mod rfc;
pub mod solver;
pub mod tables;

use rfc::{enc_indices, tuple, Params};
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// Largest number of source symbols we put in one RaptorQ source block.
pub const MAX_BLOCK_SYMBOLS: u64 = 16384;
/// Hard cap on the object size we accept (4 GiB).
pub const MAX_OBJECT_LEN: u64 = 4 << 30;
/// RFC 6330 symbol alignment used by PhotonBridge.
pub const ALIGNMENT: u8 = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FountainError {
    Empty,
    TooLarge,
    SymbolSize(usize),
    BadOti,
    BadPacket,
}

impl fmt::Display for FountainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FountainError::Empty => f.write_str("object is empty"),
            FountainError::TooLarge => f.write_str("object too large"),
            FountainError::SymbolSize(n) => write!(f, "invalid symbol size {n}"),
            FountainError::BadOti => f.write_str("invalid object transmission information"),
            FountainError::BadPacket => f.write_str("invalid packet"),
        }
    }
}

impl std::error::Error for FountainError {}

/// Round a tile payload capacity down to a legal RaptorQ symbol size.
pub fn symbol_size_for(capacity: usize) -> usize {
    let c = capacity.min(u16::MAX as usize);
    c - c % ALIGNMENT as usize
}

/// Number of source blocks `Z` for an object, after validating the sizes.
fn source_block_count(len: u64, symbol_size: usize) -> Result<u8, FountainError> {
    if len == 0 {
        return Err(FountainError::Empty);
    }
    if len > MAX_OBJECT_LEN {
        return Err(FountainError::TooLarge);
    }
    if symbol_size == 0 || symbol_size > u16::MAX as usize || symbol_size % ALIGNMENT as usize != 0 {
        return Err(FountainError::SymbolSize(symbol_size));
    }
    let kt = len.div_ceil(symbol_size as u64);
    let z = kt.div_ceil(MAX_BLOCK_SYMBOLS).max(1);
    if z > 255 {
        return Err(FountainError::TooLarge);
    }
    Ok(z as u8)
}

/// The 12 bytes of the RFC 6330 object transmission information (sections
/// 3.3.2 and 3.3.3): F (40 bits), reserved, T (16), Z (8), N (16), Al (8).
fn oti_bytes(len: u64, symbol_size: u16, z: u8) -> [u8; 12] {
    let n: u16 = 1; // sub-blocks
    [
        (len >> 32) as u8,
        (len >> 24) as u8,
        (len >> 16) as u8,
        (len >> 8) as u8,
        len as u8,
        0,
        (symbol_size >> 8) as u8,
        symbol_size as u8,
        z,
        (n >> 8) as u8,
        n as u8,
        ALIGNMENT,
    ]
}

/// Partition[I, J] of RFC 6330 section 4.4.1.2: `(IL, IS, JL, JS)`.
pub fn partition(i: u32, j: u32) -> (u32, u32, u32, u32) {
    let il = i.div_ceil(j);
    let is = i / j;
    let jl = i - is * j;
    let js = j - jl;
    (il, is, jl, js)
}

/// Sizes (in symbols) of the `z` source blocks of an object of `kt` symbols.
fn block_sizes(kt: u32, z: u8) -> Vec<u32> {
    let (kl, ks, zl, zs) = partition(kt, z as u32);
    let mut v = Vec::with_capacity((zl + zs) as usize);
    v.extend(std::iter::repeat(kl).take(zl as usize));
    v.extend(std::iter::repeat(ks).take(zs as usize));
    v
}

/// One source block: its parameters and intermediate symbols.
struct Block {
    params: Params,
    /// `L` symbols of `symbol_size / 8` little-endian words.
    intermediate: Vec<u64>,
}

pub struct FountainEncoder {
    oti: [u8; 12],
    data: Vec<u8>,
    symbol_size: usize,
    blocks: Vec<Block>,
    block_k: Vec<u32>,
    /// first source-symbol stream index of each block
    block_first: Vec<u64>,
    total_k: u64,
}

impl FountainEncoder {
    /// Prepare `data` for transmission with `symbol_size`-byte symbols.
    ///
    /// This computes the RaptorQ intermediate symbols of every block (blocks
    /// in parallel when there are several), so that generating any packet
    /// afterwards is cheap and allocation-free.
    pub fn new(data: Vec<u8>, symbol_size: usize) -> Result<FountainEncoder, FountainError> {
        let z = source_block_count(data.len() as u64, symbol_size)?;
        let oti = oti_bytes(data.len() as u64, symbol_size as u16, z);
        let kt = (data.len() as u64).div_ceil(symbol_size as u64);
        let block_k = block_sizes(kt as u32, z);
        let mut block_first = Vec::with_capacity(block_k.len());
        let mut sym = 0u64;
        for &k in &block_k {
            block_first.push(sym);
            sym += k as u64;
        }

        let build = |b: usize| -> Block {
            let k = block_k[b] as usize;
            let start = (block_first[b] as usize * symbol_size).min(data.len());
            let end = (start + k * symbol_size).min(data.len());
            let params = Params::for_k(k as u32);
            let (intermediate, _) = solver::intermediate_symbols(&params, &data[start..end], symbol_size);
            Block { params, intermediate }
        };
        let n = block_k.len();
        let threads = std::thread::available_parallelism().map(|v| v.get()).unwrap_or(1).min(n);
        let blocks: Vec<Block> = if threads <= 1 {
            (0..n).map(build).collect()
        } else {
            let next = AtomicUsize::new(0);
            let done: Mutex<Vec<Option<Block>>> = Mutex::new((0..n).map(|_| None).collect());
            std::thread::scope(|scope| {
                for _ in 0..threads {
                    scope.spawn(|| loop {
                        let b = next.fetch_add(1, Ordering::Relaxed);
                        if b >= n {
                            break;
                        }
                        let block = build(b);
                        done.lock().unwrap_or_else(|e| e.into_inner())[b] = Some(block);
                    });
                }
            });
            let done = done.into_inner().unwrap_or_else(|e| e.into_inner());
            done.into_iter().map(|b| b.expect("every block built")).collect()
        };

        Ok(FountainEncoder { oti, data, symbol_size, blocks, block_k, block_first, total_k: sym })
    }

    pub fn oti(&self) -> [u8; 12] {
        self.oti
    }

    pub fn symbol_size(&self) -> usize {
        self.symbol_size
    }

    pub fn object_len(&self) -> usize {
        self.data.len()
    }

    /// Total number of source symbols `K` over all blocks.
    pub fn total_source_symbols(&self) -> u64 {
        self.total_k
    }

    pub fn source_blocks(&self) -> usize {
        self.blocks.len()
    }

    /// Map a stream index to (source block number, encoding symbol id).
    ///
    /// Indices `0..K` are the source symbols in object order. Indices beyond
    /// that are repair symbols, taken round-robin from the blocks.
    pub fn stream_position(&self, index: u64) -> (u8, u32) {
        if index < self.total_k {
            let b = match self.block_first.binary_search(&index) {
                Ok(b) => b,
                Err(b) => b - 1,
            };
            (b as u8, (index - self.block_first[b]) as u32)
        } else {
            let j = index - self.total_k;
            let z = self.blocks.len() as u64;
            let b = (j % z) as usize;
            let k = self.block_k[b] as u64;
            // ESIs are 24 bits; wrap the repair index long before that limit.
            let repair = (j / z) % ((1u64 << 24) - k - 1);
            (b as u8, (k + repair) as u32)
        }
    }

    /// Write the `symbol_size` payload bytes of stream symbol `index` into
    /// `out` and return its 4-byte RaptorQ payload id (SBN, then the 24-bit
    /// ESI, big-endian).
    pub fn packet_into(&self, index: u64, out: &mut [u8]) -> [u8; 4] {
        assert_eq!(out.len(), self.symbol_size);
        let (sbn, esi) = self.stream_position(index);
        let b = sbn as usize;
        let k = self.block_k[b];
        if esi < k {
            let start = (self.block_first[b] as usize + esi as usize) * self.symbol_size;
            let end = (start + self.symbol_size).min(self.data.len());
            let have = end.saturating_sub(start);
            if have > 0 {
                out[..have].copy_from_slice(&self.data[start..end]);
            }
            out[have..].fill(0);
        } else {
            // repair symbol: internal symbol id K' + (ESI - K), section 5.3.4
            let kp = self.blocks[b].params.kp;
            self.enc_into(b, kp + (esi - k), out);
        }
        [sbn, (esi >> 16) as u8, (esi >> 8) as u8, esi as u8]
    }

    /// Enc[K', C, tuple] for internal symbol id `isi` of block `b`.
    fn enc_into(&self, b: usize, isi: u32, out: &mut [u8]) {
        let block = &self.blocks[b];
        let tw = self.symbol_size / 8;
        let mut first = true;
        enc_indices(&block.params, tuple(&block.params, isi), |i| {
            let sym = &block.intermediate[i * tw..i * tw + tw];
            if first {
                first = false;
                for (o, w) in out.chunks_exact_mut(8).zip(sym) {
                    o.copy_from_slice(&w.to_le_bytes());
                }
            } else {
                for (o, w) in out.chunks_exact_mut(8).zip(sym) {
                    let v = u64::from_le_bytes([o[0], o[1], o[2], o[3], o[4], o[5], o[6], o[7]]) ^ w;
                    o.copy_from_slice(&v.to_le_bytes());
                }
            }
        });
    }
}

#[cfg(test)]
mod tests;
