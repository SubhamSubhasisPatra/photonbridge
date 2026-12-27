//! Borrowed and owned image views.

/// Pixel layout of an [`ImageFrame`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    /// 8-bit luminance.
    Gray8,
    /// Packed R,G,B.
    Rgb8,
    /// Packed R,G,B,A.
    Rgba8,
    /// Packed B,G,R,A (CoreVideo `32BGRA`).
    Bgra8,
    /// Bi-planar 4:2:0: full-resolution Y plane + half-resolution interleaved
    /// CbCr plane (CoreVideo `420YpCbCr8BiPlanar{Full,Video}Range`).
    Nv12 { full_range: bool },
}

impl PixelFormat {
    pub fn bytes_per_pixel(self) -> usize {
        match self {
            PixelFormat::Gray8 | PixelFormat::Nv12 { .. } => 1,
            PixelFormat::Rgb8 => 3,
            PixelFormat::Rgba8 | PixelFormat::Bgra8 => 4,
        }
    }
}

/// A borrowed view of a camera (or synthetic) image. No pixels are copied:
/// the decoder samples straight out of the capture buffer.
#[derive(Clone, Copy)]
pub struct ImageFrame<'a> {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    /// Primary plane (Y for NV12).
    pub data: &'a [u8],
    /// Bytes per row of the primary plane.
    pub stride: usize,
    /// CbCr plane for NV12, empty otherwise.
    pub chroma: &'a [u8],
    pub chroma_stride: usize,
}

impl<'a> ImageFrame<'a> {
    pub fn packed(width: u32, height: u32, format: PixelFormat, data: &'a [u8], stride: usize) -> Option<Self> {
        if matches!(format, PixelFormat::Nv12 { .. }) || width == 0 || height == 0 {
            return None;
        }
        let need = stride.checked_mul(height as usize - 1)?.checked_add(width as usize * format.bytes_per_pixel())?;
        if stride < width as usize * format.bytes_per_pixel() || data.len() < need {
            return None;
        }
        Some(ImageFrame { width, height, format, data, stride, chroma: &[], chroma_stride: 0 })
    }

    pub fn nv12(
        width: u32,
        height: u32,
        full_range: bool,
        y: &'a [u8],
        y_stride: usize,
        cbcr: &'a [u8],
        cbcr_stride: usize,
    ) -> Option<Self> {
        if width < 2 || height < 2 {
            return None;
        }
        let (w, h) = (width as usize, height as usize);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        if y_stride < w || cbcr_stride < cw * 2 {
            return None;
        }
        if y.len() < y_stride * (h - 1) + w || cbcr.len() < cbcr_stride * (ch - 1) + cw * 2 {
            return None;
        }
        Some(ImageFrame {
            width,
            height,
            format: PixelFormat::Nv12 { full_range },
            data: y,
            stride: y_stride,
            chroma: cbcr,
            chroma_stride: cbcr_stride,
        })
    }
}

/// An owned image, used by the simulator and by tests.
#[derive(Clone)]
pub struct OwnedImage {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub data: Vec<u8>,
    pub stride: usize,
    pub chroma: Vec<u8>,
    pub chroma_stride: usize,
}

impl OwnedImage {
    pub fn new_packed(width: u32, height: u32, format: PixelFormat) -> OwnedImage {
        let stride = width as usize * format.bytes_per_pixel();
        OwnedImage {
            width,
            height,
            format,
            data: vec![0; stride * height as usize],
            stride,
            chroma: Vec::new(),
            chroma_stride: 0,
        }
    }

    pub fn new_nv12(width: u32, height: u32, full_range: bool) -> OwnedImage {
        let (w, h) = (width as usize, height as usize);
        let cs = w.div_ceil(2) * 2;
        OwnedImage {
            width,
            height,
            format: PixelFormat::Nv12 { full_range },
            data: vec![0; w * h],
            stride: w,
            chroma: vec![128; cs * h.div_ceil(2)],
            chroma_stride: cs,
        }
    }

    pub fn view(&self) -> ImageFrame<'_> {
        ImageFrame {
            width: self.width,
            height: self.height,
            format: self.format,
            data: &self.data,
            stride: self.stride,
            chroma: &self.chroma,
            chroma_stride: self.chroma_stride,
        }
    }
}
