//! Half-block rendering: one terminal character shows two stacked modules.
//!
//! Character row `r` of the picture shows pixel rows `2r` (upper half) and
//! `2r + 1` (lower half); a module covers `scale` x `scale` such pixels.
//! Every row starts with its own cursor-position escape, so the output never
//! depends on newlines or line wrapping.

use crate::terminal::TermSize;

/// Where and how large a frame is drawn. `left` / `top` are zero-based
/// character coordinates of the picture's top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub scale: usize,
    pub left: u16,
    pub top: u16,
}

/// Largest integer scale at which a `frame_w` x `frame_h` module frame fits,
/// centred. `None`: the terminal is too small even at scale 1.
pub fn place(frame_w: usize, frame_h: usize, term: TermSize) -> Option<Placement> {
    if frame_w == 0 || frame_h == 0 {
        return None;
    }
    let cols = term.cols as usize;
    let rows = term.rows as usize;
    let scale = (cols / frame_w).min(rows * 2 / frame_h);
    if scale == 0 {
        return None;
    }
    let used_cols = frame_w * scale;
    let used_rows = (frame_h * scale + 1) / 2;
    if used_cols > cols || used_rows > rows {
        return None; // odd frame heights: the last half row needs a full character row
    }
    Some(Placement { scale, left: ((cols - used_cols) / 2) as u16, top: ((rows - used_rows) / 2) as u16 })
}

const BLACK: [u8; 3] = [0, 0, 0];
const WHITE: [u8; 3] = [255, 255, 255];
const UPPER: &[u8] = "\u{2580}".as_bytes(); // ▀
const LOWER: &[u8] = "\u{2584}".as_bytes(); // ▄
const FULL: &[u8] = "\u{2588}".as_bytes(); // █
/// Indexed by `upper + 2 * lower` (1 = white).
const BINARY_GLYPHS: [&[u8]; 4] = [b" ", UPPER, LOWER, FULL];

/// Turns module frames into terminal bytes. Keeps its buffer between frames.
pub struct HalfBlockRenderer {
    buf: Vec<u8>,
    exact_colors: bool,
}

impl Default for HalfBlockRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl HalfBlockRenderer {
    pub fn new() -> Self {
        HalfBlockRenderer { buf: Vec::new(), exact_colors: false }
    }

    /// Black-and-white frames normally use the terminal's own "bright white on
    /// black" (SGR 97;40), whose exact shades come from the colour scheme.
    /// With `true` they use 24-bit #FFFFFF on #000000 instead (needs a
    /// true-colour terminal). Colour frames always use 24-bit colours.
    pub fn set_exact_colors(&mut self, on: bool) {
        self.exact_colors = on;
    }

    /// Encode a frame (`cells` = palette indices, row-major) as terminal bytes.
    pub fn encode(&mut self, cells: &[u8], width: usize, height: usize, palette: &[[u8; 3]], at: Placement) -> &[u8] {
        assert_eq!(cells.len(), width * height, "cells must be width * height");
        let scale = at.scale.max(1);
        self.buf.clear();
        if palette.len() == 2 && palette[0] == BLACK && palette[1] == WHITE {
            self.encode_binary(cells, width, height, scale, at);
        } else {
            self.encode_color(cells, width, height, palette, scale, at);
        }
        &self.buf
    }

    fn encode_binary(&mut self, cells: &[u8], width: usize, height: usize, scale: usize, at: Placement) {
        let buf = &mut self.buf;
        if self.exact_colors {
            buf.extend_from_slice(b"\x1b[0;38;2;255;255;255;48;2;0;0;0m");
        } else {
            buf.extend_from_slice(b"\x1b[0;97;40m");
        }
        let char_rows = (height * scale + 1) / 2;
        for r in 0..char_rows {
            push_cursor(buf, at.top as usize + r, at.left as usize);
            let upper = &cells[(2 * r / scale) * width..][..width];
            let lower_row = (2 * r + 1) / scale;
            let lower = if lower_row < height { Some(&cells[lower_row * width..][..width]) } else { None };
            for x in 0..width {
                let u = (upper[x] != 0) as usize;
                let l = lower.map_or(0, |row| (row[x] != 0) as usize);
                let glyph = BINARY_GLYPHS[u + 2 * l];
                for _ in 0..scale {
                    buf.extend_from_slice(glyph);
                }
            }
        }
    }

