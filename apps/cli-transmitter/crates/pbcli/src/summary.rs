//! Human-readable description of a prepared transmission (`pbcli info`, and
//! printed before `send`).

use pb_frame::Info;

pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 4] = ["kB", "MB", "GB", "TB"];
    if n < 1000 {
        return format!("{n} bytes");
    }
    let mut value = n as f64 / 1000.0;
    let mut unit = 0;
    while value >= 1000.0 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.2} {} ({n} bytes)", UNITS[unit])
}

pub fn human_seconds(s: f64) -> String {
    if !s.is_finite() {
        return "-".into();
    }
    if s < 90.0 {
        format!("{s:.1} s")
    } else if s < 5400.0 {
        format!("{:.0} min {:02.0} s", (s / 60.0).floor(), s % 60.0)
    } else {
        format!("{:.0} h {:02.0} min", (s / 3600.0).floor(), (s % 3600.0) / 60.0)
    }
}

/// Characters the terminal must offer for a `modules_x` x `modules_y` frame.
pub fn required_terminal(modules_x: usize, modules_y: usize) -> (usize, usize) {
    (modules_x, (modules_y + 1) / 2)
}

/// Payload bits per second at `fps`, before any frame loss.
pub fn net_bits_per_second(info: &Info, fps: f64) -> f64 {
    info.payload_bytes_per_frame as f64 * 8.0 * fps
}

/// Seconds to show every source symbol once.
pub fn one_pass_seconds(info: &Info, fps: f64) -> f64 {
    info.source_frames as f64 / fps
}

pub fn format(info: &Info, fps: f64) -> String {
    let mut s = String::new();
    let mut line = |label: &str, value: String| {
        s.push_str(&format!("  {label:<18}{value}\n"));
    };
    let (cols, rows) = required_terminal(info.modules_x, info.modules_y);
    if info.test_pattern {
        line("content", "channel-measurement test pattern (no file)".into());
    } else {
        line("files", format!("{}, {} in total", info.file_count, human_bytes(info.total_bytes)));
        line("container", human_bytes(info.container_bytes));
        line("SHA-256", info.container_sha256.clone());
    }
    line("session id", format!("{:08x}", info.session_id));
    line(
        "frame",
        format!(
            "{} x {} modules, {} bit{} per cell, Reed-Solomon parity {}",
            info.modules_x,
            info.modules_y,
            info.bits_per_cell,
            if info.bits_per_cell == 1 { "" } else { "s" },
            info.rs_parity
        ),
    );
    line("symbols", format!("{} source symbols of {} bytes, {} per frame", info.source_symbols, info.symbol_size, info.tiles_per_frame));
    line("payload", format!("{} bytes per frame", info.payload_bytes_per_frame));
    line("frames", format!("{} for one pass over the source", info.source_frames));
    let bps = net_bits_per_second(info, fps);
    line(&format!("rate at {fps} fps"), format!("{:.1} kbit/s net = {:.2} kB/s = {:.2} MB/min", bps / 1000.0, bps / 8000.0, bps / 8.0 * 60.0 / 1e6));
    if !info.test_pattern {
        let pass = one_pass_seconds(info, fps);
        line("time", format!("{} for one pass; about {} if the camera loses 25 % of the frames", human_seconds(pass), human_seconds(pass / 0.75)));
    }
    line("terminal", format!("at least {cols} columns x {rows} rows"));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> Info {
        Info {
            session_id: 0xBEEF,
            test_pattern: false,
            file_count: 2,
            total_bytes: 1_000_000,
            container_bytes: 1_000_500,
            container_sha256: "ab".repeat(32),
            symbol_size: 100,
            tiles_per_frame: 20,
            source_symbols: 10_005,
            source_frames: 501,
            payload_bytes_per_frame: 2000,
            modules_x: 320,
            modules_y: 180,
            bits_per_cell: 1,
            rs_parity: 32,
        }
    }

    #[test]
    fn rates_and_times() {
        let i = info();
        assert_eq!(net_bits_per_second(&i, 10.0), 160_000.0);
        assert_eq!(one_pass_seconds(&i, 10.0), 50.1);
        assert_eq!(required_terminal(320, 180), (320, 90));
        assert_eq!(required_terminal(3, 5), (3, 3));
    }

    #[test]
    fn text_contains_the_facts() {
        let text = format(&info(), 10.0);
        for needle in [
            "2, 1.00 MB (1000000 bytes) in total",
            "0000beef",
            "320 x 180 modules, 1 bit per cell, Reed-Solomon parity 32",
            "10005 source symbols of 100 bytes, 20 per frame",
            "2000 bytes per frame",
            "160.0 kbit/s net = 20.00 kB/s = 1.20 MB/min",
            "50.1 s for one pass; about 66.8 s",
            "at least 320 columns x 90 rows",
        ] {
            assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
        }
    }

    #[test]
    fn human_units() {
        assert_eq!(human_bytes(999), "999 bytes");
        assert_eq!(human_bytes(1_500_000), "1.50 MB (1500000 bytes)");
        assert_eq!(human_seconds(12.34), "12.3 s");
        assert_eq!(human_seconds(125.0), "2 min 05 s");
        assert_eq!(human_seconds(7200.0), "2 h 00 min");
    }
}
