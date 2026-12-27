//! `photon-bench` — the PhotonBridge benchmark suite.
//!
//! Every number this tool prints comes from the *simulated* optical channel
//! in `sim.rs` (or, for `speed` and `fec`, from the host CPU). Nothing here
//! is a measurement of real display/camera hardware.
//!
//! ```text
//! photon-bench all [--quick] [--out DIR]     run everything, write CSV/SVG/REPORT.md
//! photon-bench experiment --family binary|grayscale|multilevel|visual-mimo --out DIR
//! photon-bench capacity|sweep|distance|fec|transfer|speed|frames|timing [--out DIR] [--quick]
//! ```

use photon_benchmark::corpus::{default_roots, random_bytes, source_tree};
use photon_benchmark::link::{probe, run_transfer, LinkConfig, ProbeResult};
use photon_benchmark::sim::{write_png, Camera, LinearFrame, Optics, Timing};
use photon_benchmark::svg::{bar_chart, line_chart, Series};
use photon_codec::{FrameLayout, PixelOrder, Profile};
use photon_decoder::{DemodConfig, Demodulator};
use photon_fec::lt::{LtDecoder, LtParams};
use photon_fec::{FountainDecoder, FountainEncoder};
use photon_protocol::{splitmix64, Modulation};
use photon_renderer::{TxOptions, TxSession};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

struct Ctx {
    out: PathBuf,
    quick: bool,
    report: String,
    /// `--only random|source`: restrict the transfer benchmark to one payload kind.
    only: Option<String>,
}

impl Ctx {
    fn write(&self, name: &str, content: &str) {
        let p = self.out.join(name);
        std::fs::write(&p, content).unwrap_or_else(|e| panic!("cannot write {}: {e}", p.display()));
        eprintln!("  wrote {}", p.display());
    }
}

fn tx_for(profile: Profile, payload: usize, seed: u64) -> TxSession {
    let data = random_bytes(payload, seed);
    TxSession::from_memory(&[("payload.bin", &data)], &TxOptions { profile, session_id: Some(0x5EED_0000 | seed as u32), ..Default::default() })
        .expect("session")
}

fn mbps(v: f64) -> String {
    format!("{:.2}", v / 1e6)
}

// ---------------------------------------------------------------------------
// capacity: what each profile carries per frame (pure arithmetic)
// ---------------------------------------------------------------------------

fn capacity(ctx: &mut Ctx) {
    eprintln!("capacity");
    let mut csv = String::from(
        "profile,modulation,cell_px,rs_parity,cols,rows,tiles,data_area_pct,raw_bits_per_frame,payload_bytes_per_frame,code_rate,raw_mbps_30,raw_mbps_60,payload_mbps_30,payload_mbps_60\n",
    );
    let mut md = String::from(
        "| Profile | Modulation | Cell | Grid | Tiles | Raw bits/frame | Payload bytes/frame | Efficiency | Raw @30 / @60 fps | Max transport @30 / @60 fps |\n|---|---|---:|---|---:|---:|---:|---:|---:|---:|\n",
    );
    for p in Profile::ALL {
        let l = FrameLayout::new(p.descriptor()).expect("layout");
        let raw = l.raw_bits_per_frame() as f64;
        let pay = l.payload_bytes_per_frame() as f64 * 8.0;
        let _ = writeln!(
            csv,
            "{},{},{},{},{},{},{},{:.1},{},{},{:.3},{},{},{},{}",
            p.name,
            p.modulation.name(),
            p.cell_px,
            p.rs_parity,
            l.cols,
            l.rows,
            l.tile_count(),
            l.data_area_fraction() * 100.0,
            raw,
            l.payload_bytes_per_frame(),
            pay / raw,
            mbps(raw * 30.0),
            mbps(raw * 60.0),
            mbps(pay * 30.0),
            mbps(pay * 60.0)
        );
        let _ = writeln!(
            md,
            "| {} | {} | {} px | {}x{} | {} | {} | {} | {:.0}% | {} / {} Mbit/s | {} / {} Mbit/s |",
            p.name,
            p.modulation.name(),
            p.cell_px,
            l.cols,
            l.rows,
            l.tile_count(),
            raw,
            l.payload_bytes_per_frame(),
            pay / raw * 100.0,
            mbps(raw * 30.0),
            mbps(raw * 60.0),
            mbps(pay * 30.0),
            mbps(pay * 60.0)
        );
    }
    ctx.write("capacity.csv", &csv);
    let _ = write!(
        ctx.report,
        "## 1. Frame capacity (arithmetic, 1920x1080 region)\n\n\
         These are properties of the frame layout, not throughput. \"Raw\" counts every data cell; \
         \"max transport\" is what is left after Reed-Solomon parity, packet headers and CRCs if *every* tile of *every* frame is received.\n\n{md}\n"
    );
}

// ---------------------------------------------------------------------------
// sweep: static channel, one parameter at a time
// ---------------------------------------------------------------------------

struct SweepRow {
    profile: &'static str,
    param: &'static str,
    value: f64,
    eq: bool,
    r: ProbeResult,
    payload_bps_60: f64,
}

