//! Outer erasure code: RaptorQ (RFC 6330) over tile packets.
//!
//! The session object (the packed archive) is cut into `K` source symbols of
//! `T` bytes. The transmitter emits an endless, deterministic *stream* of
//! encoding symbols: first every source symbol once (the code is systematic,
//! so a loss-free receiver needs no decoding work at all), then repair
//! symbols for as long as the transmission runs. The receiver can rebuild the
//! object from any `K` (+ ~2) distinct symbols, in any order, from any
//! starting point. No acknowledgements are needed.

use raptorq::{
    EncodingPacket, ObjectTransmissionInformation, PayloadId, SourceBlockEncoder,
};
use std::collections::HashSet;
use thiserror::Error;

/// Largest number of source symbols we put in one RaptorQ source block.
/// (RFC 6330 allows 56403; smaller blocks keep decode latency and peak
/// memory low and let blocks finish progressively.)
pub const MAX_BLOCK_SYMBOLS: u64 = 16384;
/// Hard cap on the object size we accept from the channel (4 GiB).
pub const MAX_OBJECT_LEN: u64 = 4 << 30;
/// RFC 6330 symbol alignment used by PhotonBridge.
pub const ALIGNMENT: u8 = 8;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum FountainError {
    #[error("object is empty")]
    Empty,
    #[error("object too large")]
    TooLarge,
    #[error("invalid symbol size {0}")]
    SymbolSize(usize),
    #[error("invalid object transmission information")]
    BadOti,
    #[error("invalid packet")]
    BadPacket,
}

/// Round a tile payload capacity down to a legal RaptorQ symbol size.
pub fn symbol_size_for(capacity: usize) -> usize {
    let c = capacity.min(u16::MAX as usize);
    c - c % ALIGNMENT as usize
}

fn make_oti(len: u64, symbol_size: usize) -> Result<ObjectTransmissionInformation, FountainError> {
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
    Ok(ObjectTransmissionInformation::new(len, symbol_size as u16, z as u8, 1, ALIGNMENT))
}

/// Sizes (in symbols) of the source blocks described by `oti`.
fn block_sizes(oti: &ObjectTransmissionInformation) -> Vec<u32> {
    let kt = oti.transfer_length().div_ceil(oti.symbol_size() as u64);
    let (kl, ks, zl, zs) = raptorq::partition(kt as u32, oti.source_blocks());
    let mut v = Vec::with_capacity((zl + zs) as usize);
    v.extend(std::iter::repeat(kl).take(zl as usize));
    v.extend(std::iter::repeat(ks).take(zs as usize));
    v
}

// ---------------------------------------------------------------------------
// Encoder
// ---------------------------------------------------------------------------

pub struct FountainEncoder {
    oti: ObjectTransmissionInformation,
    data: Vec<u8>,
    symbol_size: usize,
    blocks: Vec<SourceBlockEncoder>,
    block_k: Vec<u32>,
    /// first source-symbol stream index of each block
    block_first: Vec<u64>,
    total_k: u64,
}

impl FountainEncoder {
    /// Prepare `data` for transmission with `symbol_size`-byte symbols.
    ///
    /// This precomputes the RaptorQ intermediate symbols of every block, so
    /// that generating any packet afterwards is cheap and allocation-light.
    pub fn new(data: Vec<u8>, symbol_size: usize) -> Result<FountainEncoder, FountainError> {
        let oti = make_oti(data.len() as u64, symbol_size)?;
        let block_k = block_sizes(&oti);
        let mut blocks = Vec::with_capacity(block_k.len());
        let mut block_first = Vec::with_capacity(block_k.len());
        let mut sym = 0u64;
        for (i, &k) in block_k.iter().enumerate() {
            block_first.push(sym);
            let start = sym as usize * symbol_size;
            let end = start + k as usize * symbol_size;
            if end <= data.len() {
                blocks.push(SourceBlockEncoder::new(i as u8, &oti, &data[start..end]));
            } else {
                let mut padded = data[start.min(data.len())..].to_vec();
                padded.resize(k as usize * symbol_size, 0);
                blocks.push(SourceBlockEncoder::new(i as u8, &oti, &padded));
            }
            sym += k as u64;
        }
        Ok(FountainEncoder { oti, data, symbol_size, blocks, block_k, block_first, total_k: sym })
    }

    pub fn oti(&self) -> [u8; 12] {
        self.oti.serialize()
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
    /// `out` and return its 4-byte RaptorQ payload id.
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
            let pkt = self.blocks[b].repair_packets(esi - k, 1).pop().expect("one packet");
            out.copy_from_slice(pkt.data());
        }
        PayloadId::new(sbn, esi).serialize()
    }
}

// ---------------------------------------------------------------------------
// Decoder
// ---------------------------------------------------------------------------

pub struct FountainDecoder {
    oti: ObjectTransmissionInformation,
    inner: raptorq::Decoder,
    block_k: Vec<u32>,
    block_seen: Vec<u32>,
    seen: HashSet<u32>,
    total_k: u64,
    result: Option<Vec<u8>>,
}

