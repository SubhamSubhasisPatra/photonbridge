//! Reading intensities straight out of a capture buffer.
//!
//! Coordinates are continuous: pixel `i` covers `[i, i+1)`, so its centre is
//! at `i + 0.5`. Every sampling function clamps to the image.

use photon_codec::{ImageFrame, PixelFormat};

#[derive(Clone, Copy)]
enum Kind {
    Luma,
    Nv12,
    /// Byte offsets of R, G, B inside a packed pixel, and the pixel size.
    Packed { r: usize, g: usize, b: usize, bpp: usize },
}

/// Format-independent sampling view over an [`ImageFrame`].
#[derive(Clone, Copy)]
pub struct Sampler<'a> {
    img: ImageFrame<'a>,
    kind: Kind,
    pub width: usize,
    pub height: usize,
}

impl<'a> Sampler<'a> {
    pub fn new(img: &ImageFrame<'a>) -> Sampler<'a> {
        let kind = match img.format {
            PixelFormat::Gray8 => Kind::Luma,
            PixelFormat::Nv12 { .. } => Kind::Nv12,
            PixelFormat::Rgb8 => Kind::Packed { r: 0, g: 1, b: 2, bpp: 3 },
            PixelFormat::Rgba8 => Kind::Packed { r: 0, g: 1, b: 2, bpp: 4 },
            PixelFormat::Bgra8 => Kind::Packed { r: 2, g: 1, b: 0, bpp: 4 },
        };
        Sampler { img: *img, kind, width: img.width as usize, height: img.height as usize }
    }

    /// True if the image carries colour information.
    pub fn has_color(&self) -> bool {
        !matches!(self.kind, Kind::Luma)
    }

    /// Luma of pixel `(x, y)`; the caller guarantees the pixel is in range.
    #[inline]
    pub fn luma(&self, x: usize, y: usize) -> u8 {
        match self.kind {
            Kind::Luma | Kind::Nv12 => self.img.data[y * self.img.stride + x],
            Kind::Packed { r, g, b, bpp } => {
                let p = &self.img.data[y * self.img.stride + x * bpp..];
                ((p[r] as u32 + 2 * p[g] as u32 + p[b] as u32 + 2) >> 2) as u8
            }
        }
    }

    /// Mean luma over an `n x n` pixel box centred on `(u, v)`.
    #[inline]
    pub fn luma_box(&self, u: f32, v: f32, n: usize) -> f32 {
        let (x0, y0) = self.box_origin(u, v, n);
        let mut sum = 0u32;
        for y in y0..y0 + n {
            for x in x0..x0 + n {
                sum += self.luma(x, y) as u32;
            }
        }
        sum as f32 / (n * n) as f32
    }

    #[inline]
    fn box_origin(&self, u: f32, v: f32, n: usize) -> (usize, usize) {
        let half = n as f32 * 0.5;
        let x0 = (u - half + 0.5).floor().clamp(0.0, (self.width - n) as f32) as usize;
        let y0 = (v - half + 0.5).floor().clamp(0.0, (self.height - n) as f32) as usize;
        (x0, y0)
    }

    /// `(Y, Cb - 128, Cr - 128)` averaged over an `n x n` box centred on
    /// `(u, v)`. For NV12 the chroma is read bilinearly from the half
    /// resolution plane; for packed RGB it is derived (BT.601, full range).
    #[inline]
    pub fn ycc(&self, u: f32, v: f32, n: usize) -> [f32; 3] {
        match self.kind {
            Kind::Luma => [self.luma_box(u, v, n), 0.0, 0.0],
            Kind::Nv12 => {
                let y = self.luma_box(u, v, n);
                let (cw, ch) = (self.width.div_ceil(2), self.height.div_ceil(2));
                let cu = (u * 0.5 - 0.5).clamp(0.0, (cw - 1) as f32);
                let cv = (v * 0.5 - 0.5).clamp(0.0, (ch - 1) as f32);
                let (x0, y0) = (cu as usize, cv as usize);
                let (x1, y1) = ((x0 + 1).min(cw - 1), (y0 + 1).min(ch - 1));
                let (fx, fy) = (cu - x0 as f32, cv - y0 as f32);
                let c = self.img.chroma;
                let s = self.img.chroma_stride;
                let at = |x: usize, y: usize, k: usize| c[y * s + x * 2 + k] as f32;
                let lerp = |k: usize| {
                    let top = at(x0, y0, k) * (1.0 - fx) + at(x1, y0, k) * fx;
                    let bot = at(x0, y1, k) * (1.0 - fx) + at(x1, y1, k) * fx;
                    top * (1.0 - fy) + bot * fy - 128.0
                };
                [y, lerp(0), lerp(1)]
            }
            Kind::Packed { r, g, b, bpp } => {
                let (x0, y0) = self.box_origin(u, v, n);
                let (mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32);
                for y in y0..y0 + n {
                    let row = &self.img.data[y * self.img.stride + x0 * bpp..];
                    for x in 0..n {
                        let p = &row[x * bpp..];
                        sr += p[r] as u32;
                        sg += p[g] as u32;
                        sb += p[b] as u32;
                    }
                }
                let k = 1.0 / (n * n) as f32;
                let (r, g, b) = (sr as f32 * k, sg as f32 * k, sb as f32 * k);
                [
                    0.299 * r + 0.587 * g + 0.114 * b,
                    -0.168_736 * r - 0.331_264 * g + 0.5 * b,
                    0.5 * r - 0.418_688 * g - 0.081_312 * b,
                ]
            }
        }
    }

    /// Box-downsampled luma plane (`factor x factor` averaging).
    pub fn downsample(&self, factor: usize) -> (Vec<u8>, usize, usize) {
        use rayon::prelude::*;
        let (dw, dh) = (self.width / factor, self.height / factor);
        let mut out = vec![0u8; dw * dh];
        if dw == 0 || dh == 0 {
            return (out, dw, dh);
        }
        let area = (factor * factor) as u32;
        out.par_chunks_mut(dw).enumerate().for_each(|(dy, row)| {
            for (dx, o) in row.iter_mut().enumerate() {
                let mut s = 0u32;
                for y in dy * factor..(dy + 1) * factor {
                    for x in dx * factor..(dx + 1) * factor {
                        s += self.luma(x, y) as u32;
                    }
                }
                *o = ((s + area / 2) / area) as u8;
            }
        });
        (out, dw, dh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photon_codec::OwnedImage;

    #[test]
    fn packed_and_nv12_agree_on_flat_colours() {
        // BT.601 full-range encode of pure red: Y=76, Cb=85, Cr=255
        let mut rgb = OwnedImage::new_packed(8, 8, PixelFormat::Rgb8);
        for p in rgb.data.chunks_exact_mut(3) {
            p.copy_from_slice(&[255, 0, 0]);
        }
        let a = Sampler::new(&rgb.view()).ycc(4.0, 4.0, 2);
        let mut nv = OwnedImage::new_nv12(8, 8, true);
        nv.data.fill(76);
        for p in nv.chroma.chunks_exact_mut(2) {
            p.copy_from_slice(&[85, 255]);
        }
        let b = Sampler::new(&nv.view()).ycc(4.0, 4.0, 2);
        for k in 0..3 {
            assert!((a[k] - b[k]).abs() < 1.5, "channel {k}: {} vs {}", a[k], b[k]);
        }
    }

    #[test]
    fn box_sampling_is_centred_and_clamped() {
        let mut g = OwnedImage::new_packed(6, 4, PixelFormat::Gray8);
        for (i, p) in g.data.iter_mut().enumerate() {
            *p = (i % 6) as u8 * 10;
        }
        let s = Sampler::new(&g.view());
        assert_eq!(s.luma_box(2.5, 1.5, 1), 20.0);
        assert_eq!(s.luma_box(3.0, 2.0, 2), 25.0);
        assert_eq!(s.luma_box(-5.0, -5.0, 2), 5.0);
        assert_eq!(s.luma_box(99.0, 99.0, 1), 50.0);
        let (d, dw, dh) = s.downsample(2);
        assert_eq!((dw, dh), (3, 2));
        assert_eq!(d[0], 5);
    }
}