    fn encode_color(&mut self, cells: &[u8], width: usize, height: usize, palette: &[[u8; 3]], scale: usize, at: Placement) {
        let buf = &mut self.buf;
        let color = |index: u8| palette.get(index as usize).copied().unwrap_or(BLACK);
        buf.extend_from_slice(b"\x1b[0m");
        // Colours the terminal currently has; unknown after the reset.
        let mut fg: Option<[u8; 3]> = None;
        let mut bg: Option<[u8; 3]> = None;
        let char_rows = (height * scale + 1) / 2;
        for r in 0..char_rows {
            push_cursor(buf, at.top as usize + r, at.left as usize);
            let upper = &cells[(2 * r / scale) * width..][..width];
            let lower_row = (2 * r + 1) / scale;
            let lower = if lower_row < height { Some(&cells[lower_row * width..][..width]) } else { None };
            for x in 0..width {
                let u = color(upper[x]);
                let l = lower.map_or(BLACK, |row| color(row[x]));
                // Pick the glyph that needs the fewest colour changes.
                let glyph: &[u8] = if u == l {
                    if bg == Some(u) {
                        b" "
                    } else if fg == Some(u) {
                        FULL
                    } else {
                        push_rgb(buf, 48, u);
                        bg = Some(u);
                        b" "
                    }
                } else if fg == Some(u) && bg == Some(l) {
                    UPPER
                } else if fg == Some(l) && bg == Some(u) {
                    LOWER
                } else if fg == Some(l) {
                    push_rgb(buf, 48, u);
                    bg = Some(u);
                    LOWER
                } else if bg == Some(u) {
                    push_rgb(buf, 38, l);
                    fg = Some(l);
                    LOWER
                } else {
                    if fg != Some(u) {
                        push_rgb(buf, 38, u);
                        fg = Some(u);
                    }
                    if bg != Some(l) {
                        push_rgb(buf, 48, l);
                        bg = Some(l);
                    }
                    UPPER
                };
                for _ in 0..scale {
                    buf.extend_from_slice(glyph);
                }
            }
        }
    }
}