fn sweep(ctx: &mut Ctx) {
    eprintln!("sweep (simulated static channel)");
    let frames = if ctx.quick { 1 } else { 3 };
    let profiles: Vec<Profile> = if ctx.quick { vec![Profile::BALANCED, Profile::FAST] } else { Profile::ALL.to_vec() };
    type Setter = fn(&mut Optics, f64);
    let params: [(&str, &str, Vec<f64>, Setter); 6] = [
        ("scale", "camera pixels per display pixel", vec![0.9, 1.1, 1.3, 1.5, 1.7, 1.9], |o, v| o.fill = (v * 1920.0 / 3840.0) as f32),
        ("blur_sigma", "blur sigma (camera pixels)", vec![0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0], |o, v| o.blur_sigma = v as f32),
        ("noise_x", "noise relative to nominal", vec![0.0, 1.0, 2.0, 4.0, 8.0, 16.0], |o, v| {
            o.read_noise *= v as f32;
            o.shot_noise *= (v * v) as f32;
        }),
        ("yaw_deg", "horizontal viewing angle (degrees), region at 70% of frame width", vec![0.0, 5.0, 10.0, 15.0, 20.0, 30.0], |o, v| {
            o.yaw_deg = v as f32;
            o.fill = 0.7; // keep the near edge of the panel inside the frame
        }),
        ("white_level", "exposure of panel white (fraction of sensor range)", vec![0.1, 0.2, 0.4, 0.6, 0.85, 1.2, 1.6], |o, v| o.white_level = v as f32),
        ("crosstalk", "colour crosstalk per channel", vec![0.0, 0.04, 0.08, 0.12, 0.16, 0.2], |o, v| o.crosstalk = v as f32),
    ];
    let mut rows: Vec<SweepRow> = Vec::new();
    for p in &profiles {
        let tx = tx_for(*p, 2_000_000, 7);
        let pay = tx.info().payload_bps(60.0);
        for (name, _, values, set) in &params {
            for &v in values {
                let mut o = Optics::nominal_4k();
                set(&mut o, v);
                for eq in [true, false] {
                    if !eq && *name != "blur_sigma" && *name != "scale" {
                        continue;
                    }
                    let r = probe(&tx, &o, DemodConfig { equalize: eq, ..Default::default() }, frames);
                    eprintln!("  {:9} {:11}={:<5} eq={:5} tiles {:.3} ber {:.2e}", p.name, name, v, eq, r.tile_rate(), r.ber());
                    rows.push(SweepRow { profile: p.name, param: name, value: v, eq, r, payload_bps_60: pay });
                }
            }
        }
    }
    let mut csv = String::from(
        "profile,param,value,equalizer,scale_cam_px_per_display_px,frames,locked,tile_success,pre_fec_ber,eq_tap,expected_transport_mbps_60fps,decode_ms\n",
    );
    for r in &rows {
        let _ = writeln!(
            csv,
            "{},{},{},{},{:.3},{},{},{:.4},{:.3e},{:.3},{},{:.2}",
            r.profile,
            r.param,
            r.value,
            r.eq,
            r.r.scale,
            r.r.frames,
            r.r.locked,
            r.r.tile_rate(),
            r.r.ber(),
            r.r.eq_beta,
            mbps(r.payload_bps_60 * r.r.tile_rate()),
            r.r.decode_ms
        );
    }
    ctx.write("sweep.csv", &csv);
    let _ = write!(
        ctx.report,
        "## 2. Channel sweeps (SIMULATED, static frames)\n\n\
         One parameter is varied at a time around the nominal simulated channel (4K sensor, region filling 90% of the frame width = 1.8 camera px per display px, \
         blur sigma 1.0 px, 6% colour crosstalk, 15% vignetting, NV12 4:2:0 output). Each point photographs {frames} frame(s) with a cold start (full acquisition). \
         \"Tile success\" is the share of tiles that pass Reed-Solomon and CRC; the fountain code turns it directly into throughput. \
         A frame on which acquisition fails counts as all tiles lost.\n\n\
         The viewing-angle sweep is run with the region at 70% of the frame width (1.4 camera px per display px) so that the tilted panel stays in view. \
         The 2-pixel profiles are below their minimum scale there and fail at every angle for that reason, not because of the angle.\n\n"
    );
    for (name, label, _, _) in &params {
        let series = |f: &dyn Fn(&SweepRow) -> f64| -> Vec<Series> {
            profiles
                .iter()
                .map(|p| Series {
                    name: p.name.to_string(),
                    points: rows.iter().filter(|r| r.profile == p.name && r.param == *name && r.eq).map(|r| (r.value, f(r))).collect(),
                })
                .collect()
        };
        let tiles = line_chart(&format!("Tile success vs {label} (simulated)"), label, "tile success rate", &series(&|r| r.r.tile_rate()), None);
        let ber = line_chart(&format!("Pre-FEC bit error rate vs {label} (simulated)"), label, "bit error rate", &series(&|r| r.r.ber()), Some(1e-6));
        ctx.write(&format!("sweep_{name}_tiles.svg"), &tiles);
        ctx.write(&format!("sweep_{name}_ber.svg"), &ber);
        let _ = writeln!(ctx.report, "![tile success vs {name}](sweep_{name}_tiles.svg)\n\n![BER vs {name}](sweep_{name}_ber.svg)\n");
    }
    // equaliser on/off
    let mut md = String::from("| Profile | Blur sigma | BER without equaliser | BER with equaliser | Tiles without | Tiles with |\n|---|---:|---:|---:|---:|---:|\n");
    for p in &profiles {
        for r in rows.iter().filter(|r| r.profile == p.name && r.param == "blur_sigma" && r.eq) {
            if let Some(off) = rows.iter().find(|o| o.profile == p.name && o.param == "blur_sigma" && !o.eq && o.value == r.value) {
                let _ = writeln!(md, "| {} | {} | {:.2e} | {:.2e} | {:.3} | {:.3} |", p.name, r.value, off.r.ber(), r.r.ber(), off.r.tile_rate(), r.r.tile_rate());
            }
        }
    }
    let _ = write!(ctx.report, "### Effect of the pilot-trained equaliser (simulated)\n\n{md}\n");
}

// ---------------------------------------------------------------------------
// distance: geometry of a 70-degree camera in front of real monitors
// ---------------------------------------------------------------------------

