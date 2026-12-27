//! Replay a PhotonBridge diagnostic capture (`.pbcap`) on the desktop.
//!
//! The iOS receiver writes the camera frames exactly as the decoder saw them
//! (plane bytes with their padding) plus what it measured on the phone. This
//! tool runs the same demodulator over every frame and prints its full
//! result next to the on-device one, so a field failure becomes a desktop
//! test case.
//!
//! ```text
//! pbcap_replay <capture.pbcap> [--no-png] [--no-eq] [--full-header]
//! pbcap_replay --make-sample <out.pbcap>
//! ```
//!
//! Container:
//!
//! ```text
//! PBCAP1\n
//! {header JSON}\n
//! {frame JSON}\n<plane 0 bytes><plane 1 bytes>...
//! {frame JSON}\n<plane 0 bytes><plane 1 bytes>...
//! ```
//!
//! Each plane is `planes[k].bytes` long (`stride * rows`, padding included).

use photon_benchmark::sim::{Camera, LinearFrame, Optics};
use photon_codec::{ImageFrame, PixelOrder, Profile};
use photon_decoder::{DemodConfig, Demodulator, FrameResult};
use photon_renderer::{TxOptions, TxSession};
use std::io::Write;
use std::path::{Path, PathBuf};

const FOURCC_420F: u32 = 0x3432_3066; // '420f'
const FOURCC_420V: u32 = 0x3432_3076; // '420v'

// ---------------------------------------------------------------------------
// Minimal, tolerant JSON reader (the workspace has no serde).
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Value>),
    Obj(Vec<(String, Value)>),
}

impl Value {
    /// Member of an object (top level only; nested objects are not searched).
    fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(members) => members.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Num(n) => Some(*n),
            Value::Bool(b) => Some(*b as u8 as f64),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            Value::Num(n) => Some(*n != 0.0),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    fn as_arr(&self) -> &[Value] {
        match self {
            Value::Arr(a) => a,
            _ => &[],
        }
    }

    fn f(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(Value::as_f64)
    }

    fn u(&self, key: &str) -> Option<u64> {
        self.f(key).filter(|n| n.is_finite() && *n >= 0.0).map(|n| n as u64)
    }

    fn b(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(Value::as_bool)
    }

    fn s(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Value::as_str)
    }

    /// Compact rendering for the header summary.
    fn brief(&self, limit: usize) -> String {
        let mut out = String::new();
        self.write_compact(&mut out);
        if out.chars().count() > limit {
            let cut: String = out.chars().take(limit).collect();
            format!("{cut}…")
        } else {
            out
        }
    }

    fn write_compact(&self, out: &mut String) {
        match self {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Num(n) => out.push_str(&fmt_num(*n)),
            Value::Str(s) => out.push_str(s),
            Value::Arr(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    v.write_compact(out);
                }
                out.push(']');
            }
            Value::Obj(m) => {
                out.push('{');
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(k);
                    out.push_str(": ");
                    v.write_compact(out);
                }
                out.push('}');
            }
        }
    }
}

fn fmt_num(n: f64) -> String {
    if n.is_finite() && n == n.trunc() && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

struct Parser<'a> {
    s: &'a [u8],
    p: usize,
}

impl<'a> Parser<'a> {
    fn parse(text: &'a [u8]) -> Result<Value, String> {
        let mut p = Parser { s: text, p: 0 };
        let v = p.value(0)?;
        p.ws();
        if p.p != p.s.len() {
            return Err(format!("trailing data at byte {}", p.p));
        }
        Ok(v)
    }

    fn ws(&mut self) {
        while self.p < self.s.len() && matches!(self.s[self.p], b' ' | b'\t' | b'\r' | b'\n') {
            self.p += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.p).copied()
    }

