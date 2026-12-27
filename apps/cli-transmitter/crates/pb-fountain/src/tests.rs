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

fn fnv(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// The intermediate symbols must give back every source symbol through
/// Enc[] (ISI < K), zero for the padding symbols (K <= ISI < K') and must
/// satisfy the LDPC constraints.
fn check_block_consistency(len: usize, t: usize) {
    let obj = data(len);
    let enc = FountainEncoder::new(obj.clone(), t).unwrap();
    let tw = t / 8;
    let mut out = vec![0u8; t];
    let mut want = vec![0u8; t];
    for b in 0..enc.source_blocks() {
        let p = enc.blocks[b].params;
        let k = enc.block_k[b];
        assert_eq!(p.k, k);
        for isi in 0..p.kp {
            enc.enc_into(b, isi, &mut out);
            want.fill(0);
            if isi < k {
                let start = (enc.block_first[b] as usize + isi as usize) * t;
                let end = (start + t).min(obj.len());
                want[..end - start].copy_from_slice(&obj[start..end]);
            }
            assert_eq!(out, want, "len {len} t {t} block {b} isi {isi}");
        }
        // LDPC rows (section 5.3.3.3)
        let c = &enc.blocks[b].intermediate;
        let (s, w, pp, bb) = (p.s as usize, p.w as usize, p.p as usize, p.b as usize);
        let mut d = vec![0u64; s * tw];
        for i in 0..bb {
            let a = 1 + i / s;
            let mut r = i % s;
            for _ in 0..3 {
                gf256::xor(&mut d[r * tw..r * tw + tw], &c[i * tw..i * tw + tw]);
                r = (r + a) % s;
            }
        }
        for i in 0..s {
            for col in [bb + i, w + i % pp, w + (i + 1) % pp] {
                gf256::xor(&mut d[i * tw..i * tw + tw], &c[col * tw..col * tw + tw]);
            }
        }
        assert!(d.iter().all(|&x| x == 0), "LDPC constraints, len {len} t {t} block {b}");
    }
}

#[test]
fn intermediate_symbols_reproduce_the_source() {
    for (len, t) in [(1, 8), (5, 64), (640, 64), (641, 64), (6400, 64), (30_000, 104), (100_000, 1000), (400_000, 200)] {
        check_block_consistency(len, t);
    }
}

#[test]
fn every_small_block_size_solves() {
    // every K from 1 to 330 (all K' of that range), 8-byte symbols
    for k in 1..=330usize {
        check_block_consistency(k * 8 - 3, 8);
    }
}

#[test]
fn multi_block_consistency() {
    let t = 8;
    let len = (MAX_BLOCK_SYMBOLS as usize * 2 + 100) * t;
    let enc = FountainEncoder::new(data(len), t).unwrap();
    assert_eq!(enc.source_blocks(), 3);
    assert_eq!(enc.block_k, vec![10956, 10956, 10956]);
    check_block_consistency(len, t);
}

#[test]
fn partitioning() {
    assert_eq!(partition(10, 1), (10, 10, 0, 1));
    assert_eq!(partition(32868, 3), (10956, 10956, 0, 3));
    assert_eq!(partition(32869, 3), (10957, 10956, 1, 2));
    assert_eq!(block_sizes(32869, 3), vec![10957, 10956, 10956]);
    assert_eq!(block_sizes(1, 1), vec![1]);
    assert_eq!(block_sizes(16384, 1), vec![16384]);
    assert_eq!(block_sizes(16385, 2), vec![8193, 8192]);

    let e = FountainEncoder::new(vec![7u8; 1], 64).unwrap();
    assert_eq!((e.total_source_symbols(), e.source_blocks(), e.object_len(), e.symbol_size()), (1, 1, 1, 64));
    assert_eq!(e.oti(), [0, 0, 0, 0, 1, 0, 0, 64, 1, 0, 1, 8]);
    let e = FountainEncoder::new(vec![7u8; 1000], 1000).unwrap();
    assert_eq!(e.total_source_symbols(), 1);
    let e = FountainEncoder::new(vec![7u8; 1001], 1000).unwrap();
    assert_eq!(e.total_source_symbols(), 2);
    assert_eq!(e.oti(), [0, 0, 0, 0x03, 0xE9, 0, 0x03, 0xE8, 1, 0, 1, 8]);
    let e = FountainEncoder::new(vec![1u8; 16385 * 8], 8).unwrap();
    assert_eq!((e.source_blocks(), e.block_k.clone(), e.block_first.clone()), (2, vec![8193, 8192], vec![0, 8193]));
    assert_eq!(e.oti()[8], 2);
}

#[test]
fn errors_and_symbol_sizes() {
    assert_eq!(FountainEncoder::new(Vec::new(), 64).err(), Some(FountainError::Empty));
    for bad in [0usize, 7, 63, 65536, 65544] {
        assert_eq!(FountainEncoder::new(vec![0; 10], bad).err(), Some(FountainError::SymbolSize(bad)));
    }
    // more than 255 blocks
    assert_eq!(FountainEncoder::new(vec![0; 8 * 16384 * 255 + 1], 8).err(), Some(FountainError::TooLarge));
    assert_eq!(FountainError::SymbolSize(7).to_string(), "invalid symbol size 7");
    assert_eq!(FountainError::Empty.to_string(), "object is empty");
    assert_eq!(symbol_size_for(0), 0);
    assert_eq!(symbol_size_for(7), 0);
    assert_eq!(symbol_size_for(1311), 1304);
    assert_eq!(symbol_size_for(1304), 1304);
    assert_eq!(symbol_size_for(1 << 20), 65528);
}

#[test]
fn stream_positions() {
    let t = 8;
    let e = FountainEncoder::new(data(16385 * t), t).unwrap(); // blocks 8193 + 8192
    assert_eq!(e.stream_position(0), (0, 0));
    assert_eq!(e.stream_position(8192), (0, 8192));
    assert_eq!(e.stream_position(8193), (1, 0));
    assert_eq!(e.stream_position(16384), (1, 8191));
    assert_eq!(e.stream_position(16385), (0, 8193));
    assert_eq!(e.stream_position(16386), (1, 8192));
    assert_eq!(e.stream_position(16387), (0, 8194));
    // the repair index wraps before the 24-bit ESI limit
    let wrap = (1u64 << 24) - 8193 - 1;
    assert_eq!(e.stream_position(16385 + 2 * (wrap - 1)), (0, (1 << 24) - 2));
    assert_eq!(e.stream_position(16385 + 2 * wrap), (0, 8193));
    let mut buf = vec![0u8; t];
    assert_eq!(e.packet_into(8193, &mut buf), [1, 0, 0, 0]);
    assert_eq!(buf, data(16385 * t)[8193 * t..8194 * t]);
    assert_eq!(e.packet_into(16386, &mut buf), [1, 0, 0x20, 0]);
}

#[test]
fn source_symbols_and_padding() {
    let obj = data(2500);
    let e = FountainEncoder::new(obj.clone(), 1000).unwrap();
    let mut buf = vec![0xAAu8; 1000];
    assert_eq!(e.packet_into(2, &mut buf), [0, 0, 0, 2]);
    assert_eq!(&buf[..500], &obj[2000..]);
    assert!(buf[500..].iter().all(|&b| b == 0));
}

/// Repair symbols whose bytes were checked against `raptorq` 2.0.2 (through
/// `photon_fec::FountainEncoder`, see tests/cli-compat/fountain).
#[test]
fn repair_symbol_regression_vectors() {
    let got: Vec<u64> = REGRESSION_CASES
        .iter()
        .map(|&(len, t, index)| {
            let e = FountainEncoder::new(data(len), t).unwrap();
            let mut buf = vec![0u8; t];
            let pid = e.packet_into(index, &mut buf);
            fnv(&buf) ^ u32::from_be_bytes(pid) as u64
        })
        .collect();
    assert_eq!(got, REGRESSION_HASHES, "got {got:#018x?}");
}

const REGRESSION_CASES: [(usize, usize, u64); 6] =
    [(1, 64, 1), (999, 64, 40), (100_000, 1000, 100), (100_000, 1000, 1_000_000), (300_000, 1304, 500), (140_000, 8, 40_000)];
const REGRESSION_HASHES: [u64; 6] = [
    0x5ffac3e4bc4bab89,
    0x091b5b958414ecac,
    0xc8d0fb36bcb42e78,
    0x534083d68a2617e5,
    0xd06c2fb21d015dc1,
    0x31b79ec4630e3f14,
];
