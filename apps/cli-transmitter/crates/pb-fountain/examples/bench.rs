//! Encoder set-up and repair-symbol timings.
//! `cargo run --release -p pb-fountain --example bench [K...] [--t SYMBOL_SIZE]`

use pb_fountain::rfc::Params;
use pb_fountain::{solver, FountainEncoder};
use std::time::Instant;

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

fn main() {
    let mut t = 1200usize;
    let mut ks: Vec<usize> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--t" {
            t = args.next().and_then(|v| v.parse().ok()).expect("symbol size");
        } else {
            ks.push(a.parse().expect("K"));
        }
    }
    if ks.is_empty() {
        ks = vec![500, 2000, 8000, 16384];
    }
    for k in ks {
        let obj = data(k * t);
        let p = Params::for_k(k.min(16384) as u32);
        let (_, st) = solver::intermediate_symbols(&p, &obj[..k.min(16384) * t], t);
        let t0 = Instant::now();
        let enc = FountainEncoder::new(obj, t).unwrap();
        let setup = t0.elapsed();
        let mut buf = vec![0u8; t];
        let n = 20_000u64;
        let t1 = Instant::now();
        let mut x = 0u8;
        for i in 0..n {
            enc.packet_into(enc.total_source_symbols() + i, &mut buf);
            x ^= buf[0];
        }
        let per = t1.elapsed().as_secs_f64() / n as f64;
        println!(
            "K={k:6} T={t} blocks={} K'={} L={} inactive={} (P={}): set-up {:.3} s, repair symbol {:.2} us [{x}]",
            enc.source_blocks(),
            p.kp,
            p.l,
            st.inactive,
            p.p,
            setup.as_secs_f64(),
            per * 1e6
        );
    }
}