    fn eat(&mut self, lit: &[u8]) -> bool {
        if self.s[self.p..].starts_with(lit) {
            self.p += lit.len();
            true
        } else {
            false
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > 64 {
            return Err("JSON nested too deeply".into());
        }
        self.ws();
        match self.peek() {
            None => Err("unexpected end of JSON".into()),
            Some(b'{') => {
                self.p += 1;
                let mut members = Vec::new();
                self.ws();
                if self.peek() == Some(b'}') {
                    self.p += 1;
                    return Ok(Value::Obj(members));
                }
                loop {
                    self.ws();
                    if self.peek() != Some(b'"') {
                        return Err(format!("expected a member name at byte {}", self.p));
                    }
                    let key = self.string()?;
                    self.ws();
                    if self.peek() != Some(b':') {
                        return Err(format!("expected ':' at byte {}", self.p));
                    }
                    self.p += 1;
                    let v = self.value(depth + 1)?;
                    members.push((key, v));
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.p += 1,
                        Some(b'}') => {
                            self.p += 1;
                            return Ok(Value::Obj(members));
                        }
                        _ => return Err(format!("expected ',' or '}}' at byte {}", self.p)),
                    }
                }
            }
            Some(b'[') => {
                self.p += 1;
                let mut items = Vec::new();
                self.ws();
                if self.peek() == Some(b']') {
                    self.p += 1;
                    return Ok(Value::Arr(items));
                }
                loop {
                    items.push(self.value(depth + 1)?);
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.p += 1,
                        Some(b']') => {
                            self.p += 1;
                            return Ok(Value::Arr(items));
                        }
                        _ => return Err(format!("expected ',' or ']' at byte {}", self.p)),
                    }
                }
            }
            Some(b'"') => Ok(Value::Str(self.string()?)),
            Some(b't') if self.eat(b"true") => Ok(Value::Bool(true)),
            Some(b'f') if self.eat(b"false") => Ok(Value::Bool(false)),
            Some(b'n') if self.eat(b"null") => Ok(Value::Null),
            // not JSON, but harmless to accept from a hand-rolled writer
            Some(b'N') if self.eat(b"NaN") => Ok(Value::Num(f64::NAN)),
            Some(_) => {
                let start = self.p;
                while self.p < self.s.len() && matches!(self.s[self.p], b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E') {
                    self.p += 1;
                }
                let text = std::str::from_utf8(&self.s[start..self.p]).unwrap_or("");
                text.parse::<f64>().map(Value::Num).map_err(|_| format!("unexpected character at byte {start}"))
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let h = self.s.get(self.p..self.p + 4).ok_or("truncated \\u escape")?;
        let text = std::str::from_utf8(h).map_err(|_| "bad \\u escape")?;
        let v = u32::from_str_radix(text, 16).map_err(|_| "bad \\u escape")?;
        self.p += 4;
        Ok(v)
    }

    fn string(&mut self) -> Result<String, String> {
        self.p += 1; // opening quote
        let mut out: Vec<u8> = Vec::new();
        loop {
            let c = *self.s.get(self.p).ok_or("unterminated string")?;
            self.p += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    let e = *self.s.get(self.p).ok_or("unterminated escape")?;
                    self.p += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'u' => {
                            let mut cp = self.hex4()?;
                            if (0xD800..0xDC00).contains(&cp) && self.s[self.p..].starts_with(b"\\u") {
                                self.p += 2;
                                let lo = self.hex4()?;
                                if (0xDC00..0xE000).contains(&lo) {
                                    cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00);
                                }
                            }
                            let ch = char::from_u32(cp).unwrap_or('\u{fffd}');
                            out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
                        }
                        other => out.push(other), // \" \\ \/
                    }
                }
                other => out.push(other),
            }
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }
}

// ---------------------------------------------------------------------------
// Container reading
// ---------------------------------------------------------------------------

