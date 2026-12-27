//! Rendering tile slots into displayable pixels.

use crate::layout::{filler_symbol, pilot_symbol, FrameLayout};
use crate::{CodecError, OpticalFrame};
use photon_fec::{ReedSolomon, TileFec};
use photon_protocol::{geometry as g, whiten, DESCRIPTOR_CODED_LEN, DESCRIPTOR_LEN, DESCRIPTOR_PARITY};
use std::sync::Arc;

/// Channel order of the 32-bit output pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelOrder {
    Rgba,
    Bgra,
}

/// Renders frames for one layout. All buffers are allocated once up front;
/// [`render`](FrameEncoder::render) performs no allocation.
pub struct FrameEncoder {
    layout: Arc<FrameLayout>,
    fec: TileFec,
    /// Static part of the frame (finders, strips, descriptor, fiducials,
    /// pilots, filler cells), tightly packed 4 bytes per pixel.
    template: Vec<u8>,
    /// Packed 4-byte pixel per palette symbol.
    palette: Vec<[u8; 4]>,
}

/// The 32 descriptor bytes (descriptor + Reed-Solomon parity) shown in the
/// service strips.
pub fn coded_descriptor(layout: &FrameLayout) -> [u8; DESCRIPTOR_CODED_LEN] {
    let mut out = [0u8; DESCRIPTOR_CODED_LEN];
    out[..DESCRIPTOR_LEN].copy_from_slice(&layout.desc.to_bytes());
    let rs = ReedSolomon::new(DESCRIPTOR_PARITY);
    let (d, p) = out.split_at_mut(DESCRIPTOR_LEN);
    rs.encode(d, p);
    out
}

fn pack(rgb: [u8; 3], order: PixelOrder) -> [u8; 4] {
    match order {
        PixelOrder::Rgba => [rgb[0], rgb[1], rgb[2], 255],
        PixelOrder::Bgra => [rgb[2], rgb[1], rgb[0], 255],
    }
}

struct Canvas<'a> {
    buf: &'a mut [u8],
    width: usize,
}

impl Canvas<'_> {
    fn rect(&mut self, x: u32, y: u32, w: u32, h: u32, px: [u8; 4]) {
        for yy in y as usize..(y + h) as usize {
            let row = &mut self.buf[(yy * self.width + x as usize) * 4..(yy * self.width + (x + w) as usize) * 4];
            for p in row.chunks_exact_mut(4) {
                p.copy_from_slice(&px);
            }
        }
    }
}

impl FrameEncoder {
    pub fn new(layout: Arc<FrameLayout>, order: PixelOrder) -> FrameEncoder {
        let modu = layout.desc.modulation;
        let palette: Vec<[u8; 4]> = (0..modu.palette_size() as u8).map(|s| pack(modu.color(s), order)).collect();
        let (w, h, m) = (layout.width, layout.height, layout.m);
        let black = pack([0, 0, 0], order);
        let white = pack([255, 255, 255], order);
        let mut template = vec![0u8; (w * h * 4) as usize];
        let mut cv = Canvas { buf: &mut template, width: w as usize };
        cv.rect(0, 0, w, h, black);

        // finder patterns: light 9x9 box, dark 7x7, light 5x5, dark 3x3
        let fb = g::FINDER_BOX * m;
        for (fx, fy) in [(0, 0), (w - fb, 0), (w - fb, h - fb), (0, h - fb)] {
            cv.rect(fx, fy, fb, fb, white);
            cv.rect(fx + m, fy + m, 7 * m, 7 * m, black);
            cv.rect(fx + 2 * m, fy + 2 * m, 5 * m, 5 * m, white);
            cv.rect(fx + 3 * m, fy + 3 * m, 3 * m, 3 * m, black);
        }

        // descriptor, two copies of 4 x 64 one-module binary cells
        let coded = coded_descriptor(&layout);
        for (ox, oy) in [(g::DESC_TOP_X, g::DESC_TOP_Y), (g::DESC_BOT_X, g::DESC_BOT_Y)] {
            for bit in 0..(g::DESC_COLS * g::DESC_ROWS) {
                let v = (coded[(bit / 8) as usize] >> (7 - bit % 8)) & 1;
                let (c, r) = (bit % g::DESC_COLS, bit / g::DESC_COLS);
                cv.rect((ox + c) * m, (oy + r) * m, m, m, if v == 1 { white } else { black });
            }
        }

        // fiducials: light square with a dark core of half the side
        let cell = layout.cell;
        let fpx = layout.fid_cells * cell;
        for &fy in &layout.fid_y {
            for &fx in &layout.fid_x {
                let (x, y) = (layout.grid_x0 + fx * cell, layout.grid_y0 + fy * cell);
                cv.rect(x, y, fpx, fpx, white);
                cv.rect(x + fpx / 4, y + fpx / 4, fpx / 2, fpx / 2, black);
            }
        }

        // pilots and filler cells (data cells are overwritten every frame)
        let msize = palette.len();
        for (ti, t) in layout.tiles.iter().enumerate() {
            for (k, &ci) in t.pilot_cells.iter().enumerate() {
                let (c, r) = (ci % layout.cols, ci / layout.cols);
                let px = palette[pilot_symbol(ti, k, msize) as usize];
                cv.rect(layout.grid_x0 + c * cell, layout.grid_y0 + r * cell, cell, cell, px);
            }
            for &ci in &t.data_cells[layout.tile_cells_used..] {
                let (c, r) = (ci % layout.cols, ci / layout.cols);
                let px = palette[filler_symbol(ci, msize) as usize];
                cv.rect(layout.grid_x0 + c * cell, layout.grid_y0 + r * cell, cell, cell, px);
            }
        }

        let fec = layout.tile_fec();
        FrameEncoder { layout, fec, template, palette }
    }

