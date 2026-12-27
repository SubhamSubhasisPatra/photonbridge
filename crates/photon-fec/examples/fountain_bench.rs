//! Measure RaptorQ decode time versus block size and loss rate.
//! Usage: cargo run --release -p photon-fec --example fountain_bench
use photon_fec::fountain::{FountainDecoder, FountainEncoder};
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let t: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1024);
    println!("symbol_size,k,loss,encode_setup_ms,decode_total_ms,symbols_used,overhead_symbols,decode_mbps");
    for &k in &[256usize, 1024, 4096, 8192, 16384] {
        for &loss in &[0.0f64, 0.05, 0.2, 0.5] {
            let len = k * t;
            let mut s = 0x1234567u64;
            let obj: Vec<u8> = (0..len)
                .map(|_| {
                    s ^= s << 13;
                    s ^= s >> 7;
                    s ^= s << 17;
                    s as u8
                })
                .collect();
            let t0 = Instant::now();
            let enc = FountainEncoder::new(obj.clone(), t).unwrap();
            let setup = t0.elapsed().as_secs_f64() * 1e3;
            let mut dec = FountainDecoder::new(&enc.oti(), t).unwrap();
            let mut buf = vec![0u8; t];
            let mut used = 0u64;
            let mut i = 0u64;
            let mut dec_time = 0.0;
            let mut r = 0xabcdefu64;
            loop {
                r ^= r << 13;
                r ^= r >> 7;
                r ^= r << 17;
                let drop = ((r >> 11) as f64 / (1u64 << 53) as f64) < loss;
                if !drop {
                    let pid = enc.packet_into(i, &mut buf);
                    used += 1;
                    let t1 = Instant::now();
                    let done = dec.push(pid, &buf).unwrap();
                    dec_time += t1.elapsed().as_secs_f64();
                    if done {
                        break;
                    }
                }
                i += 1;
            }
            assert_eq!(dec.take().unwrap(), obj);
            println!(
                "{t},{k},{loss},{setup:.1},{:.1},{used},{},{:.0}",
                dec_time * 1e3,
                used as i64 - enc.total_source_symbols() as i64,
                len as f64 * 8.0 / dec_time / 1e6
            );
        }
    }
}