/// The next `\n`-terminated line starting at `*pos`, or `None` at the end.
fn read_line<'a>(data: &'a [u8], pos: &mut usize) -> Option<&'a [u8]> {
    if *pos >= data.len() {
        return None;
    }
    let rest = &data[*pos..];
    match rest.iter().position(|&b| b == b'\n') {
        Some(n) => {
            *pos += n + 1;
            Some(&rest[..n])
        }
        None => {
            *pos = data.len();
            Some(rest)
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Plane {
    stride: usize,
    rows: usize,
    bytes: usize,
}

fn fourcc_text(code: u32) -> String {
    let b = code.to_be_bytes();
    if b.iter().all(|c| (0x20..0x7f).contains(c)) {
        String::from_utf8_lossy(&b).into_owned()
    } else {
        format!("0x{code:08x}")
    }
}

fn state_name(state: u64) -> &'static str {
    match state {
        0 => "searching",
        1 => "receiving",
        2 => "complete",
        3 => "failed",
        _ => "?",
    }
}

fn shutter_text(seconds: f64) -> String {
    if seconds > 0.0 && seconds < 1.0 {
        format!("1/{:.0} s", 1.0 / seconds)
    } else {
        format!("{seconds:.3} s")
    }
}

/// 8-bit greyscale PNG of a plane, box-averaged 2x in both directions.
/// `sample_bytes == 2` reads the high byte of little-endian 16-bit samples
/// (10-bit bi-planar formats keep their data in the top bits).
fn write_luma_png(path: &Path, plane: &[u8], stride: usize, w: usize, h: usize, sample_bytes: usize) -> Result<(u32, u32), String> {
    if w == 0 || h == 0 || stride < w * sample_bytes || plane.len() < stride * (h - 1) + w * sample_bytes {
        return Err("plane 0 is smaller than width x height".into());
    }
    let at = |x: usize, y: usize| plane[y * stride + x * sample_bytes + (sample_bytes - 1)] as u32;
    let (ow, oh, step) = if w >= 2 && h >= 2 { (w / 2, h / 2, 2) } else { (w, h, 1) };
    let mut out = vec![0u8; ow * oh];
    for oy in 0..oh {
        for ox in 0..ow {
            let (x, y) = (ox * step, oy * step);
            out[oy * ow + ox] = if step == 2 { ((at(x, y) + at(x + 1, y) + at(x, y + 1) + at(x + 1, y + 1) + 2) / 4) as u8 } else { at(x, y) as u8 };
        }
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?);
    let mut enc = png::Encoder::new(file, ow as u32, oh as u32);
    enc.set_color(png::ColorType::Grayscale);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&out).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok((ow as u32, oh as u32))
}

fn print_desktop(r: &FrameResult) {
    println!(
        "  desktop : locked {}{}  tiles {}/{}  packets {}  fiducials {}/{}",
        r.locked,
        if r.tracked { " (tracked)" } else { "" },
        r.tiles_ok,
        r.tiles_total,
        r.packets.len(),
        r.fiducials_ok,
        r.fiducials_total
    );
    match r.descriptor {
        Some(d) => {
            println!(
                "            descriptor: {:?}, cell {} px, module {} px, tiles {}x{}, RS parity {}, fiducial spacing {}, pilots/tile {}",
                d.modulation, d.cell_px, d.module_px, d.tiles_x, d.tiles_y, d.rs_parity, d.fid_spacing, d.pilots_per_tile
            );
            if r.locked {
                println!(
                    "            scale {:.3} camera px per display px  ->  {:.2} camera px per cell, {:.2} per module",
                    r.scale,
                    r.scale * d.cell_px as f32,
                    r.scale * d.module_px as f32
                );
            }
        }
        None => println!("            descriptor: none"),
    }
    if r.locked {
        let c = r.corners;
        println!(
            "            corners TL ({:.1}, {:.1})  TR ({:.1}, {:.1})  BR ({:.1}, {:.1})  BL ({:.1}, {:.1})",
            c[0][0], c[0][1], c[1][0], c[1][1], c[2][0], c[2][1], c[3][0], c[3][1]
        );
    }
    let ber = if r.coded_bytes > 0 { format!("{:.4} %", r.corrected_bytes as f64 * 100.0 / r.coded_bytes as f64) } else { "-".into() };
    println!(
        "            equaliser beta [{:.3}, {:.3}, {:.3}]  corrected {} of {} coded bytes ({ber})",
        r.eq_beta[0], r.eq_beta[1], r.eq_beta[2], r.corrected_bytes, r.coded_bytes
    );
    let t = r.timing;
    println!(
        "            timing: lock {:.2} ms, register {:.2} ms, sample {:.2} ms, decode {:.2} ms (total {:.2} ms on this machine)",
        t.lock_us as f64 / 1e3,
        t.register_us as f64 / 1e3,
        t.sample_us as f64 / 1e3,
        t.decode_us as f64 / 1e3,
        (t.lock_us as f64 + t.register_us as f64 + t.sample_us as f64 + t.decode_us as f64) / 1e3
    );
}