    pub fn layout(&self) -> &Arc<FrameLayout> {
        &self.layout
    }

    /// Bytes expected by [`render`](Self::render): one slot per tile.
    pub fn capacity(&self) -> usize {
        self.layout.slot_len * self.layout.tiles.len()
    }

    /// Channel-coded (RS-encoded, whitened) bytes of tile `tile` for `slot`.
    /// Exposed so that tests and benchmarks can compute pre-FEC error rates.
    pub fn coded_tile(&self, tile: usize, slot: &[u8], out: &mut [u8]) {
        self.fec.encode(slot, out);
        whiten(out, tile as u16);
    }

    /// Channel-code every tile of a frame: `slots` (`capacity()` bytes) into
    /// `coded` (`tiles * tile_coded_len` bytes). Tiles are coded in parallel.
    pub fn encode_tiles(&self, slots: &[u8], coded: &mut [u8]) -> Result<(), CodecError> {
        use rayon::prelude::*;
        let l = &*self.layout;
        if slots.len() != self.capacity() {
            return Err(CodecError::PayloadSize { got: slots.len(), want: self.capacity() });
        }
        assert_eq!(coded.len(), l.tile_coded_len * l.tiles.len());
        coded
            .par_chunks_exact_mut(l.tile_coded_len)
            .zip(slots.par_chunks_exact(l.slot_len))
            .enumerate()
            .for_each(|(ti, (out, slot))| self.coded_tile(ti, slot, out));
        Ok(())
    }

    /// Paint channel-coded tiles (from [`encode_tiles`](Self::encode_tiles))
    /// into pixels. `out` receives `height` rows of `width * 4` bytes, each
    /// row starting `stride` bytes after the previous. No allocation.
    pub fn paint(&self, coded: &[u8], out: &mut [u8], stride: usize) {
        let l = &*self.layout;
        let (w, h) = (l.width as usize, l.height as usize);
        let row_bytes = w * 4;
        assert!(stride >= row_bytes && out.len() >= stride * (h - 1) + row_bytes, "output buffer too small");
        assert_eq!(coded.len(), l.tile_coded_len * l.tiles.len());
        if stride == row_bytes {
            out[..self.template.len()].copy_from_slice(&self.template);
        } else {
            for y in 0..h {
                out[y * stride..y * stride + row_bytes].copy_from_slice(&self.template[y * row_bytes..(y + 1) * row_bytes]);
            }
        }
        let cell = l.cell as usize;
        let bpc = l.bits_per_cell;
        let mask = (1u32 << bpc) - 1;
        for (tile, coded) in l.tiles.iter().zip(coded.chunks_exact(l.tile_coded_len)) {
            let mut acc: u32 = 0;
            let mut nbits: u32 = 0;
            let mut next = 0usize;
            for &ci in &tile.data_cells[..l.tile_cells_used] {
                while nbits < bpc {
                    let b = if next < coded.len() { coded[next] } else { 0 };
                    next += 1;
                    acc = (acc << 8) | b as u32;
                    nbits += 8;
                }
                let sym = (acc >> (nbits - bpc)) & mask;
                nbits -= bpc;
                let px = self.palette[sym as usize];
                let (c, r) = ((ci % l.cols) as usize, (ci / l.cols) as usize);
                let x = l.grid_x0 as usize + c * cell;
                let y = l.grid_y0 as usize + r * cell;
                for yy in y..y + cell {
                    let base = yy * stride + x * 4;
                    for p in out[base..base + cell * 4].chunks_exact_mut(4) {
                        p.copy_from_slice(&px);
                    }
                }
            }
        }
    }

    /// Render one frame.
    ///
    /// `slots` holds `capacity()` bytes; `out` receives `height` rows of
    /// `width * 4` bytes, each row starting `stride` bytes after the previous.
    pub fn render(&self, slots: &[u8], out: &mut [u8], stride: usize) -> Result<(), CodecError> {
        let l = &*self.layout;
        let mut coded = vec![0u8; l.tile_coded_len * l.tiles.len()];
        self.encode_tiles(slots, &mut coded)?;
        self.paint(&coded, out, stride);
        Ok(())
    }

    /// Convenience wrapper allocating a tightly packed frame.
    pub fn render_frame(&self, slots: &[u8]) -> Result<OpticalFrame, CodecError> {
        let l = &*self.layout;
        let mut rgba = vec![0u8; (l.width * l.height * 4) as usize];
        self.render(slots, &mut rgba, l.width as usize * 4)?;
        Ok(OpticalFrame { width: l.width, height: l.height, rgba })
    }
}