fn distance(ctx: &mut Ctx) {
    eprintln!("distance (simulated)");
    // (label, panel width in mm, horizontal pixels)
    let panels = [("24\" 1080p monitor", 531.0f64, 1920.0f64), ("15.6\" 1080p laptop", 344.0, 1920.0)];
    let hfov = 70.0f64.to_radians();
    let mut csv = String::from(
        "panel,distance_cm,fov_width_mm,region_px,module_px,fill,cam_px_per_display_px,profile,tile_success,pre_fec_ber,payload_bytes_per_frame,expected_transport_mbps_30,expected_transport_mbps_60\n",
    );
    let mut md = String::from(
        "| Panel | Distance | Region shown | Camera px / display px | Profile | Tile success | Expected transport @30 / @60 fps |\n|---|---:|---|---:|---|---:|---:|\n",
    );
    let frames = if ctx.quick { 1 } else { 2 };
    for (label, width_mm, px) in panels {
        let pitch = width_mm / px;
        for d_cm in [20.0f64, 30.0, 40.0, 50.0] {
            let fov_mm = 2.0 * d_cm * 10.0 * (hfov / 2.0).tan();
            // largest region that fits 92% of the field of view (and the panel)
            let fit_px = (fov_mm * 0.92 / pitch).min(px);
            let module = ((fit_px / 320.0).floor() as u8).clamp(2, 6);
            let region_px = 320.0 * module as f64;
            let fill = region_px * pitch / fov_mm;
            let scale = fill * 3840.0 / region_px;
            // cells of roughly 5 camera pixels (8 colours) and 3.4 camera pixels
            let candidates: Vec<u8> = {
                let mut v: Vec<u8> = [5.2f64, 3.5].iter().map(|want| ((want / scale).round() as u8).clamp(1, 6)).collect();
                v.dedup();
                v
            };
            for cell in candidates {
                let profile = Profile::custom(module, cell, Modulation::Rgb8, 32);
                let Ok(tx) = TxSession::from_memory(&[("p.bin", &random_bytes(1_000_000, 3))], &TxOptions { profile, session_id: Some(9), ..Default::default() }) else {
                    continue;
                };
                let mut o = Optics::nominal_4k();
                o.fill = fill as f32;
                let r = probe(&tx, &o, DemodConfig::default(), frames);
                let pay = tx.info().payload_bytes_per_frame as f64;
                let name = format!("{cell} px cells, 8 colours");
                eprintln!("  {label} {d_cm} cm m={module} cell={cell} scale {scale:.2} tiles {:.3}", r.tile_rate());
                let _ = writeln!(
                    csv,
                    "{label},{d_cm},{fov_mm:.0},{}x{},{module},{fill:.3},{scale:.2},{name},{:.4},{:.3e},{pay},{},{}",
                    region_px,
                    region_px * 9.0 / 16.0,
                    r.tile_rate(),
                    r.ber(),
                    mbps(pay * 8.0 * 30.0 * r.tile_rate()),
                    mbps(pay * 8.0 * 60.0 * r.tile_rate())
                );
                let _ = writeln!(
                    md,
                    "| {label} | {d_cm:.0} cm | {:.0}x{:.0} px ({:.0} mm wide) | {scale:.2} | {name} | {:.3} | {} / {} Mbit/s |",
                    region_px,
                    region_px * 9.0 / 16.0,
                    region_px * pitch,
                    r.tile_rate(),
                    mbps(pay * 8.0 * 30.0 * r.tile_rate()),
                    mbps(pay * 8.0 * 60.0 * r.tile_rate())
                );
            }
        }
    }
    ctx.write("distance.csv", &csv);
    let _ = write!(
        ctx.report,
        "## 3. Working distance (SIMULATED geometry)\n\n\
         A camera with a 70 degree horizontal field of view sees a strip {:.0} mm wide at 20 cm and {:.0} mm at 50 cm. \
         The transmitter therefore shrinks the active region (module size) until it fits the field of view; closer means a smaller region \
         photographed at higher magnification. Cell size is then chosen so a cell covers about 5 or about 3.5 camera pixels. \
         Focus is assumed perfect at every distance, which a real phone will not deliver at 20 cm.\n\n{md}\n",
        2.0 * 200.0 * (hfov / 2.0).tan(),
        2.0 * 500.0 * (hfov / 2.0).tan()
    );
}

// ---------------------------------------------------------------------------
// fec: reception overhead of RaptorQ vs LT vs plain repetition (no optics)
// ---------------------------------------------------------------------------

fn uniform(state: &mut u64) -> f64 {
    (splitmix64(state) >> 11) as f64 / (1u64 << 53) as f64
}

/// Symbols that must be *transmitted* until the object decodes, relative to K.
fn fec_trial(scheme: &str, k: usize, loss: f64, seed: u64) -> f64 {
    let mut rng = seed;
    match scheme {
        "raptorq" => {
            let t = 16;
            let enc = FountainEncoder::new(random_bytes(k * t, seed), t).expect("encoder");
            let mut dec = FountainDecoder::new(&enc.oti(), t).expect("decoder");
            let mut buf = vec![0u8; t];
            for i in 0u64.. {
                if uniform(&mut rng) < loss {
                    continue;
                }
                let pid = enc.packet_into(i, &mut buf);
                if dec.push(pid, &buf).expect("valid packet") {
                    return (i + 1) as f64 / k as f64;
                }
            }
            unreachable!()
        }
        "carousel" => {
            let mut have = vec![false; k];
            let mut missing = k;
            for i in 0u64.. {
                if uniform(&mut rng) < loss {
                    continue;
                }
                let s = (i % k as u64) as usize;
                if !have[s] {
                    have[s] = true;
                    missing -= 1;
                    if missing == 0 {
                        return (i + 1) as f64 / k as f64;
                    }
                }
            }
            unreachable!()
        }
        _ => {
            let mut dec = LtDecoder::new(k, LtParams::default());
            for i in 0u64.. {
                if uniform(&mut rng) < loss {
                    continue;
                }
                if dec.push(seed.wrapping_mul(1_000_003).wrapping_add(i)) {
                    return (i + 1) as f64 / k as f64;
                }
                if i > 60 * k as u64 + 2000 {
                    return f64::NAN;
                }
            }
            unreachable!()
        }
    }
}

fn fec(ctx: &mut Ctx) {
    eprintln!("fec (symbol-level erasure simulation)");
    let ks: &[usize] = if ctx.quick { &[36, 1000] } else { &[10, 36, 100, 1000, 10000] };
    let losses = [0.0, 0.05, 0.2, 0.5];
    let mut csv = String::from("scheme,k,loss,trials,mean_transmitted_over_k,ideal_over_k,overhead_vs_ideal_pct\n");
    let mut md = String::from("| K (source symbols) | Loss | Ideal 1/(1-p) | RaptorQ | LT (robust soliton) | Repeat (carousel) |\n|---:|---:|---:|---:|---:|---:|\n");
    let mut bars: Vec<(String, Vec<f64>)> = ["raptorq", "lt", "carousel"].iter().map(|s| (s.to_string(), Vec::new())).collect();
    let mut cats = Vec::new();
    for &k in ks {
        for &loss in &losses {
            let trials = if k >= 10000 { 3 } else if k >= 1000 { 10 } else { 40 };
            let ideal = 1.0 / (1.0 - loss);
            let mut cells = Vec::new();
            for (si, scheme) in ["raptorq", "lt", "carousel"].iter().enumerate() {
                let vals: Vec<f64> = (0..trials).map(|t| fec_trial(scheme, k, loss, 1000 + t as u64 * 7919 + k as u64)).filter(|v| v.is_finite()).collect();
                let mean = vals.iter().sum::<f64>() / vals.len().max(1) as f64;
                let _ = writeln!(csv, "{scheme},{k},{loss},{trials},{mean:.4},{ideal:.4},{:.1}", (mean / ideal - 1.0) * 100.0);
                cells.push(mean);
                if loss == 0.2 {
                    bars[si].1.push((mean / ideal - 1.0) * 100.0);
                }
            }
            if loss == 0.2 {
                cats.push(format!("K={k}"));
            }
            let _ = writeln!(md, "| {k} | {:.0}% | {ideal:.3} | {:.3} | {:.3} | {:.3} |", loss * 100.0, cells[0], cells[1], cells[2]);
            eprintln!("  K={k} loss={loss} raptorq {:.3} lt {:.3} carousel {:.3}", cells[0], cells[1], cells[2]);
        }
    }
    ctx.write("fec.csv", &csv);
    ctx.write("fec_overhead.svg", &bar_chart("Extra transmission needed at 20% tile loss", "object size", "% above the ideal 1/(1-p)", &cats, &bars));
    let _ = write!(
        ctx.report,
        "## 4. Erasure coding: transmitted symbols needed, as a multiple of K (symbol-level simulation)\n\n\
         Independent random symbol loss, no optics involved. \"Ideal\" is what a perfect erasure code needs. \
         A value of 1.25 means the transmitter had to show 1.25 x K symbols before the receiver could finish.\n\n{md}\n\
         ![FEC overhead](fec_overhead.svg)\n\n"
    );
}

