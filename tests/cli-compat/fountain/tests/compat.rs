//! `pb_fountain` (std-only RaptorQ encoder) against the reference,
//! `photon_fec::fountain` (the `raptorq` crate): every observable value must
//! be identical, and the reference decoder must rebuild objects from symbols
//! produced by the port alone.
//!
//! Run from the repository root: `cargo test --release -p cli-compat-fountain`

use photon_fec::{FountainDecoder, FountainEncoder as RefEncoder};
use pb_fountain::FountainEncoder as PortEncoder;

fn data(n: usize, seed: u64) -> Vec<u8> {
    let mut s = 0x9E3779B97F4A7C15u64 ^ seed.wrapping_mul(0xD1B54A32D192ED03);
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as u8
        })
        .collect()
}

fn fnv(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

const LENGTHS: [usize; 8] = [1, 7, 999, 1000, 4096, 100_000, 1_048_576, 3_000_000];
const SYMBOL_SIZES: [usize; 4] = [64, 1000, 1304, 2200];

/// Compare everything observable for one object; returns symbols compared.
fn compare(len: usize, t: usize) -> u64 {
    let obj = data(len, (len as u64) << 16 | t as u64);
    let reference = RefEncoder::new(obj.clone(), t).unwrap();
    let port = PortEncoder::new(obj, t).unwrap();
    let ctx = format!("len {len} symbol size {t}");
    assert_eq!(port.oti(), reference.oti(), "{ctx}: oti");
    assert_eq!(port.symbol_size(), reference.symbol_size(), "{ctx}");
    assert_eq!(port.object_len(), reference.object_len(), "{ctx}");
    assert_eq!(port.total_source_symbols(), reference.total_source_symbols(), "{ctx}: K");
    assert_eq!(port.source_blocks(), reference.source_blocks(), "{ctx}: Z");
    let k = reference.total_source_symbols();
    let z = reference.source_blocks() as u64;
    let mut a = vec![0u8; t];
    let mut b = vec![0u8; t];
    let far = [
        10 * k,
        10 * k + 1,
        1 << 20,
        (1 << 20) + 7,
        k + z * 70_000,
        k + z * ((1 << 24) - 2 * k),
        k + z * (1 << 24),
        u32::MAX as u64 * 3,
        u64::MAX / 2,
    ];
    let mut n = 0;
    for i in (0..k + (k / 2).max(64)).chain(far) {
        assert_eq!(port.stream_position(i), reference.stream_position(i), "{ctx}: stream_position({i})");
        a.fill(0x55);
        b.fill(0xAA);
        let pa = port.packet_into(i, &mut a);
        let pb = reference.packet_into(i, &mut b);
        assert_eq!(pa, pb, "{ctx}: payload id of {i}");
        assert!(a == b, "{ctx}: bytes of stream symbol {i} (position {:?}) differ", reference.stream_position(i));
        n += 1;
    }
    n
}

#[test]
fn identical_for_the_required_grid() {
    let mut symbols = 0;
    for &len in &LENGTHS {
        for &t in &SYMBOL_SIZES {
            symbols += compare(len, t);
        }
    }
    println!("compared {symbols} symbols");
}

#[test]
fn identical_for_symbol_sizes_of_real_capacities() {
    let mut sizes: Vec<usize> = (800..=2600).map(pb_fountain::symbol_size_for).collect();
    sizes.dedup();
    assert_eq!(sizes.len(), 226);
    for (i, &t) in sizes.iter().enumerate() {
        assert_eq!(t, photon_fec::fountain::symbol_size_for(800 + i * 8));
        assert_eq!(t % 8, 0);
        // a different object length for every size, 1 byte .. ~200 kB
        let len = [1, t - 1, t, t + 1, 37 * t + 5, 64_000 + 611 * i, 200_000 - 13 * i][i % 7];
        compare(len, t);
    }
    for c in [0usize, 1, 7, 8, 9, 63, 64, 65, 1311, 65535, 65536, 1 << 20] {
        assert_eq!(pb_fountain::symbol_size_for(c), photon_fec::fountain::symbol_size_for(c));
    }
}

#[test]
fn identical_for_every_small_block_size() {
    // K = 1..=300 with 8-byte symbols covers every K' up to 301
    for k in 1..=300usize {
        compare(k * 8 - (k % 8), 8);
    }
}

#[test]
fn identical_for_several_blocks() {
    // 3 blocks of 10956 and 2 unequal blocks (8193 + 8192)
    compare((16384 * 2 + 100) * 8, 8);
    compare(16385 * 16 - 9, 16);
    // unequal partition into 3: 40001 symbols
    compare(40_001 * 8 - 1, 8);
}

#[test]
fn errors_match() {
    for (len, t) in [(0usize, 64usize), (10, 0), (10, 7), (10, 12), (10, 65536), (8 * 16384 * 255 + 1, 8)] {
        let r = RefEncoder::new(vec![0; len], t).err().map(|e| e.to_string());
        let p = PortEncoder::new(vec![0; len], t).err().map(|e| e.to_string());
        assert!(r.is_some(), "len {len} t {t}");
        assert_eq!(p, r, "len {len} t {t}");
    }
}

/// The decisive test: the reference decoder, fed only symbols of the port
/// with ~30% dropped pseudo-randomly, rebuilds the object.
fn decode_with_loss(len: usize, t: usize, drop_percent: u64, skip_first: u64) -> (u64, u64) {
    let obj = data(len, 77 + len as u64);
    let port = PortEncoder::new(obj.clone(), t).unwrap();
    let mut dec = FountainDecoder::new(&port.oti(), t).unwrap();
    assert_eq!(dec.total_source_symbols(), port.total_source_symbols());
    let k = port.total_source_symbols();
    let mut buf = vec![0u8; t];
    let mut rng = 0x2545F4914F6CDD1Du64 ^ len as u64;
    let mut used = 0u64;
    for i in skip_first..(k * 6 + 400) {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        if (rng >> 20) % 100 < drop_percent {
            continue;
        }
        let pid = port.packet_into(i, &mut buf);
        used += 1;
        if dec.push(pid, &buf).unwrap() {
            let out = dec.take().unwrap();
            assert!(out == obj, "len {len} t {t}: decoded object differs");
            return (used, k);
        }
    }
    panic!("len {len} t {t}: reference decoder did not finish");
}

#[test]
fn reference_decoder_rebuilds_from_port_symbols_with_loss() {
    for &len in &LENGTHS {
        for &t in &SYMBOL_SIZES {
            let (used, k) = decode_with_loss(len, t, 30, 0);
            let z = k.div_ceil(16384).max(1);
            assert!(used <= k + k / 5 + 8 * z + 8, "len {len} t {t}: used {used} for K {k}");
        }
    }
}

#[test]
fn reference_decoder_rebuilds_from_repair_symbols_only() {
    // a late joiner: no source symbol at all, and 30% loss on top
    for (len, t) in [(1usize, 64usize), (999, 64), (100_000, 1000), (1_048_576, 1304), (3_000_000, 2200), (300_000, 8)] {
        let obj = data(len, 5);
        let k = PortEncoder::new(obj, t).unwrap().total_source_symbols();
        let (used, k2) = decode_with_loss(len, t, 30, k);
        assert_eq!(k, k2);
        assert!(used <= k + k / 5 + 64, "len {len} t {t}: used {used} for K {k}");
    }
}

/// Prints the regression vectors used by pb-fountain's own unit tests.
#[test]
fn regression_vectors() {
    fn unit_data(n: usize) -> Vec<u8> {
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
    let cases: [(usize, usize, u64); 6] =
        [(1, 64, 1), (999, 64, 40), (100_000, 1000, 100), (100_000, 1000, 1_000_000), (300_000, 1304, 500), (140_000, 8, 40_000)];
    let mut hashes = Vec::new();
    for (len, t, index) in cases {
        let reference = RefEncoder::new(unit_data(len), t).unwrap();
        let port = PortEncoder::new(unit_data(len), t).unwrap();
        assert!(index >= reference.total_source_symbols(), "must be a repair symbol");
        let (mut a, mut b) = (vec![0u8; t], vec![0u8; t]);
        let pa = port.packet_into(index, &mut a);
        let pb = reference.packet_into(index, &mut b);
        assert_eq!((pa, &a), (pb, &b));
        hashes.push(fnv(&b) ^ u32::from_be_bytes(pb) as u64);
    }
    println!("REGRESSION_HASHES = {hashes:#018x?}");
    // the values pinned in apps/cli-transmitter/crates/pb-fountain/src/tests.rs
    assert_eq!(hashes, PINNED, "update pb-fountain's REGRESSION_HASHES");
}

const PINNED: [u64; 6] = [
    0x5ffac3e4bc4bab89,
    0x091b5b958414ecac,
    0xc8d0fb36bcb42e78,
    0x534083d68a2617e5,
    0xd06c2fb21d015dc1,
    0x31b79ec4630e3f14,
];