fn push_decimal(buf: &mut Vec<u8>, mut n: usize) {
    let mut digits = [0u8; 20];
    let mut i = digits.len();
    loop {
        i -= 1;
        digits[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    buf.extend_from_slice(&digits[i..]);
}

/// `ESC [ row ; col H` with one-based coordinates, from zero-based ones.
fn push_cursor(buf: &mut Vec<u8>, row0: usize, col0: usize) {
    buf.extend_from_slice(b"\x1b[");
    push_decimal(buf, row0 + 1);
    buf.push(b';');
    push_decimal(buf, col0 + 1);
    buf.push(b'H');
}

/// `ESC [ 38|48 ; 2 ; r ; g ; b m`.
fn push_rgb(buf: &mut Vec<u8>, which: usize, rgb: [u8; 3]) {
    buf.extend_from_slice(b"\x1b[");
    push_decimal(buf, which);
    buf.extend_from_slice(b";2");
    for c in rgb {
        buf.push(b';');
        push_decimal(buf, c as usize);
    }
    buf.push(b'm');
}

/// Inverse of [`HalfBlockRenderer::encode`] for black-and-white frames: a tiny
/// terminal emulator that understands exactly what the renderer emits. A
/// module that was not drawn, or not drawn uniformly, decodes as 255.
pub fn decode_for_test(bytes: &[u8], width: usize, height: usize, at: Placement) -> Vec<u8> {
    decode_palette_for_test(bytes, width, height, &[BLACK, WHITE], at)
}

/// As [`decode_for_test`], for any palette (colours not in it decode as 255).
pub fn decode_palette_for_test(bytes: &[u8], width: usize, height: usize, palette: &[[u8; 3]], at: Placement) -> Vec<u8> {
    let scale = at.scale.max(1);
    let (pw, ph) = (width * scale, height * scale);
    let mut pixels: Vec<Option<[u8; 3]>> = vec![None; pw * ph];
    let (mut fg, mut bg) = (WHITE, BLACK);
    // Zero-based cursor position in characters.
    let (mut row, mut col) = (0usize, 0usize);
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == 0x1b && bytes.get(i + 1) == Some(&b'[') {
            // CSI: parameters up to a final byte 0x40..=0x7E.
            let mut j = i + 2;
            while j < bytes.len() && !(0x40..=0x7e).contains(&bytes[j]) {
                j += 1;
            }
            if j >= bytes.len() {
                break;
            }
            let params: Vec<usize> = std::str::from_utf8(&bytes[i + 2..j]).unwrap_or("").split(';').map(|p| p.parse().unwrap_or(0)).collect();
            match bytes[j] {
                b'H' => {
                    row = params.first().copied().unwrap_or(1).max(1) - 1;
                    col = params.get(1).copied().unwrap_or(1).max(1) - 1;
                }
                b'm' if bytes[i + 2] != b'?' => {
                    let mut k = 0;
                    while k < params.len() {
                        match params[k] {
                            0 => (fg, bg) = (WHITE, BLACK),
                            97 => fg = WHITE,
                            40 => bg = BLACK,
                            which @ (38 | 48) if params.get(k + 1) == Some(&2) && k + 4 < params.len() => {
                                let rgb = [params[k + 2] as u8, params[k + 3] as u8, params[k + 4] as u8];
                                if which == 38 {
                                    fg = rgb;
                                } else {
                                    bg = rgb;
                                }
                                k += 4;
                            }
                            _ => {}
                        }
                        k += 1;
                    }
                }
                _ => {} // private modes, clear, ...: no effect on the cells
            }
            i = j + 1;
            continue;
        }
        if b == 0x1b && bytes.get(i + 1) == Some(&b']') {
            // OSC (window title): up to BEL.
            while i < bytes.len() && bytes[i] != 0x07 {
                i += 1;
            }
            i += 1;
            continue;
        }
        let (halves, len) = if b == b' ' {
            (Some((bg, bg)), 1)
        } else if bytes[i..].starts_with(UPPER) {
            (Some((fg, bg)), 3)
        } else if bytes[i..].starts_with(LOWER) {
            (Some((bg, fg)), 3)
        } else if bytes[i..].starts_with(FULL) {
            (Some((fg, fg)), 3)
        } else {
            (None, 1)
        };
        i += len;
        let Some((upper, lower)) = halves else { continue };
        if col >= at.left as usize && row >= at.top as usize {
            let px = col - at.left as usize;
            let py = (row - at.top as usize) * 2;
            if px < pw {
                if py < ph {
                    pixels[py * pw + px] = Some(upper);
                }
                if py + 1 < ph {
                    pixels[(py + 1) * pw + px] = Some(lower);
                }
            }
        }
        col += 1;
    }
    let mut cells = vec![255u8; width * height];
    for y in 0..height {
        for x in 0..width {
            let first = pixels[y * scale * pw + x * scale];
            let uniform = (0..scale).all(|dy| (0..scale).all(|dx| pixels[(y * scale + dy) * pw + x * scale + dx] == first));
            if let (Some(rgb), true) = (first, uniform) {
                if let Some(index) = palette.iter().position(|p| *p == rgb) {
                    cells[y * width + x] = index as u8;
                }
            }
        }
    }
    cells
}

#[cfg(test)]
mod tests {
    use super::*;

    const BW: [[u8; 3]; 2] = [BLACK, WHITE];

    fn term(cols: u16, rows: u16) -> TermSize {
        TermSize { cols, rows }
    }

    /// xorshift64*: deterministic test data without a crate.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn cells(&mut self, n: usize, colors: u64) -> Vec<u8> {
            (0..n).map(|_| ((self.next() >> 33) % colors) as u8).collect()
        }
    }

    #[test]
    fn placement_exact_fit() {
        assert_eq!(place(320, 180, term(320, 90)), Some(Placement { scale: 1, left: 0, top: 0 }));
    }

    #[test]
    fn placement_too_small() {
        assert_eq!(place(320, 180, term(319, 90)), None);
        assert_eq!(place(320, 180, term(320, 89)), None);
        assert_eq!(place(320, 180, term(120, 40)), None);
        assert_eq!(place(0, 180, term(120, 40)), None);
    }

    #[test]
    fn placement_centres() {
        assert_eq!(place(320, 180, term(330, 95)), Some(Placement { scale: 1, left: 5, top: 2 }));
        assert_eq!(place(320, 180, term(331, 96)), Some(Placement { scale: 1, left: 5, top: 3 }));
    }

    #[test]
    fn placement_scales_by_the_tighter_axis() {
        assert_eq!(place(320, 180, term(640, 180)), Some(Placement { scale: 2, left: 0, top: 0 }));
        assert_eq!(place(320, 180, term(1000, 180)), Some(Placement { scale: 2, left: 180, top: 0 }));
        assert_eq!(place(320, 180, term(700, 100)), Some(Placement { scale: 1, left: 190, top: 5 }));
        assert_eq!(place(4, 4, term(13, 7)), Some(Placement { scale: 3, left: 0, top: 0 }));
    }

    #[test]
    fn placement_odd_height_needs_the_extra_row() {
        // 3 modules high = 1.5 character rows -> 2 rows.
        assert_eq!(place(4, 3, term(4, 2)), Some(Placement { scale: 1, left: 0, top: 0 }));
        assert_eq!(place(4, 3, term(4, 1)), None);
    }

    #[test]
    fn exact_bytes_for_a_tiny_binary_frame() {
        // 4 x 4:  # . # .      row 0     upper/lower pairs: (#,.) (.,#) (#,#) (.,.)
        //         . # # .      row 1
        //         # # . .      row 2     (#,.) (#,#) (.,#) (.,.)
        //         . # # .      row 3
        let cells = [1, 0, 1, 0, 0, 1, 1, 0, 1, 1, 0, 0, 0, 1, 1, 0];
        let mut r = HalfBlockRenderer::new();
        let out = r.encode(&cells, 4, 4, &BW, Placement { scale: 1, left: 2, top: 4 });
        let expected = "\x1b[0;97;40m\x1b[5;3H\u{2580}\u{2584}\u{2588} \x1b[6;3H\u{2580}\u{2588}\u{2584} ";
        assert_eq!(out, expected.as_bytes());
    }

    #[test]
    fn exact_bytes_at_scale_two() {
        // 2 x 1 frame at scale 2 -> 4 columns, 1 character row, both halves the same module.
        let mut r = HalfBlockRenderer::new();
        let out = r.encode(&[1, 0], 2, 1, &BW, Placement { scale: 2, left: 0, top: 0 });
        assert_eq!(out, "\x1b[0;97;40m\x1b[1;1H\u{2588}\u{2588}  ".as_bytes());
    }

    #[test]
    fn exact_bytes_with_exact_colors() {
        let mut r = HalfBlockRenderer::new();
        r.set_exact_colors(true);
        let out = r.encode(&[1, 0], 1, 2, &BW, Placement { scale: 1, left: 0, top: 0 });
        assert_eq!(out, "\x1b[0;38;2;255;255;255;48;2;0;0;0m\x1b[1;1H\u{2580}".as_bytes());
        assert_eq!(decode_for_test(out, 1, 2, Placement { scale: 1, left: 0, top: 0 }), vec![1, 0]);
    }

    #[test]
    fn exact_bytes_for_a_tiny_colour_frame() {
        let palette = [[0, 0, 0], [255, 0, 0], [0, 255, 0]];
        // column 0: red over green; column 1: green over red (swap -> lower half block, no escape);
        // column 2: red over red (full block, no escape); column 3: black over black (new background).
        let cells = [1, 2, 1, 0, 2, 1, 1, 0];
        let mut r = HalfBlockRenderer::new();
        let out = r.encode(&cells, 4, 2, &palette, Placement { scale: 1, left: 0, top: 0 });
        let expected = "\x1b[0m\x1b[1;1H\x1b[38;2;255;0;0m\x1b[48;2;0;255;0m\u{2580}\u{2584}\u{2588}\x1b[48;2;0;0;0m ";
        assert_eq!(out, expected.as_bytes());
    }

    #[test]
    fn binary_round_trip_random_frames() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let mut r = HalfBlockRenderer::new();
        for (w, h) in [(320usize, 180usize), (7, 5), (1, 1), (33, 2), (16, 9)] {
            for at in [
                Placement { scale: 1, left: 0, top: 0 },
                Placement { scale: 1, left: 5, top: 3 },
                Placement { scale: 2, left: 0, top: 0 },
                Placement { scale: 2, left: 7, top: 1 },
                Placement { scale: 3, left: 1, top: 2 },
            ] {
                let cells = rng.cells(w * h, 2);
                let bytes = r.encode(&cells, w, h, &BW, at).to_vec();
                assert_eq!(decode_for_test(&bytes, w, h, at), cells, "{w}x{h} at {at:?}");
            }
        }
    }

    #[test]
    fn binary_output_has_one_cursor_escape_per_row_and_only_four_glyphs() {
        let mut rng = Rng(42);
        let cells = rng.cells(320 * 180, 2);
        let mut r = HalfBlockRenderer::new();
        let at = Placement { scale: 1, left: 5, top: 2 };
        let bytes = r.encode(&cells, 320, 180, &BW, at).to_vec();
        let text = std::str::from_utf8(&bytes).unwrap();
        let body = text.strip_prefix("\x1b[0;97;40m").unwrap();
        let rows: Vec<&str> = body.split("\x1b[").skip(1).collect();
        assert_eq!(rows.len(), 90);
        for (i, row) in rows.iter().enumerate() {
            let (pos, glyphs) = row.split_once('H').unwrap();
            assert_eq!(pos, format!("{};6", i + 3));
            assert_eq!(glyphs.chars().count(), 320);
            assert!(glyphs.chars().all(|c| matches!(c, ' ' | '\u{2580}' | '\u{2584}' | '\u{2588}')));
        }
        assert!(!bytes.contains(&b'\n') && !bytes.contains(&b'\r'));
    }

    #[test]
    fn colour_round_trip_random_frames() {
        let palette: Vec<[u8; 3]> = (0..8u8).map(|i| [(i & 4) / 4 * 255, (i & 2) / 2 * 255, (i & 1) * 255]).collect();
        let mut rng = Rng(7);
        let mut r = HalfBlockRenderer::new();
        for (w, h) in [(320usize, 180usize), (9, 7), (2, 1)] {
            for at in [Placement { scale: 1, left: 0, top: 0 }, Placement { scale: 2, left: 3, top: 5 }] {
                let cells = rng.cells(w * h, 8);
                let bytes = r.encode(&cells, w, h, &palette, at).to_vec();
                assert_eq!(decode_palette_for_test(&bytes, w, h, &palette, at), cells, "{w}x{h} at {at:?}");
            }
        }
    }

    #[test]
    fn odd_height_pads_the_last_half_row_with_black() {
        let mut r = HalfBlockRenderer::new();
        let at = Placement { scale: 1, left: 0, top: 0 };
        let out = r.encode(&[1, 1, 1], 1, 3, &BW, at).to_vec();
        assert_eq!(out, "\x1b[0;97;40m\x1b[1;1H\u{2588}\x1b[2;1H\u{2580}".as_bytes());
        assert_eq!(decode_for_test(&out, 1, 3, at), vec![1, 1, 1]);
    }

    #[test]
    fn decoder_reports_missing_cells() {
        let at = Placement { scale: 1, left: 0, top: 0 };
        assert_eq!(decode_for_test(b"\x1b[1;1H ", 2, 2, at), vec![0, 255, 0, 255]);
    }

    #[test]
    fn buffer_is_reused() {
        let mut rng = Rng(3);
        let mut r = HalfBlockRenderer::new();
        let at = Placement { scale: 1, left: 0, top: 0 };
        let white = vec![1u8; 320 * 180];
        r.encode(&white, 320, 180, &BW, at); // worst case: every glyph is three bytes
        let capacity = r.buf.capacity();
        for _ in 0..5 {
            let cells = rng.cells(320 * 180, 2);
            r.encode(&cells, 320, 180, &BW, at);
            assert_eq!(r.buf.capacity(), capacity);
        }
    }
}