// ---------------------------------------------------------------------------
// transfer: whole files through the simulated link
// ---------------------------------------------------------------------------

fn harsh() -> Optics {
    Optics { fill: 0.8, yaw_deg: 8.0, pitch_deg: -4.0, blur_sigma: 1.5, read_noise: 0.004, shot_noise: 0.0008, crosstalk: 0.1, vignette: 0.25, ..Optics::nominal_4k() }
}

const TRANSFER_HEADER: &str = "scenario,profile,payload,size_label,repeat,success,file_bytes,archive_bytes,compression_ratio,data_fps,raw_optical_mbps,max_transport_mbps,decoded_transport_mbps,verified_goodput_mbps,transfer_s,startup_s,verify_s,tiles_ok,tiles_failed,tile_success,display_frame_loss,channel_byte_error_rate,transmitted_over_k,symbols_needed,captures,render_ms_per_frame,decode_ms_per_capture,cpu_s,peak_rss_mb";

fn transfer(ctx: &mut Ctx) {
    eprintln!("transfer (simulated link)");
    let sizes: &[(usize, &str)] =
        if ctx.quick { &[(100_000, "100 KB"), (1_000_000, "1 MB")] } else { &[(100_000, "100 KB"), (1_000_000, "1 MB"), (10_000_000, "10 MB"), (50_000_000, "50 MB"), (100_000_000, "100 MB")] };
    struct Scenario {
        name: &'static str,
        profile: Profile,
        cfg: LinkConfig,
        note: &'static str,
    }
    let scenarios = [
        Scenario { name: "balanced-30", profile: Profile::BALANCED, cfg: LinkConfig::timed(Optics::nominal_4k(), Timing::hold2_cam60()), note: "3 px cells, 30 data fps, 60 fps camera, nominal channel" },
        Scenario { name: "balanced-60", profile: Profile::BALANCED, cfg: LinkConfig::timed(Optics::nominal_4k(), Timing::hold1_cam120()), note: "3 px cells, 60 data fps, 120 fps camera, nominal channel" },
        Scenario { name: "fast-60", profile: Profile::FAST, cfg: LinkConfig::timed(Optics::nominal_4k(), Timing::hold1_cam120()), note: "2 px cells, 60 data fps, 120 fps camera, nominal channel" },
        Scenario { name: "robust-30-harsh", profile: Profile::ROBUST, cfg: LinkConfig::timed(harsh(), Timing::hold2_cam60()), note: "4 px cells, 30 data fps, 60 fps camera, harsh channel (smaller in frame, tilted, blur sigma 1.5, more noise, crosstalk and vignetting)" },
    ];
    let kinds: Vec<&str> = ["random", "source"].into_iter().filter(|k| ctx.only.as_deref().map_or(true, |o| o == *k)).collect();
    let roots = default_roots();
    let tmp = std::env::temp_dir().join(format!("photon-bench-{}", std::process::id()));
    // Rows of the payload kinds that are not being run are kept from the previous run.
    let mut rows: Vec<String> = std::fs::read_to_string(ctx.out.join("transfer.csv"))
        .map(|old| old.lines().skip(1).filter(|l| l.split(',').nth(2).is_some_and(|k| !kinds.contains(&k)) && ctx.only.is_some()).map(str::to_string).collect())
        .unwrap_or_default();
    for &(size, label) in sizes {
        for kind in &kinds {
            let files: Vec<(String, Vec<u8>)> =
                if *kind == "random" { vec![("payload/random.bin".into(), random_bytes(size, size as u64))] } else { source_tree(&roots, size) };
            let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
            for sc in &scenarios {
                let repeats = if ctx.quick || size >= 50_000_000 { 1 } else { 3 };
                for rep in 0..repeats {
                    let t0 = Instant::now();
                    let tx = TxSession::from_memory(&refs, &TxOptions { profile: sc.profile, session_id: Some(0xB000 + rep as u32), ..Default::default() }).expect("session");
                    let startup = t0.elapsed().as_secs_f64();
                    let info = tx.info().clone();
                    let mut cfg = sc.cfg.clone();
                    cfg.optics.seed = 17 + rep as u64;
                    if let Some(t) = &mut cfg.timing {
                        t.phase_s += rep as f64 * 0.0037;
                    }
                    let fps = cfg.data_fps();
                    cfg.max_seconds = info.pass_seconds(fps) * 6.0 + 5.0;
                    let dir = tmp.join(format!("{}-{kind}-{size}-{rep}", sc.name));
                    let r = run_transfer(&tx, &cfg, &dir);
                    let _ = std::fs::remove_dir_all(&dir);
                    let s = &r.status;
                    // Rates over the whole simulated time, from the moment the first frame
                    // appears on the panel (acquisition included) to completion.
                    let total = r.stream_seconds.max(1.0 / fps);
                    let transport = if r.success { info.object_len as f64 * 8.0 / total } else { 0.0 };
                    let goodput = if r.success { info.file_bytes as f64 * 8.0 / (total + s.verify_seconds) } else { 0.0 };
                    let sent_over_k = r.data_frames_shown as f64 * info.tiles as f64 / info.source_symbols.max(1) as f64;
                    let tile_rate = s.tiles_ok as f64 / (s.tiles_ok + s.tiles_failed).max(1) as f64;
                    rows.push(format!(
                        "{},{},{kind},{label},{rep},{},{},{},{:.3},{fps},{},{},{},{},{total:.3},{startup:.3},{:.3},{},{},{tile_rate:.4},{:.4},{:.3e},{sent_over_k:.3},{},{},{:.2},{:.2},{:.1},{:.0}",
                        sc.name,
                        sc.profile.name,
                        r.success,
                        info.file_bytes,
                        info.object_len,
                        info.file_bytes as f64 / info.object_len as f64,
                        mbps(info.raw_bps(fps)),
                        mbps(info.payload_bps(fps)),
                        mbps(transport),
                        mbps(goodput),
                        s.verify_seconds,
                        s.tiles_ok,
                        s.tiles_failed,
                        s.display_frame_loss(),
                        s.channel_byte_error_rate(),
                        s.symbols_needed,
                        r.captures,
                        r.render_ms_per_frame,
                        r.decode_ms_per_capture,
                        r.cpu_seconds,
                        r.peak_rss_mb
                    ));
                    eprintln!(
                        "  {:16} {label:>7} {kind:6} rep{rep} ok={} {total:.2}s transport {} goodput {} Mbit/s tiles {tile_rate:.3} sent/K {sent_over_k:.2} (wall {:.0}s)",
                        sc.name,
                        r.success,
                        mbps(transport),
                        mbps(goodput),
                        r.wall_seconds
                    );
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);

    // Everything below is derived from the rows, so that a partial rerun
    // (`--only random` / `--only source`) produces a complete report.
    let col = |row: &str, i: usize| row.split(',').nth(i).unwrap_or("").to_string();
    let num = |row: &str, i: usize| col(row, i).parse::<f64>().unwrap_or(0.0);
    let size_rank = |label: &str| sizes.iter().position(|(_, l)| *l == label).unwrap_or(usize::MAX);
    let scen_rank = |name: &str| scenarios.iter().position(|s| s.name == name).unwrap_or(usize::MAX);
    rows.sort_by_key(|r| (size_rank(&col(r, 3)), col(r, 2), scen_rank(&col(r, 0)), col(r, 4)));
    ctx.write("transfer.csv", &format!("{TRANSFER_HEADER}\n{}\n", rows.join("\n")));

    let mut md = String::from(
        "| Scenario | Payload | Size | OK | Archive | Compression | Raw optical | Max transport | Decoded transport | **Verified goodput** | Total time | Tile success | Sent / K |\n|---|---|---:|:-:|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n",
    );
    let mut cats: Vec<String> = Vec::new();
    let mut chart: Vec<(String, Vec<f64>)> = scenarios.iter().map(|s| (s.name.to_string(), Vec::new())).collect();
    for &(_, label) in sizes {
        for kind in ["random", "source"] {
            let group: Vec<&String> = rows.iter().filter(|r| col(r, 3) == label && col(r, 2) == kind).collect();
            if group.is_empty() {
                continue;
            }
            cats.push(format!("{label} {kind}"));
            for (si, sc) in scenarios.iter().enumerate() {
                let reps: Vec<&&String> = group.iter().filter(|r| col(r, 0) == sc.name).collect();
                let ok: Vec<f64> = reps.iter().filter(|r| col(r, 5) == "true").map(|r| num(r, 13)).collect();
                chart[si].1.push(if ok.is_empty() { 0.0 } else { ok.iter().sum::<f64>() / ok.len() as f64 });
                if let Some(r) = reps.first() {
                    let _ = writeln!(
                        md,
                        "| {} | {kind} | {label} | {} | {:.2} MB | {:.2}x | {} | {} | {} | **{}** Mbit/s | {:.2} s | {:.3} | {:.2} |",
                        sc.name,
                        if col(r, 5) == "true" { "yes" } else { "NO" },
                        num(r, 7) / 1e6,
                        num(r, 8),
                        col(r, 10),
                        col(r, 11),
                        col(r, 12),
                        col(r, 13),
                        num(r, 14),
                        num(r, 19),
                        num(r, 22)
                    );
                }
            }
        }
    }
    ctx.write("transfer_goodput.svg", &bar_chart("Verified goodput by payload (SIMULATED link)", "payload", "Mbit/s of original file bytes", &cats, &chart));
    let random_only: Vec<(String, Vec<f64>)> = chart
        .iter()
        .map(|(n, v)| (n.clone(), v.iter().zip(&cats).filter(|(_, c)| c.ends_with("random")).map(|(v, _)| *v).collect()))
        .collect();
    let random_cats: Vec<String> = cats.iter().filter(|c| c.ends_with("random")).cloned().collect();
    ctx.write(
        "transfer_goodput_random.svg",
        &bar_chart("Verified goodput, incompressible payloads (SIMULATED link)", "payload", "Mbit/s of original file bytes", &random_cats, &random_only),
    );
    let failures = rows.iter().filter(|r| col(r, 5) != "true").count();
    let mut notes = String::new();
    for sc in &scenarios {
        let _ = writeln!(notes, "* `{}` — {}", sc.name, sc.note);
    }
    let _ = write!(
        ctx.report,
        "## 5. Whole transfers (SIMULATED link, including time)\n\n\
         Files are packed, sent through the simulated panel and camera (progressive scan-out, 3 ms pixel response, rolling shutter, \
         unsynchronised clocks with 0.07% drift, hand shake) and reconstructed; a row counts as OK only if every file's SHA-256 verified. \
         Times are *simulated link time* from the moment the first frame appears on the panel (so acquisition is included) to completion; \
         goodput additionally counts the real SHA-256 verification and extraction time on this host. \
         {} transfers were run; {failures} failed.\n\n{notes}\n\
         Payloads: `random` is incompressible and shows what the link itself delivers. `source` is a tree of real source files \
         (this workspace and a shuffled sample of the local cargo registry, one version per crate, files up to 256 KB); \
         it compresses several-fold before transmission, so its goodput in original bytes is correspondingly higher than the link rate.\n\n\
         Four different rates, never to be confused:\n\n\
         * **Raw optical** — data cells x bits per cell x frame rate.\n\
         * **Max transport** — after Reed-Solomon, headers and CRC, if no tile were ever lost.\n\
         * **Decoded transport** — archive bytes actually delivered per second.\n\
         * **Verified goodput** — original file bytes per second, after decompression and SHA-256.\n\n{md}\n\
         ![goodput, random payloads](transfer_goodput_random.svg)\n\n![goodput, all payloads](transfer_goodput.svg)\n\n\
         First repeat shown; all repeats are in `transfer.csv`. \"Sent / K\" is how much the transmitter had shown, as a multiple of the source data, when the receiver finished.\n\n",
        rows.len()
    );
}

// ---------------------------------------------------------------------------
// speed: host CPU cost of each stage (real measurement, this machine)
// ---------------------------------------------------------------------------

fn speed(ctx: &mut Ctx) {
    eprintln!("speed (host CPU)");
    let mut csv = String::from("profile,render_ms_per_frame,render_fps,decode_tracking_ms_4k,decode_acquire_ms_4k,decode_fps_4k,lock_us,register_us,sample_us,decode_us\n");
    let mut md = String::from("| Profile | Render (1080p frame) | Decode, tracking (4K NV12) | Decode, cold acquisition | Stages: lock / register / sample / slice+RS |\n|---|---:|---:|---:|---|\n");
    for p in Profile::ALL {
        let tx = tx_for(p, 4_000_000, 11);
        let l = tx.layout().clone();
        let (w, h) = (l.width as usize, l.height as usize);
        let mut scratch = tx.scratch();
        let mut px = vec![0u8; w * h * 4];
        let n = if ctx.quick { 20 } else { 120 };
        let t0 = Instant::now();
        for f in 0..n {
            tx.render(f, &mut scratch, &mut px, w * 4);
        }
        let render_ms = t0.elapsed().as_secs_f64() * 1e3 / n as f64;
        let mut cam = Camera::new(Optics::nominal_4k(), w, h);
        let shots: Vec<_> = (0..4u32)
            .map(|f| {
                tx.render(f, &mut scratch, &mut px, w * 4);
                cam.capture(&LinearFrame::from_pixels(&px, w, h, w * 4, PixelOrder::Bgra), (0.0, 0.0))
            })
            .collect();
        let mut cold = 0.0;
        for s in &shots {
            let mut d = Demodulator::default();
            let t = Instant::now();
            let r = d.process(&s.view());
            cold += t.elapsed().as_secs_f64() * 1e3 / shots.len() as f64;
            assert!(r.locked);
        }
        let mut d = Demodulator::default();
        d.process(&shots[0].view());
        let reps = if ctx.quick { 8 } else { 60 };
        let mut tm = [0u64; 4];
        let t = Instant::now();
        for i in 0..reps {
            let r = d.process(&shots[i % shots.len()].view());
            tm[0] += r.timing.lock_us as u64;
            tm[1] += r.timing.register_us as u64;
            tm[2] += r.timing.sample_us as u64;
            tm[3] += r.timing.decode_us as u64;
        }
        let track_ms = t.elapsed().as_secs_f64() * 1e3 / reps as f64;
        let avg = |v: u64| v as f64 / reps as f64 / 1e3;
        let _ = writeln!(
            csv,
            "{},{render_ms:.2},{:.0},{track_ms:.2},{cold:.2},{:.0},{:.0},{:.0},{:.0},{:.0}",
            p.name,
            1e3 / render_ms,
            1e3 / track_ms,
            avg(tm[0]) * 1e3,
            avg(tm[1]) * 1e3,
            avg(tm[2]) * 1e3,
            avg(tm[3]) * 1e3
        );
        let _ = writeln!(
            md,
            "| {} | {render_ms:.2} ms ({:.0} fps) | {track_ms:.2} ms ({:.0} fps) | {cold:.1} ms | {:.2} / {:.2} / {:.2} / {:.2} ms |",
            p.name,
            1e3 / render_ms,
            1e3 / track_ms,
            avg(tm[0]),
            avg(tm[1]),
            avg(tm[2]),
            avg(tm[3])
        );
        eprintln!("  {:9} render {render_ms:.2} ms  decode {track_ms:.2} ms (cold {cold:.1} ms)", p.name);
    }
    // packing
    let mut pack_md = String::from("| Payload | Size | Archive | Ratio | Pack + FEC setup |\n|---|---:|---:|---:|---:|\n");
    let size = if ctx.quick { 4_000_000 } else { 50_000_000 };
    for kind in ["random", "source"] {
        let files: Vec<(String, Vec<u8>)> = if kind == "random" { vec![("r.bin".into(), random_bytes(size, 5))] } else { source_tree(&default_roots(), size) };
        let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
        let t0 = Instant::now();
        let tx = TxSession::from_memory(&refs, &TxOptions { session_id: Some(1), ..Default::default() }).expect("session");
        let dt = t0.elapsed().as_secs_f64();
        let i = tx.info();
        let _ = writeln!(csv, "pack-{kind},{:.1},,,,,,,,", dt * 1e3);
        let _ = writeln!(
            pack_md,
            "| {kind} | {:.1} MB | {:.1} MB | {:.2}x | {:.2} s ({:.0} MB/s) |",
            i.file_bytes as f64 / 1e6,
            i.object_len as f64 / 1e6,
            i.file_bytes as f64 / i.object_len as f64,
            dt,
            i.file_bytes as f64 / 1e6 / dt
        );
    }
    ctx.write("speed.csv", &csv);
    let cpu = std::process::Command::new("sysctl").args(["-n", "machdep.cpu.brand_string"]).output().ok().and_then(|o| String::from_utf8(o.stdout).ok()).unwrap_or_default();
    let _ = write!(
        ctx.report,
        "## 6. Processing cost (MEASURED on this host: {}, {} threads)\n\n\
         Real wall-clock measurements of the actual encoder and decoder, on synthetic 3840x2160 NV12 frames. \
         An iPhone has fewer and slower cores than this machine; these figures bound what the phone can do but do not replace profiling on it.\n\n{md}\n{pack_md}\n",
        cpu.trim(),
        rayon::current_num_threads()
    );
}

// ---------------------------------------------------------------------------
// frames: example images for the documentation
// ---------------------------------------------------------------------------

fn frames(ctx: &mut Ctx) {
    eprintln!("frames");
    let tx = tx_for(Profile::BALANCED, 1_000_000, 2);
    let l = tx.layout().clone();
    let (w, h) = (l.width as usize, l.height as usize);
    let mut scratch = tx.scratch();
    let mut px = vec![0u8; w * h * 4];
    tx.render(0, &mut scratch, &mut px, w * 4);
    let mut shown = photon_codec::OwnedImage::new_packed(w as u32, h as u32, photon_codec::PixelFormat::Bgra8);
    shown.data.copy_from_slice(&px);
    write_png(&ctx.out.join("frame_displayed.png"), &shown).expect("png");
    let mut cam = Camera::new(Optics::nominal_4k(), w, h);
    let shot = cam.capture(&LinearFrame::from_pixels(&px, w, h, w * 4, PixelOrder::Bgra), (0.0, 0.0));
    // top-left 960x540 crop of the 4K capture
    let (cw, ch) = (960usize, 540usize);
    let mut crop = photon_codec::OwnedImage::new_nv12(cw as u32, ch as u32, true);
    let (ox, oy) = (150usize, 80usize);
    for y in 0..ch {
        crop.data[y * cw..(y + 1) * cw].copy_from_slice(&shot.data[(y + oy) * shot.stride + ox..(y + oy) * shot.stride + ox + cw]);
    }
    for y in 0..ch / 2 {
        let src = (y + oy / 2) * shot.chroma_stride + ox;
        crop.chroma[y * crop.chroma_stride..y * crop.chroma_stride + cw].copy_from_slice(&shot.chroma[src..src + cw]);
    }
    write_png(&ctx.out.join("frame_captured_crop.png"), &crop).expect("png");
    eprintln!("  wrote frame_displayed.png, frame_captured_crop.png");
    let _ = write!(
        ctx.report,
        "## 7. Example frames\n\n`frame_displayed.png` is one transmitted frame (balanced profile). \
         `frame_captured_crop.png` is the top-left corner of the same frame as the simulated 4K camera sees it.\n\n"
    );
}

// ---------------------------------------------------------------------------
// timing: how panel response and camera frame rate limit the link
// ---------------------------------------------------------------------------

fn timing(ctx: &mut Ctx) {
    eprintln!("timing (simulated link)");
    let payload = if ctx.quick { 1_000_000 } else { 4_000_000 };
    let taus_ms: &[f64] = if ctx.quick { &[1.0, 6.0] } else { &[0.5, 2.0, 4.0, 6.0, 8.0, 12.0] };
    // (label, hold, camera fps, exposure s, readout s)
    let modes = [
        ("30 data fps, 60 fps camera", 2u32, 60.0, 1.0 / 500.0, 0.008),
        ("60 data fps, 120 fps camera", 1, 120.0, 1.0 / 1000.0, 0.004),
        ("60 data fps, 60 fps camera", 1, 60.0, 1.0 / 500.0, 0.008),
        ("30 data fps, 30 fps camera", 2, 30.0, 1.0 / 500.0, 0.008),
    ];
    let tmp = std::env::temp_dir().join(format!("photon-bench-timing-{}", std::process::id()));
    let mut csv = String::from(
        "profile,mode,data_fps,camera_fps,lcd_tau_ms,success,max_transport_mbps,verified_goodput_mbps,transfer_s,tile_success,transmitted_over_k\n",
    );
    let mut md = String::from("| Profile | Timing | Max transport | Verified goodput at panel time constant 0.5 / 2 / 4 / 6 / 8 / 12 ms |\n|---|---|---:|---|\n");
    for profile in [Profile::BALANCED, Profile::FAST] {
        let tx = tx_for(profile, payload, 31);
        let info = tx.info().clone();
        let mut series = Vec::new();
        for (label, hold, cam_fps, exposure_s, readout_s) in modes {
            let mut points = Vec::new();
            let mut cells = Vec::new();
            let mut max_t = 0.0;
            for &tau in taus_ms {
                let t = Timing { hold, camera_fps: cam_fps, exposure_s, readout_s, lcd_tau_s: tau / 1e3, ..Timing::hold2_cam60() };
                let fps = t.data_fps();
                max_t = info.payload_bps(fps);
                let mut cfg = LinkConfig::timed(Optics::nominal_4k(), t);
                // give up after eight passes over the source data
                cfg.max_seconds = info.pass_seconds(fps) * 8.0 + 2.0;
                let dir = tmp.join(format!("{}-{hold}-{cam_fps}-{tau}", profile.name));
                let r = run_transfer(&tx, &cfg, &dir);
                let _ = std::fs::remove_dir_all(&dir);
                let s = &r.status;
                let total = r.stream_seconds.max(1.0 / fps);
                let goodput = if r.success { info.file_bytes as f64 * 8.0 / (total + s.verify_seconds) } else { 0.0 };
                let tile_rate = s.tiles_ok as f64 / (s.tiles_ok + s.tiles_failed).max(1) as f64;
                let sent = r.data_frames_shown as f64 * info.tiles as f64 / info.source_symbols.max(1) as f64;
                let _ = writeln!(
                    csv,
                    "{},{label},{fps},{cam_fps},{tau},{},{},{},{total:.3},{tile_rate:.4},{sent:.3}",
                    profile.name,
                    r.success,
                    mbps(max_t),
                    mbps(goodput)
                );
                eprintln!("  {:9} {label:28} tau {tau:>4} ms ok={} goodput {} Mbit/s tiles {tile_rate:.3} sent/K {sent:.2}", profile.name, r.success, mbps(goodput));
                points.push((tau, goodput / 1e6));
                cells.push(if r.success { mbps(goodput) } else { "fail".to_string() });
            }
            let _ = writeln!(md, "| {} | {label} | {} Mbit/s | {} |", profile.name, mbps(max_t), cells.join(" / "));
            series.push(Series { name: label.to_string(), points });
        }
        let chart = line_chart(
            &format!("Verified goodput vs panel response, {} profile (SIMULATED)", profile.name),
            "panel pixel response time constant (ms)",
            "Mbit/s of original file bytes",
            &series,
            None,
        );
        ctx.write(&format!("timing_{}.svg", profile.name), &chart);
    }
    let _ = std::fs::remove_dir_all(&tmp);
    ctx.write("timing.csv", &csv);
    let _ = write!(
        ctx.report,
        "## 8. Display response and camera frame rate (SIMULATED link)\n\n\
         A {:.0} MB random file is sent while the simulated panel's pixel response time constant and the camera frame rate are varied; \
         everything else is the nominal channel. \"fail\" means the transfer did not complete within eight passes over the data. \
         This is the experiment that decides whether 60 data frames per second is usable on a given panel, and what happens if the phone \
         does not offer a 120 fps 4K mode. In quick mode only two time constants are run.\n\n{md}\n\
         ![timing balanced](timing_balanced.svg)\n\n![timing fast](timing_fast.svg)\n\n",
        payload as f64 / 1e6
    );
}

// ---------------------------------------------------------------------------
// experiment: one modulation family at a time (used by experiments/*/run.sh)
// ---------------------------------------------------------------------------

fn experiment(ctx: &mut Ctx, family: &str) {
    eprintln!("experiment {family} (simulated static channel)");
    let (mods, cells, title): (Vec<Modulation>, Vec<u8>, &str) = match family {
        "binary" => (vec![Modulation::Binary], vec![1, 2, 3, 4], "Binary (black/white) cells"),
        "grayscale" => (vec![Modulation::Gray4, Modulation::Gray8, Modulation::Gray16], vec![2, 3, 4], "Grey-level cells"),
        "multilevel" => (vec![Modulation::Rgb8, Modulation::Rgb64], vec![2, 3, 4], "Colour cells: 8 and 64 colours"),
        "visual-mimo" => (vec![Modulation::Rgb8], vec![1, 2, 3, 4, 5, 6], "Spatial multiplexing: how many parallel cells the camera can separate"),
        other => {
            eprintln!("unknown family {other}; use binary, grayscale, multilevel or visual-mimo");
            std::process::exit(2);
        }
    };
    let blurs: &[f32] = if ctx.quick { &[1.0] } else { &[0.5, 1.0, 1.5, 2.0] };
    let frames = if ctx.quick { 1 } else { 2 };
    let mut csv = String::from(
        "modulation,cell_px,cam_px_per_cell,blur_sigma_cam_px,raw_bits_per_frame,payload_bytes_per_frame,tile_success,pre_fec_ber,raw_mbps_30,expected_transport_mbps_30\n",
    );
    let mut md = String::from("| Modulation | Cell | Camera px per cell | Blur sigma | Raw @30 fps | Tile success | Pre-FEC BER | Expected transport @30 fps |\n|---|---:|---:|---:|---:|---:|---:|---:|\n");
    let mut series: Vec<Series> = Vec::new();
    for m in &mods {
        for &blur in blurs {
            let mut points = Vec::new();
            for &cell in &cells {
                let profile = Profile::custom(6, cell, *m, 32);
                let Ok(tx) = TxSession::from_memory(&[("p.bin", &random_bytes(1_000_000, 3))], &TxOptions { profile, session_id: Some(21), ..Default::default() }) else {
                    eprintln!("  {} cell {cell}: layout not possible", m.name());
                    continue;
                };
                let o = Optics { blur_sigma: blur, ..Optics::nominal_4k() };
                let r = probe(&tx, &o, DemodConfig::default(), frames);
                let info = tx.info();
                let expected = info.payload_bps(30.0) * r.tile_rate();
                let _ = writeln!(
                    csv,
                    "{},{cell},{:.2},{blur},{},{},{:.4},{:.3e},{},{}",
                    m.name(),
                    r.scale * cell as f64,
                    info.raw_bits_per_frame,
                    info.payload_bytes_per_frame,
                    r.tile_rate(),
                    r.ber(),
                    mbps(info.raw_bps(30.0)),
                    mbps(expected)
                );
                let _ = writeln!(
                    md,
                    "| {} | {cell} px | {:.1} | {blur} | {} Mbit/s | {:.3} | {:.2e} | {} Mbit/s |",
                    m.name(),
                    r.scale * cell as f64,
                    mbps(info.raw_bps(30.0)),
                    r.tile_rate(),
                    r.ber(),
                    mbps(expected)
                );
                eprintln!("  {:7} cell {cell} blur {blur}: tiles {:.3} ber {:.2e} expected {} Mbit/s", m.name(), r.tile_rate(), r.ber(), mbps(expected));
                points.push((cell as f64, expected / 1e6));
            }
            series.push(Series { name: format!("{}, blur {blur}", m.name()), points });
        }
    }
    ctx.write("results.csv", &csv);
    ctx.write(
        "expected_transport.svg",
        &line_chart(&format!("{title}: expected transport at 30 frames/s (SIMULATED)"), "cell size (display pixels)", "Mbit/s", &series, None),
    );
    let report = format!(
        "# Results: {title}\n\n\
         **Simulated.** Produced by `photon-bench experiment --family {family}{}`. Static frames through the simulated 4K camera \
         (region at 90% of the frame width, about 1.8 camera pixels per display pixel, nominal noise, crosstalk and vignetting), \
         Reed-Solomon parity 32, {frames} frame(s) per point. \"Expected transport\" is the layout's payload rate at 30 frames per second \
         multiplied by the measured tile success rate; it is not a transfer measurement.\n\n{md}\n![expected transport](expected_transport.svg)\n",
        if ctx.quick { " --quick" } else { "" }
    );
    ctx.write("RESULTS.md", &report);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("help");
    let quick = args.iter().any(|a| a == "--quick");
    let out = args.iter().position(|a| a == "--out").and_then(|i| args.get(i + 1)).map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks/results"));
    std::fs::create_dir_all(&out).expect("output directory");
    let only = args.iter().position(|a| a == "--only").and_then(|i| args.get(i + 1)).cloned();
    let mut ctx = Ctx { out, quick, report: String::new(), only };
    if cmd == "experiment" {
        let family = args.iter().position(|a| a == "--family").and_then(|i| args.get(i + 1)).cloned().unwrap_or_default();
        experiment(&mut ctx, &family);
        return;
    }
    let all: [(&str, fn(&mut Ctx)); 8] = [
        ("capacity", capacity),
        ("sweep", sweep),
        ("distance", distance),
        ("fec", fec),
        ("transfer", transfer),
        ("speed", speed),
        ("frames", frames),
        ("timing", timing),
    ];
    let selected: Vec<_> = if cmd == "all" { all.to_vec() } else { all.iter().filter(|(n, _)| *n == cmd).copied().collect() };
    if selected.is_empty() {
        eprintln!("usage: photon-bench all|capacity|sweep|distance|fec|transfer|speed|frames|timing [--quick] [--out DIR]");
        std::process::exit(2);
    }
    // Each benchmark writes its report section to its own file; REPORT.md is
    // assembled from whatever sections exist, so one benchmark can be rerun
    // without repeating the others.
    let sections = ctx.out.join("sections");
    std::fs::create_dir_all(&sections).expect("sections directory");
    for (name, f) in &selected {
        let t0 = Instant::now();
        ctx.report.clear();
        f(&mut ctx);
        let mode = if quick { " --quick" } else { "" };
        let body = format!("{}_Produced by `photon-bench {name}{mode}` in {:.0} s._\n\n", ctx.report, t0.elapsed().as_secs_f64());
        std::fs::write(sections.join(format!("{name}.md")), body).expect("section");
    }
    let mut report = String::from(
        "# PhotonBridge benchmark report\n\n\
         > **Read this first.** Sections 2, 3 and 5 come from a *simulated* display-to-camera channel (`crates/photon-benchmark/src/sim.rs`). \
         No real monitor or iPhone was involved. They show how the implemented encoder and decoder behave under stated, adjustable impairments; \
         they are not predictions of what real hardware will achieve. Section 4 is a symbol-level simulation; section 6 is measured on the host CPU. \
         Real-hardware results belong in `benchmarks/hardware/`, which stays empty until someone runs the apps on real devices.\n\n",
    );
    for (name, _) in &all {
        if let Ok(body) = std::fs::read_to_string(sections.join(format!("{name}.md"))) {
            report.push_str(&body);
        }
    }
    ctx.write("REPORT.md", &report);
}
