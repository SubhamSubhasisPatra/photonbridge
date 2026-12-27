//! RFC 6330 parameter derivation and generators: the systematic index lookup
//! (section 5.6), Rand (5.3.5.1), Deg (5.3.5.2), Tuple (5.3.5.4) and the set
//! of intermediate symbols an encoding symbol is the sum of (Enc, 5.3.5.3).

use crate::tables::{SYSTEMATIC, V0, V1, V2, V3};

/// Largest K' of the RFC (K'_max).
pub const MAX_SOURCE_SYMBOLS_PER_BLOCK: u32 = 56403;

/// All derived parameters of one source block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Params {
    /// K: source symbols in the block.
    pub k: u32,
    /// K': extended source block size.
    pub kp: u32,
    /// J(K'): systematic index.
    pub j: u32,
    /// S: LDPC symbols.
    pub s: u32,
    /// H: HDPC symbols.
    pub h: u32,
    /// W: LT symbols.
    pub w: u32,
    /// L = K' + S + H: intermediate symbols.
    pub l: u32,
    /// P = L - W: permanently inactivated (PI) symbols.
    pub p: u32,
    /// P1: smallest prime >= P.
    pub p1: u32,
    /// B = W - S.
    pub b: u32,
}

fn is_prime(n: u32) -> bool {
    if n < 2 {
        return false;
    }
    let mut d = 2u32;
    while d * d <= n {
        if n % d == 0 {
            return false;
        }
        d += 1;
    }
    true
}

impl Params {
    /// Parameters for a block of `k` source symbols (`1..=56403`).
    pub fn for_k(k: u32) -> Params {
        assert!(k >= 1 && k <= MAX_SOURCE_SYMBOLS_PER_BLOCK);
        let &(kp, j, s, h, w) = SYSTEMATIC.iter().find(|e| e.0 >= k).expect("K within table");
        let l = kp + s + h;
        let p = l - w;
        let mut p1 = p;
        while !is_prime(p1) {
            p1 += 1;
        }
        Params { k, kp, j, s, h, w, l, p, p1, b: w - s }
    }
}

/// Rand[y, i, m] (section 5.3.5.1).
#[inline]
pub fn rand(y: u32, i: u32, m: u32) -> u32 {
    debug_assert!(m > 0);
    let x0 = (y.wrapping_add(i) & 0xFF) as usize;
    let x1 = ((y >> 8).wrapping_add(i) & 0xFF) as usize;
    let x2 = ((y >> 16).wrapping_add(i) & 0xFF) as usize;
    let x3 = ((y >> 24).wrapping_add(i) & 0xFF) as usize;
    (V0[x0] ^ V1[x1] ^ V2[x2] ^ V3[x3]) % m
}

/// Deg[v] (section 5.3.5.2), capped at W - 2.
pub fn deg(v: u32, w: u32) -> u32 {
    const F: [u32; 31] = [
        0, 5243, 529531, 704294, 791675, 844104, 879057, 904023, 922747, 937311, 948962, 958494, 966438, 973160,
        978921, 983914, 988283, 992138, 995565, 998631, 1001391, 1003887, 1006157, 1008229, 1010129, 1011876,
        1013490, 1014983, 1016370, 1017662, 1048576,
    ];
    debug_assert!(v < 1_048_576);
    for (d, &f) in F.iter().enumerate().skip(1) {
        if v < f {
            return (d as u32).min(w - 2);
        }
    }
    unreachable!("v < 2^20")
}

/// The tuple (d, a, b, d1, a1, b1) of section 5.3.5.4.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tuple {
    pub d: u32,
    pub a: u32,
    pub b: u32,
    pub d1: u32,
    pub a1: u32,
    pub b1: u32,
}

/// Tuple[K', X] for internal symbol id `x`.
pub fn tuple(p: &Params, x: u32) -> Tuple {
    let mut a = 53591 + p.j * 997;
    if a % 2 == 0 {
        a += 1;
    }
    let b = 10267 * (p.j + 1);
    let y = (b as u64 + x as u64 * a as u64) as u32; // mod 2^32
    let v = rand(y, 0, 1 << 20);
    let d = deg(v, p.w);
    let a = 1 + rand(y, 1, p.w - 1);
    let b = rand(y, 2, p.w);
    let d1 = if d < 4 { 2 + rand(x, 3, 2) } else { 2 };
    let a1 = 1 + rand(x, 4, p.p1 - 1);
    let b1 = rand(x, 5, p.p1);
    Tuple { d, a, b, d1, a1, b1 }
}

/// Call `f` with the index of every intermediate symbol that Enc[] adds up
/// for `t` (section 5.3.5.3). An index is never produced twice.
#[inline]
pub fn enc_indices<F: FnMut(usize)>(p: &Params, t: Tuple, mut f: F) {
    let (w, pp, p1) = (p.w, p.p, p.p1);
    let mut b = t.b;
    f(b as usize);
    for _ in 1..t.d {
        b = (b + t.a) % w;
        f(b as usize);
    }
    let mut b1 = t.b1;
    while b1 >= pp {
        b1 = (b1 + t.a1) % p1;
    }
    f((w + b1) as usize);
    for _ in 1..t.d1 {
        b1 = (b1 + t.a1) % p1;
        while b1 >= pp {
            b1 = (b1 + t.a1) % p1;
        }
        f((w + b1) as usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameters_follow_the_table() {
        let p = Params::for_k(1);
        assert_eq!((p.kp, p.j, p.s, p.h, p.w), (10, 254, 7, 10, 17));
        assert_eq!((p.l, p.p, p.p1, p.b), (27, 10, 11, 10));
        let p = Params::for_k(10);
        assert_eq!(p.kp, 10);
        let p = Params::for_k(11);
        assert_eq!(p.kp, 12);
        let p = Params::for_k(56403);
        assert_eq!((p.kp, p.j, p.s, p.h, p.w), (56403, 471, 907, 16, 56951));
        // every row is usable and consistent
        for &(kp, _, s, h, w) in SYSTEMATIC.iter() {
            let p = Params::for_k(kp);
            assert_eq!(p.kp, kp);
            assert!(is_prime(s) && is_prime(w) && is_prime(p.p1));
            assert!(p.p1 >= p.p && p.p >= h && w >= s && w <= kp + s);
        }
    }

    #[test]
    fn tuples_are_in_range() {
        for k in [1u32, 10, 101, 1000, 8000, 16384] {
            let p = Params::for_k(k);
            for x in (0..p.kp + 500).chain([1 << 20, (1 << 24) - 1]) {
                let t = tuple(&p, x);
                assert!(t.d >= 1 && t.d <= 30 && t.d <= p.w - 2);
                assert!(t.a >= 1 && t.a < p.w && t.b < p.w);
                assert!(t.d1 == 2 || t.d1 == 3);
                assert!(t.a1 >= 1 && t.a1 < p.p1 && t.b1 < p.p1);
                let mut seen = Vec::new();
                enc_indices(&p, t, |i| {
                    assert!(i < p.l as usize);
                    assert!(!seen.contains(&i));
                    seen.push(i);
                });
                assert_eq!(seen.len() as u32, t.d + t.d1);
            }
        }
    }
}
