//! GF(256) with the RFC 6330 field polynomial x^8 + x^4 + x^3 + x^2 + 1
//! (0x11D, generator alpha = 2), and the symbol operations built on it.
//!
//! Symbols are stored as little-endian `u64` words (the symbol size is always
//! a multiple of 8), so the common operation, XOR, runs a word at a time.

const fn build_exp() -> [u8; 510] {
    let mut t = [0u8; 510];
    let mut x: u16 = 1;
    let mut i = 0;
    while i < 510 {
        t[i] = x as u8;
        x <<= 1;
        if x & 0x100 != 0 {
            x ^= 0x11D;
        }
        i += 1;
    }
    t
}

const fn build_log(exp: &[u8; 510]) -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 255 {
        t[exp[i] as usize] = i as u8;
        i += 1;
    }
    t
}

/// `EXP[i] = alpha^i` for `i` in `0..510` (so two logarithms can be added
/// without a modulo).
pub const EXP: [u8; 510] = build_exp();
/// `LOG[x]` for `x != 0`.
pub const LOG: [u8; 256] = build_log(&EXP);

#[inline]
pub fn mul(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        0
    } else {
        EXP[LOG[a as usize] as usize + LOG[b as usize] as usize]
    }
}

/// Multiplicative inverse (`a != 0`).
#[inline]
pub fn inv(a: u8) -> u8 {
    debug_assert!(a != 0);
    EXP[255 - LOG[a as usize] as usize]
}

/// `alpha^i`.
#[inline]
pub fn alpha_pow(i: usize) -> u8 {
    EXP[i % 255]
}

/// The row `c * x` of the multiplication table.
pub fn mul_row(c: u8) -> [u8; 256] {
    let mut row = [0u8; 256];
    for (x, slot) in row.iter_mut().enumerate() {
        *slot = mul(c, x as u8);
    }
    row
}

#[inline]
pub fn mul_alpha_byte(b: u8) -> u8 {
    (b << 1) ^ (if b & 0x80 != 0 { 0x1D } else { 0 })
}

/// `dst ^= src`.
#[inline]
pub fn xor(dst: &mut [u64], src: &[u64]) {
    debug_assert_eq!(dst.len(), src.len());
    for (d, s) in dst.iter_mut().zip(src) {
        *d ^= *s;
    }
}

/// Multiply every byte of the symbol by alpha.
#[inline]
pub fn mul_alpha(dst: &mut [u64]) {
    const LOW7: u64 = 0x7F7F_7F7F_7F7F_7F7F;
    const ONES: u64 = 0x0101_0101_0101_0101;
    for d in dst.iter_mut() {
        let x = *d;
        *d = ((x & LOW7) << 1) ^ (((x >> 7) & ONES) * 0x1D);
    }
}

#[inline]
fn map_word(row: &[u8; 256], x: u64) -> u64 {
    let mut b = x.to_le_bytes();
    for v in b.iter_mut() {
        *v = row[*v as usize];
    }
    u64::from_le_bytes(b)
}

/// `dst ^= c * src`.
pub fn mul_add(dst: &mut [u64], src: &[u64], c: u8) {
    match c {
        0 => {}
        1 => xor(dst, src),
        _ => {
            let row = mul_row(c);
            for (d, s) in dst.iter_mut().zip(src) {
                *d ^= map_word(&row, *s);
            }
        }
    }
}

/// `dst *= c`.
pub fn scale(dst: &mut [u64], c: u8) {
    if c == 1 {
        return;
    }
    let row = mul_row(c);
    for d in dst.iter_mut() {
        *d = map_word(&row, *d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_basics() {
        assert_eq!(EXP[0], 1);
        assert_eq!(EXP[1], 2);
        assert_eq!(EXP[8], 0x1D);
        assert_eq!(EXP[255], 1);
        assert_eq!(mul(0x80, 2), 0x1D);
        for a in 1..=255u8 {
            assert_eq!(mul(a, inv(a)), 1);
            assert_eq!(mul(a, 2), mul_alpha_byte(a));
            assert_eq!(mul(a, 1), a);
        }
        // distributivity on a sample
        for a in [3u8, 0x53, 0xCA, 0xFF] {
            for b in 0..=255u8 {
                for c in [1u8, 7, 0x80, 0xF3] {
                    assert_eq!(mul(a, b ^ c), mul(a, b) ^ mul(a, c));
                }
            }
        }
    }

    #[test]
    fn word_operations_match_bytes() {
        let src: Vec<u64> = (0..4u64).map(|i| 0x0123_4567_89AB_CDEFu64.rotate_left(i as u32 * 7) ^ (i << 60)).collect();
        let mut a = src.clone();
        mul_alpha(&mut a);
        for (x, y) in src.iter().zip(&a) {
            let (xb, yb) = (x.to_le_bytes(), y.to_le_bytes());
            for i in 0..8 {
                assert_eq!(yb[i], mul(xb[i], 2));
            }
        }
        let mut d = vec![0u64; 4];
        mul_add(&mut d, &src, 0xA7);
        let mut e = src.clone();
        scale(&mut e, 0xA7);
        assert_eq!(d, e);
        for (x, y) in src.iter().zip(&d) {
            let (xb, yb) = (x.to_le_bytes(), y.to_le_bytes());
            for i in 0..8 {
                assert_eq!(yb[i], mul(xb[i], 0xA7));
            }
        }
    }
}
