//! Plane projective geometry: homographies from point correspondences.

/// 3x3 projective transform, row-major, mapping frame-region pixels to
/// camera-image pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Homography(pub [f64; 9]);

/// Solve `a * x = b` in place by Gaussian elimination with partial pivoting.
fn solve<const N: usize>(a: &mut [[f64; N]; N], b: &mut [f64; N]) -> Option<[f64; N]> {
    for col in 0..N {
        let mut piv = col;
        for r in col + 1..N {
            if a[r][col].abs() > a[piv][col].abs() {
                piv = r;
            }
        }
        if a[piv][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for r in col + 1..N {
            let f = a[r][col] / a[col][col];
            if f != 0.0 {
                for c in col..N {
                    a[r][c] -= f * a[col][c];
                }
                b[r] -= f * b[col];
            }
        }
    }
    let mut x = [0.0; N];
    for r in (0..N).rev() {
        let mut s = b[r];
        for c in r + 1..N {
            s -= a[r][c] * x[c];
        }
        x[r] = s / a[r][r];
    }
    Some(x)
}

/// Similarity transform that centres a point set and scales it to unit RMS
/// radius (Hartley normalisation). Returns (scale, cx, cy).
fn normalizer(p: &[[f64; 2]]) -> (f64, f64, f64) {
    let n = p.len() as f64;
    let cx = p.iter().map(|q| q[0]).sum::<f64>() / n;
    let cy = p.iter().map(|q| q[1]).sum::<f64>() / n;
    let rms = (p.iter().map(|q| (q[0] - cx).powi(2) + (q[1] - cy).powi(2)).sum::<f64>() / n).sqrt();
    (if rms > 1e-9 { 1.0 / rms } else { 1.0 }, cx, cy)
}

impl Homography {
    pub const IDENTITY: Homography = Homography([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);

    /// Least-squares homography taking `src[i]` to `dst[i]` (>= 4 points).
    pub fn fit(src: &[[f64; 2]], dst: &[[f64; 2]]) -> Option<Homography> {
        if src.len() < 4 || src.len() != dst.len() {
            return None;
        }
        let (ss, sx, sy) = normalizer(src);
        let (ds, dx, dy) = normalizer(dst);
        // normal equations of  [x y 1 0 0 0 -ux -uy] h = u,  [0 0 0 x y 1 -vx -vy] h = v
        let mut ata = [[0.0f64; 8]; 8];
        let mut atb = [0.0f64; 8];
        for (s, d) in src.iter().zip(dst) {
            let (x, y) = ((s[0] - sx) * ss, (s[1] - sy) * ss);
            let (u, v) = ((d[0] - dx) * ds, (d[1] - dy) * ds);
            let r1 = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y];
            let r2 = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y];
            for i in 0..8 {
                for j in 0..8 {
                    ata[i][j] += r1[i] * r1[j] + r2[i] * r2[j];
                }
                atb[i] += r1[i] * u + r2[i] * v;
            }
        }
        let h = solve(&mut ata, &mut atb)?;
        let hn = [h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], 1.0];
        // H = Td^-1 * Hn * Ts
        let ts = [ss, 0.0, -sx * ss, 0.0, ss, -sy * ss, 0.0, 0.0, 1.0];
        let tdi = [1.0 / ds, 0.0, dx, 0.0, 1.0 / ds, dy, 0.0, 0.0, 1.0];
        let m = mul3(&tdi, &mul3(&hn, &ts));
        if m[8].abs() < 1e-12 || m.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let mut out = [0.0; 9];
        for i in 0..9 {
            out[i] = m[i] / m[8];
        }
        Some(Homography(out))
    }

    #[inline]
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let h = &self.0;
        let w = h[6] * x + h[7] * y + h[8];
        ((h[0] * x + h[1] * y + h[2]) / w, (h[3] * x + h[4] * y + h[5]) / w)
    }

    /// Local magnification (image pixels per region pixel) at `(x, y)`.
    pub fn scale_at(&self, x: f64, y: f64) -> f64 {
        let (u0, v0) = self.apply(x, y);
        let (u1, v1) = self.apply(x + 1.0, y);
        let (u2, v2) = self.apply(x, y + 1.0);
        let a = ((u1 - u0).powi(2) + (v1 - v0).powi(2)).sqrt();
        let b = ((u2 - u0).powi(2) + (v2 - v0).powi(2)).sqrt();
        (a * b).sqrt()
    }
}

fn mul3(a: &[f64; 9], b: &[f64; 9]) -> [f64; 9] {
    let mut m = [0.0; 9];
    for r in 0..3 {
        for c in 0..3 {
            m[r * 3 + c] = a[r * 3] * b[c] + a[r * 3 + 1] * b[3 + c] + a[r * 3 + 2] * b[6 + c];
        }
    }
    m
}

/// Solve a small dense symmetric system (used for the colour unmixing fit).
pub fn solve4(a: &mut [[f64; 4]; 4], b: &mut [f64; 4]) -> Option<[f64; 4]> {
    solve(a, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_a_known_projective_map() {
        let truth = Homography([1.7, 0.08, 120.0, -0.05, 1.65, 80.0, 2.0e-5, -1.0e-5, 1.0]);
        let src: Vec<[f64; 2]> =
            [(27.0, 27.0), (1893.0, 27.0), (1893.0, 1053.0), (27.0, 1053.0)].iter().map(|&(x, y)| [x, y]).collect();
        let dst: Vec<[f64; 2]> = src.iter().map(|p| truth.apply(p[0], p[1])).map(|(u, v)| [u, v]).collect();
        let h = Homography::fit(&src, &dst).unwrap();
        for (x, y) in [(0.0, 0.0), (960.0, 540.0), (1919.0, 1079.0), (300.0, 900.0)] {
            let (a, b) = (h.apply(x, y), truth.apply(x, y));
            assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6);
        }
        assert!((h.scale_at(960.0, 540.0) - 1.66).abs() < 0.05);
    }

    #[test]
    fn overdetermined_fit_averages_noise() {
        let truth = Homography([0.9, 0.0, 10.0, 0.0, 0.9, 20.0, 0.0, 0.0, 1.0]);
        let mut src = Vec::new();
        let mut dst = Vec::new();
        for j in 0..10 {
            for i in 0..16 {
                let (x, y) = (i as f64 * 120.0, j as f64 * 110.0);
                let (u, v) = truth.apply(x, y);
                let n = if (i + j) % 2 == 0 { 0.3 } else { -0.3 };
                src.push([x, y]);
                dst.push([u + n, v - n]);
            }
        }
        let h = Homography::fit(&src, &dst).unwrap();
        let (u, v) = h.apply(900.0, 500.0);
        let (tu, tv) = truth.apply(900.0, 500.0);
        assert!((u - tu).abs() < 0.1 && (v - tv).abs() < 0.1);
    }

    #[test]
    fn degenerate_points_are_rejected() {
        let p = vec![[0.0, 0.0], [1.0, 1.0], [2.0, 2.0], [3.0, 3.0]];
        assert!(Homography::fit(&p, &p).is_none());
    }
}
