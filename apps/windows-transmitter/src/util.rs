//! Small formatting and hashing helpers.

/// FNV-1a, 64 bit. Used only as a cheap, dependency-free fingerprint of
/// rendered frames (`--selftest`), never for integrity of transferred data.
pub fn fnv1a64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// `1536` -> `"1.50 KiB"`.
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64 / 1024.0;
    let mut unit = 0;
    while v >= 1024.0 && unit + 1 < UNITS.len() {
        v /= 1024.0;
        unit += 1;
    }
    let digits = if v >= 100.0 { 0 } else if v >= 10.0 { 1 } else { 2 };
    format!("{v:.digits$} {}", UNITS[unit])
}

/// Bit rate with the equivalent byte rate, e.g. `"2.41 Mbit/s (301 kB/s)"`.
pub fn bitrate(bps: f64) -> String {
    let bits = if bps >= 1e6 { format!("{:.2} Mbit/s", bps / 1e6) } else { format!("{:.0} kbit/s", bps / 1e3) };
    let byte_rate = bps / 8.0;
    let bytes = if byte_rate >= 1e6 { format!("{:.2} MB/s", byte_rate / 1e6) } else { format!("{:.0} kB/s", byte_rate / 1e3) };
    format!("{bits} ({bytes})")
}

/// `75.2` -> `"1 min 15 s"`.
pub fn duration(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "n/a".into();
    }
    if secs < 10.0 {
        return format!("{secs:.1} s");
    }
    let s = secs.round() as u64;
    if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        format!("{} min {:02} s", s / 60, s % 60)
    } else {
        format!("{} h {:02} min", s / 3600, (s % 3600) / 60)
    }
}

/// Refresh rate in millihertz -> `"60 Hz"` / `"59.94 Hz"`.
pub fn hz(millihertz: u32) -> String {
    if millihertz.is_multiple_of(1000) {
        format!("{} Hz", millihertz / 1000)
    } else {
        format!("{:.2} Hz", millihertz as f64 / 1000.0)
    }
}

/// `1234567` -> `"1,234,567"`.
pub fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv_matches_reference_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn human_formats() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(1536), "1.50 KiB");
        assert_eq!(bytes(48 * 1024 * 1024), "48.0 MiB");
        assert_eq!(duration(4.3), "4.3 s");
        assert_eq!(duration(75.2), "1 min 15 s");
        assert_eq!(duration(3725.0), "1 h 02 min");
        assert_eq!(hz(60_000), "60 Hz");
        assert_eq!(hz(59_940), "59.94 Hz");
        assert_eq!(count(1_234_567), "1,234,567");
        assert_eq!(count(999), "999");
        assert_eq!(bitrate(2_410_000.0), "2.41 Mbit/s (301 kB/s)");
    }
}