fn replay(path: &Path, write_png: bool, equalize: bool, full_header: bool) -> Result<(), String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut pos = 0usize;
    let magic = read_line(&data, &mut pos).unwrap_or(&[]);
    if magic != b"PBCAP1" {
        return Err(format!("{}: not a PBCAP1 capture (first line {:?})", path.display(), String::from_utf8_lossy(&magic[..magic.len().min(16)])));
    }
    println!("capture {} ({:.1} MB)", path.display(), data.len() as f64 / 1e6);

    let header_line = read_line(&data, &mut pos).ok_or("capture has no header line")?;
    match Parser::parse(header_line) {
        Ok(Value::Obj(members)) => {
            println!("header:");
            for (k, v) in &members {
                match v {
                    Value::Arr(a) if a.len() > 4 && !full_header => println!("  {k}: [{} items; --full-header prints them]", a.len()),
                    Value::Arr(a) if full_header && a.len() > 4 => {
                        println!("  {k}:");
                        for item in a {
                            println!("    {}", item.brief(400));
                        }
                    }
                    _ => println!("  {k}: {}", v.brief(if full_header { 4000 } else { 240 })),
                }
            }
        }
        Ok(other) => println!("header: {}", other.brief(240)),
        Err(e) => println!("header: unreadable ({e}); continuing"),
    }

    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "capture".into());
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut demod = Demodulator::new(DemodConfig { equalize, ..Default::default() });
    println!("desktop demodulator: equaliser {}", if equalize { "on" } else { "off (--no-eq)" });

    let (mut frames, mut locked, mut with_tiles, mut mismatches, mut undecodable) = (0u32, 0u32, 0u32, 0u32, 0u32);
    while let Some(line) = read_line(&data, &mut pos) {
        if line.iter().all(|b| b.is_ascii_whitespace()) {
            continue;
        }
        let meta = match Parser::parse(line) {
            Ok(v) => v,
            Err(e) => {
                println!("\nframe {frames}: unreadable frame JSON at byte {} ({e}); stopping", pos - line.len());
                break;
            }
        };
        let index = meta.u("i").unwrap_or(frames as u64);
        let (Some(w), Some(h), Some(fourcc)) = (meta.u("w"), meta.u("h"), meta.u("fourcc")) else {
            println!("\nframe {index}: frame JSON lacks w / h / fourcc; stopping");
            break;
        };
        let (w, h, fourcc) = (w as usize, h as usize, fourcc as u32);
        let planes: Vec<Plane> = meta
            .get("planes")
            .map(Value::as_arr)
            .unwrap_or(&[])
            .iter()
            .map(|p| {
                let stride = p.u("stride").unwrap_or(0) as usize;
                let rows = p.u("rows").unwrap_or(0) as usize;
                Plane { stride, rows, bytes: p.u("bytes").map(|b| b as usize).unwrap_or(stride * rows) }
            })
            .collect();
        let total: usize = planes.iter().map(|p| p.bytes).sum();
        if data.len() - pos < total {
            println!("\nframe {index}: truncated ({} of {total} plane bytes present); stopping", data.len() - pos);
            break;
        }
        let mut slices: Vec<&[u8]> = Vec::with_capacity(planes.len());
        for p in &planes {
            slices.push(&data[pos..pos + p.bytes]);
            pos += p.bytes;
        }
        frames += 1;

        let full_range = meta.b("fullRange").unwrap_or(fourcc == FOURCC_420F);
        let plane_text: Vec<String> = planes.iter().map(|p| format!("stride {} x {} rows", p.stride, p.rows)).collect();
        println!(
            "\nframe {index}  t {:.4} s  {w}x{h} {}{}  planes [{}]",
            meta.f("t").unwrap_or(f64::NAN),
            fourcc_text(fourcc),
            if full_range { " full range" } else { " video range" },
            plane_text.join(", ")
        );

        // camera state recorded with the frame
        let mut cam: Vec<String> = Vec::new();
        if let Some(e) = meta.f("exposure_s") {
            cam.push(format!("shutter {}", shutter_text(e)));
        }
        if let Some(iso) = meta.f("iso") {
            cam.push(format!("ISO {iso:.0}"));
        }
        if let Some(lens) = meta.f("lens") {
            cam.push(format!("lens {lens:.3}"));
        }
        if let Some(wb) = meta.get("wb") {
            cam.push(format!("wb {}", wb.brief(60)));
        }
        if let Some(adj) = meta.get("adjusting") {
            cam.push(format!("adjusting {}", adj.brief(80)));
        }
        if let Some(m) = meta.s("ycbcrMatrix") {
            cam.push(format!("matrix {m}"));
        }
        if !cam.is_empty() {
            println!("  camera  : {}", cam.join("  "));
        }
        if let Some(exif) = meta.get("exif") {
            println!("  exif    : {}", exif.brief(300));
        }

        // what the phone's decoder reported
        let rc = meta.f("rc").map(|v| v as i64);
        let device = meta.get("result").filter(|r| matches!(r, Value::Obj(_)));
        let mut dev = vec![match rc {
            Some(rc) => format!("rc {rc}"),
            None => "rc ?".into(),
        }];
        if let Some(ms) = meta.f("decode_ms") {
            dev.push(format!("decode {ms:.2} ms"));
        }
        if let Some(r) = device {
            dev.push(format!("locked {}", r.b("locked").map(|b| b.to_string()).unwrap_or_else(|| "?".into())));
            dev.push(format!("tiles {}/{}", r.u("tiles_ok").unwrap_or(0), r.u("tiles_total").unwrap_or(0)));
            if let Some(n) = r.u("new_symbols") {
                dev.push(format!("new symbols {n}"));
            }
            if let Some(p) = r.f("progress") {
                dev.push(format!("progress {:.1} %", p * 100.0));
            }
            if let Some(s) = r.u("state") {
                dev.push(format!("state {s} ({})", state_name(s)));
            }
        } else {
            dev.push("no result".into());
        }
        if let Some(e) = meta.s("error").filter(|e| !e.is_empty()) {
            dev.push(format!("error \"{e}\""));
        }
        println!("  device  : {}", dev.join("  "));
        if let Some(r) = device.filter(|r| r.b("locked") == Some(true)) {
            let c: Vec<f64> = r.get("corners").map(Value::as_arr).unwrap_or(&[]).iter().filter_map(Value::as_f64).collect();
            if c.len() == 8 {
                println!(
                    "            corners TL ({:.1}, {:.1})  TR ({:.1}, {:.1})  BR ({:.1}, {:.1})  BL ({:.1}, {:.1})",
                    c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]
                );
            }
        }

        // the same frame through the desktop demodulator
        let nv12 = (fourcc == FOURCC_420F || fourcc == FOURCC_420V) && planes.len() >= 2;
        if nv12 {
            match ImageFrame::nv12(w as u32, h as u32, full_range, slices[0], planes[0].stride, slices[1], planes[1].stride) {
                Some(img) => {
                    let r = demod.process(&img);
                    print_desktop(&r);
                    locked += r.locked as u32;
                    with_tiles += (r.tiles_ok > 0) as u32;
                    let mut diff: Vec<String> = Vec::new();
                    if let Some(d) = device {
                        if let Some(dl) = d.b("locked") {
                            if dl != r.locked {
                                diff.push(format!("locked: device {dl}, desktop {}", r.locked));
                            }
                        }
                        let (dok, dtotal) = (d.u("tiles_ok").unwrap_or(0) as usize, d.u("tiles_total").unwrap_or(0) as usize);
                        if dok != r.tiles_ok || dtotal != r.tiles_total {
                            diff.push(format!("tiles: device {dok}/{dtotal}, desktop {}/{}", r.tiles_ok, r.tiles_total));
                        }
                    } else if rc.is_some_and(|rc| rc != 0) && r.locked {
                        diff.push(format!("device rejected the frame (rc {}), desktop locks on it", rc.unwrap_or(0)));
                    }
                    if !diff.is_empty() {
                        mismatches += 1;
                        println!("  MISMATCH: {}", diff.join("; "));
                    }
                }
                None => {
                    undecodable += 1;
                    println!("  desktop : the plane sizes do not describe a valid {w}x{h} bi-planar 4:2:0 image; not decoded");
                }
            }
        } else {
            undecodable += 1;
            println!(
                "  desktop : cannot decode pixel format {} with {} plane(s); the decoder takes 8-bit bi-planar 420f / 420v only",
                fourcc_text(fourcc),
                planes.len()
            );
        }

        if write_png {
            if let (Some(p0), Some(bytes)) = (planes.first(), slices.first()) {
                // 10-bit bi-planar formats store 16-bit samples
                let sample_bytes = if !nv12 && p0.stride >= w * 2 { 2 } else { 1 };
                let out: PathBuf = dir.join(format!("{stem}-frame{index}.png"));
                match write_luma_png(&out, bytes, p0.stride, w, h.min(p0.rows.max(1)), sample_bytes) {
                    Ok((ow, oh)) => println!("  png     : {} ({ow}x{oh}, luma, 2x box average)", out.display()),
                    Err(e) => println!("  png     : not written ({e})"),
                }
            }
        }
    }

    println!(
        "\nsummary: {frames} frames, {locked} locked, {with_tiles} with decoded tiles, {mismatches} differing from the device, {undecodable} not decodable"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Synthetic sample
// ---------------------------------------------------------------------------

fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '/' => out.push_str("\\/"), // as Foundation's JSONSerialization does
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Copy `rows` rows of `width` bytes into a plane with a larger stride; the
/// padding is filled with a value no decoder should ever look at.
fn pad_plane(src: &[u8], src_stride: usize, width: usize, rows: usize, stride: usize) -> Vec<u8> {
    let mut out = vec![0xA5u8; stride * rows];
    for y in 0..rows {
        out[y * stride..y * stride + width].copy_from_slice(&src[y * src_stride..y * src_stride + width]);
    }
    out
}

fn make_sample(out: &Path) -> Result<(), String> {
    let payload: Vec<u8> = (0..120_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 11) as u8).collect();
    let profile = Profile::by_name("balanced").ok_or("no balanced profile")?;
    let tx = TxSession::from_memory(&[("sample.bin", payload.as_slice())], &TxOptions { profile, session_id: Some(0x5a3c_0001), ..Default::default() })
        .map_err(|e| format!("transmitter: {e}"))?;
    let layout = tx.layout().clone();
    let (dw, dh) = (layout.width as usize, layout.height as usize);
    let optics = Optics::nominal_4k();
    let (w, h) = (optics.cam_width as usize, optics.cam_height as usize);
    let mut cam = Camera::new(optics, dw, dh);
    let mut scratch = tx.scratch();
    let mut px = vec![0u8; dw * dh * 4];
    let mut demod = Demodulator::default();

    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut file = std::io::BufWriter::new(std::fs::File::create(out).map_err(|e| format!("{}: {e}", out.display()))?);
    let io = |e: std::io::Error| format!("{}: {e}", out.display());

    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let header = format!(
        "{{\"activeFormat\":{},\"app\":\"PhotonBridge sample (synthetic)\",\"build\":\"Release\",\"core\":\"pbcap_replay --make-sample\",\"date\":\"unix {now}\",\"device\":\"synthetic: sim::Camera, Optics::nominal_4k\",\"equalize\":true,\"format\":{},\"formats\":[\"#0 synthetic\"],\"os\":\"none\",\"thermal\":\"nominal\"}}",
        json_string("<synthetic 'vide'/'420f' 3840x2160, { 1- 60 fps}>"),
        json_string(&format!("#0  {w}×{h}  60 fps  FOV 70.0°  unbinned  420f")),
    );
    file.write_all(b"PBCAP1\n").map_err(io)?;
    file.write_all(header.as_bytes()).map_err(io)?;
    file.write_all(b"\n").map_err(io)?;

    let (y_stride, c_stride) = (w + 64, w.div_ceil(2) * 2 + 64);
    let c_rows = h.div_ceil(2);
    for (i, seq) in [0u32, 1, 7].into_iter().enumerate() {
        tx.render(seq, &mut scratch, &mut px, dw * 4);
        let img = cam.capture(&LinearFrame::from_pixels(&px, dw, dh, dw * 4, PixelOrder::Bgra), (0.0, 0.0));
        let y = pad_plane(&img.data, img.stride, w, h, y_stride);
        let c = pad_plane(&img.chroma, img.chroma_stride, w.div_ceil(2) * 2, c_rows, c_stride);
        let view = ImageFrame::nv12(w as u32, h as u32, true, &y, y_stride, &c, c_stride).ok_or("padded planes rejected")?;
        let t0 = std::time::Instant::now();
        let r = demod.process(&view);
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        let corners: Vec<String> = r.corners.iter().flat_map(|p| [format!("{}", p[0]), format!("{}", p[1])]).collect();
        let exif = format!(
            "{{\"ExposureTime\":0.004,\"ISOSpeedRatings\":[80],\"LensModel\":{},\"UserComment\":{},\"nested\":{{\"h\":-1,\"planes\":[1,2,3],\"fourcc\":\"not this one\"}},\"w\":12345}}",
            json_string("iPhone back camera 6.765mm f/1.78"),
            json_string("say \"hi\" \\ 24\u{b0}"),
        );
        let meta = format!(
            "{{\"adjusting\":{{\"exposure\":false,\"focus\":false,\"wb\":false}},\"decode_ms\":{ms:.3},\"error\":\"\",\"exif\":{exif},\"exposure_s\":0.004,\"fourcc\":{FOURCC_420F},\"fourcc_str\":\"420f\",\"fullRange\":true,\"h\":{h},\"i\":{i},\"iso\":80,\"lens\":0.412,\"planes\":[{{\"bytes\":{},\"rows\":{h},\"stride\":{y_stride}}},{{\"bytes\":{},\"rows\":{c_rows},\"stride\":{c_stride}}}],\"rc\":0,\"result\":{{\"corners\":[{}],\"locked\":{},\"new_symbols\":{},\"progress\":0,\"state\":{},\"tiles_ok\":{},\"tiles_total\":{}}},\"t\":{:.6},\"w\":{w},\"wb\":[1.9,1,2.1],\"ycbcrMatrix\":\"ITU_R_709_2\"}}",
            y.len(),
            c.len(),
            corners.join(","),
            r.locked,
            r.tiles_ok,
            (r.tiles_ok > 0) as u8,
            r.tiles_ok,
            r.tiles_total,
            1000.0 + i as f64 / 60.0,
        );
        file.write_all(meta.as_bytes()).map_err(io)?;
        file.write_all(b"\n").map_err(io)?;
        file.write_all(&y).map_err(io)?;
        file.write_all(&c).map_err(io)?;
        println!("frame {i} (display frame {seq}): locked {} tiles {}/{} scale {:.3}", r.locked, r.tiles_ok, r.tiles_total, r.scale);
    }
    file.flush().map_err(io)?;
    println!("wrote {}", out.display());
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = "usage: pbcap_replay <capture.pbcap> [--no-png] [--no-eq] [--full-header]\n       pbcap_replay --make-sample <out.pbcap>";
    let outcome = if let Some(i) = args.iter().position(|a| a == "--make-sample") {
        match args.get(i + 1) {
            Some(out) => make_sample(Path::new(out)),
            None => Err(usage.to_string()),
        }
    } else {
        match args.iter().find(|a| !a.starts_with("--")) {
            Some(path) => replay(
                Path::new(path),
                !args.iter().any(|a| a == "--no-png"),
                !args.iter().any(|a| a == "--no-eq"),
                args.iter().any(|a| a == "--full-header"),
            ),
            None => Err(usage.to_string()),
        }
    };
    if let Err(e) = outcome {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