impl FountainDecoder {
    /// Create a decoder from the 12 OTI bytes of any packet.
    ///
    /// `expected_symbol_size` is the size implied by the frame layout; the
    /// OTI is rejected if it disagrees or describes an implausible object.
    pub fn new(oti_bytes: &[u8; 12], expected_symbol_size: usize) -> Result<FountainDecoder, FountainError> {
        let oti = ObjectTransmissionInformation::deserialize(oti_bytes);
        let t = oti.symbol_size() as usize;
        if t == 0 || t != expected_symbol_size || oti.symbol_alignment() != ALIGNMENT || t % ALIGNMENT as usize != 0 {
            return Err(FountainError::BadOti);
        }
        let len = oti.transfer_length();
        if len == 0 || len > MAX_OBJECT_LEN || oti.sub_blocks() != 1 || oti.source_blocks() == 0 {
            return Err(FountainError::BadOti);
        }
        let kt = len.div_ceil(t as u64);
        let z = oti.source_blocks() as u64;
        if kt.div_ceil(z) > MAX_BLOCK_SYMBOLS || z > kt {
            return Err(FountainError::BadOti);
        }
        // must be exactly the parameters our encoder would have chosen
        if make_oti(len, t)?.serialize() != *oti_bytes {
            return Err(FountainError::BadOti);
        }
        let block_k = block_sizes(&oti);
        Ok(FountainDecoder {
            inner: raptorq::Decoder::new(oti),
            block_seen: vec![0; block_k.len()],
            block_k,
            seen: HashSet::new(),
            total_k: kt,
            oti,
            result: None,
        })
    }

    pub fn object_len(&self) -> u64 {
        self.oti.transfer_length()
    }

    pub fn total_source_symbols(&self) -> u64 {
        self.total_k
    }

    /// Distinct symbols received so far, capped per block at that block's `K`
    /// (so the value is a true lower bound on decoding progress).
    pub fn useful_symbols(&self) -> u64 {
        self.block_seen.iter().zip(&self.block_k).map(|(&s, &k)| s.min(k) as u64).sum()
    }

    pub fn is_complete(&self) -> bool {
        self.result.is_some()
    }

    /// Feed one symbol. Returns `Ok(true)` once the whole object is decoded.
    pub fn push(&mut self, payload_id: [u8; 4], data: &[u8]) -> Result<bool, FountainError> {
        if self.result.is_some() {
            return Ok(true);
        }
        let pid = PayloadId::deserialize(&payload_id);
        let sbn = pid.source_block_number() as usize;
        if sbn >= self.block_k.len() || data.len() != self.oti.symbol_size() as usize {
            return Err(FountainError::BadPacket);
        }
        if !self.seen.insert(u32::from_be_bytes(payload_id)) {
            return Ok(false);
        }
        self.block_seen[sbn] += 1;
        if let Some(obj) = self.inner.decode(EncodingPacket::new(pid, data.to_vec())) {
            self.result = Some(obj);
        }
        Ok(self.result.is_some())
    }

    /// Take the decoded object (only once complete).
    pub fn take(&mut self) -> Option<Vec<u8>> {
        self.result.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(n: usize) -> Vec<u8> {
        let mut s = 0x9E3779B97F4A7C15u64;
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                s as u8
            })
            .collect()
    }

    fn run(len: usize, t: usize, keep: impl Fn(u64) -> bool) -> (u64, u64) {
        let obj = data(len);
        let enc = FountainEncoder::new(obj.clone(), t).unwrap();
        let mut dec = FountainDecoder::new(&enc.oti(), t).unwrap();
        let mut buf = vec![0u8; t];
        let mut used = 0u64;
        for i in 0..(enc.total_source_symbols() * 4 + 64) {
            if !keep(i) {
                continue;
            }
            let pid = enc.packet_into(i, &mut buf);
            used += 1;
            if dec.push(pid, &buf).unwrap() {
                assert_eq!(dec.take().unwrap(), obj);
                return (used, enc.total_source_symbols());
            }
        }
        panic!("did not decode");
    }

    #[test]
    fn lossless_needs_exactly_k() {
        let (used, k) = run(100_000, 1000, |_| true);
        assert_eq!(used, k);
    }

    #[test]
    fn tiny_object_single_symbol() {
        let (used, k) = run(5, 1000, |_| true);
        assert_eq!((used, k), (1, 1));
    }

    #[test]
    fn recovers_from_heavy_loss_with_small_overhead() {
        // drop 40% of everything, including source symbols
        let (used, k) = run(300_000, 1000, |i| (i * 2654435761) % 10 >= 4);
        assert!(used <= k + 4, "used {used} for k {k}");
    }

    #[test]
    fn late_joiner_using_only_repair_symbols() {
        let (used, k) = run(200_000, 512, |i| i >= 391);
        assert!(used <= k + 4, "used {used} for k {k}");
    }

    #[test]
    fn multi_block_objects() {
        // force several source blocks with a tiny symbol size
        let t = 8;
        let len = (MAX_BLOCK_SYMBOLS as usize * 2 + 100) * t;
        let obj = data(len);
        let enc = FountainEncoder::new(obj.clone(), t).unwrap();
        assert_eq!(enc.source_blocks(), 3);
        let mut dec = FountainDecoder::new(&enc.oti(), t).unwrap();
        let mut buf = vec![0u8; t];
        let mut i = 0u64;
        loop {
            if i % 5 != 0 {
                let pid = enc.packet_into(i, &mut buf);
                if dec.push(pid, &buf).unwrap() {
                    break;
                }
            }
            i += 1;
            assert!(i < enc.total_source_symbols() * 3);
        }
        assert_eq!(dec.take().unwrap(), obj);
    }

    #[test]
    fn rejects_bad_oti_and_packets() {
        let enc = FountainEncoder::new(data(10_000), 256).unwrap();
        assert!(FountainDecoder::new(&enc.oti(), 512).is_err());
        let mut bad = enc.oti();
        bad[8] = 0; // zero source blocks
        assert!(FountainDecoder::new(&bad, 256).is_err());
        let mut dec = FountainDecoder::new(&enc.oti(), 256).unwrap();
        assert!(dec.push([9, 0, 0, 0], &[0u8; 256]).is_err());
        assert!(dec.push([0, 0, 0, 0], &[0u8; 100]).is_err());
    }
}
