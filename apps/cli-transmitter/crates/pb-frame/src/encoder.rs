//! Rendering tile slots into a grid of modules. Port of
//! `photon_codec::encoder`, painting one palette index per module instead of
//! `module_px x module_px` pixels: module `(x, y)` here is pixel
//! `(x * module_px, y * module_px)` of the reference frame, and the layout is
//! only accepted if every module of the reference frame is a single colour.

use crate::layout::{filler_symbol, pilot_symbol, FrameLayout, LayoutError};
use pb_base::protocol::{geometry as g, whiten, DESCRIPTOR_CODED_LEN, DESCRIPTOR_LEN, DESCRIPTOR_PARITY};
use pb_base::rs::ReedSolomon;
use pb_base::tile::TileFec;

/// Frame size in modules.
pub const MODULES_X: usize = g::MODULES_X as usize;
pub const MODULES_Y: usize = g::MODULES_Y as usize;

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

struct Canvas<'a> {
    buf: &'a mut [u8],
}

impl Canvas<'_> {
    /// Fill a rectangle given in modules.
    fn rect(&mut self, x: u32, y: u32, w: u32, h: u32, v: u8) {
        for yy in y as usize..(y + h) as usize {
            self.buf[yy * MODULES_X + x as usize..yy * MODULES_X + (x + w) as usize].fill(v);
        }
    }
}

/// Renders frames for one layout. All tables are built once up front.
pub struct FrameEncoder {
    fec: TileFec,
    /// Static part of the frame (finders, strips, descriptor, fiducials,
    /// pilots, filler cells), one palette index per module.
    template: Vec<u8>,
    /// RGB of every palette index. Symbol `s` of the modulation is index `s`.
    palette: Vec<[u8; 3]>,
    /// Per tile: module index (`y * 320 + x`) of the top-left module of every
    /// used data cell, in bit-stream order.
    data_pos: Vec<Vec<u32>>,
    /// Data cell side in modules (1 for the terminal profile).
    cell_modules: usize,
    bits_per_cell: u32,
    tile_coded_len: usize,
    slot_len: usize,
}

impl FrameEncoder {
    pub fn new(layout: &FrameLayout) -> Result<FrameEncoder, LayoutError> {
        let modu = layout.desc.modulation;
        let m = layout.m;
        let cell = layout.cell;
        let fpx = layout.fid_cells * cell;
        // Everything the reference paints must start and end on a module
        // boundary, otherwise a module would not be one colour.
        if cell % m != 0 || layout.grid_x0 % m != 0 || layout.grid_y0 % m != 0 || (fpx / 4) % m != 0 || (fpx / 2) % m != 0 {
            return Err(LayoutError::NotModuleAligned);
        }
        let cm = cell / m;

        // palette: the modulation's symbols, plus black and white for the
        // structural parts if the modulation does not contain them
        let mut palette: Vec<[u8; 3]> = (0..modu.palette_size() as u8).map(|s| modu.color(s)).collect();
        let msize = palette.len();
        let mut index_of = |rgb: [u8; 3]| -> u8 {
            match palette.iter().position(|c| *c == rgb) {
                Some(i) => i as u8,
                None => {
                    palette.push(rgb);
                    (palette.len() - 1) as u8
                }
            }
        };
        let black = index_of([0, 0, 0]);
        let white = index_of([255, 255, 255]);

        let (w, h) = (g::MODULES_X, g::MODULES_Y);
        let mut template = vec![black; MODULES_X * MODULES_Y];
        let mut cv = Canvas { buf: &mut template };

        // finder patterns: light 9x9 box, dark 7x7, light 5x5, dark 3x3
        let fb = g::FINDER_BOX;
        for (fx, fy) in [(0, 0), (w - fb, 0), (w - fb, h - fb), (0, h - fb)] {
            cv.rect(fx, fy, fb, fb, white);
            cv.rect(fx + 1, fy + 1, 7, 7, black);
            cv.rect(fx + 2, fy + 2, 5, 5, white);
            cv.rect(fx + 3, fy + 3, 3, 3, black);
        }

        // descriptor, two copies of 4 x 64 one-module binary cells
        let coded = coded_descriptor(layout);
        for (ox, oy) in [(g::DESC_TOP_X, g::DESC_TOP_Y), (g::DESC_BOT_X, g::DESC_BOT_Y)] {
            for bit in 0..(g::DESC_COLS * g::DESC_ROWS) {
                let v = (coded[(bit / 8) as usize] >> (7 - bit % 8)) & 1;
                let (c, r) = (bit % g::DESC_COLS, bit / g::DESC_COLS);
                cv.rect(ox + c, oy + r, 1, 1, if v == 1 { white } else { black });
            }
        }

        // fiducials: light square with a dark core of half the side
        let (gx, gy) = (layout.grid_x0 / m, layout.grid_y0 / m);
        let fm = fpx / m;
        for &fy in &layout.fid_y {
            for &fx in &layout.fid_x {
                let (x, y) = (gx + fx * cm, gy + fy * cm);
                cv.rect(x, y, fm, fm, white);
                cv.rect(x + fpx / 4 / m, y + fpx / 4 / m, fpx / 2 / m, fpx / 2 / m, black);
            }
        }

        // pilots and filler cells (data cells are overwritten every frame)
        let mut data_pos = Vec::with_capacity(layout.tiles.len());
        for (ti, t) in layout.tiles.iter().enumerate() {
            for (k, &ci) in t.pilot_cells.iter().enumerate() {
                let (c, r) = (ci % layout.cols, ci / layout.cols);
                cv.rect(gx + c * cm, gy + r * cm, cm, cm, pilot_symbol(ti, k, msize));
            }
            for &ci in &t.data_cells[layout.tile_cells_used..] {
                let (c, r) = (ci % layout.cols, ci / layout.cols);
                cv.rect(gx + c * cm, gy + r * cm, cm, cm, filler_symbol(ci, msize));
            }
            data_pos.push(
                t.data_cells[..layout.tile_cells_used]
                    .iter()
                    .map(|&ci| {
                        let (c, r) = (ci % layout.cols, ci / layout.cols);
                        (gy + r * cm) * g::MODULES_X + gx + c * cm
                    })
                    .collect(),
            );
        }

        Ok(FrameEncoder {
            fec: layout.tile_fec(),
            template,
            palette,
            data_pos,
            cell_modules: cm as usize,
            bits_per_cell: layout.bits_per_cell,
            tile_coded_len: layout.tile_coded_len,
            slot_len: layout.slot_len,
        })
    }

    pub fn palette(&self) -> &[[u8; 3]] {
        &self.palette
    }

    /// The static part of every frame, one palette index per module.
    pub fn template(&self) -> &[u8] {
        &self.template
    }

    /// Bytes expected by [`encode_tiles`](Self::encode_tiles): one slot per tile.
    pub fn capacity(&self) -> usize {
        self.slot_len * self.data_pos.len()
    }

    /// Bytes produced by [`encode_tiles`](Self::encode_tiles).
    pub fn coded_capacity(&self) -> usize {
        self.tile_coded_len * self.data_pos.len()
    }

    /// Channel-coded (RS-encoded, whitened) bytes of tile `tile` for `slot`.
    pub fn coded_tile(&self, tile: usize, slot: &[u8], out: &mut [u8]) {
        self.fec.encode(slot, out);
        whiten(out, tile as u16);
    }

    /// Channel-code every tile of a frame: `slots` (`capacity()` bytes) into
    /// `coded` (`coded_capacity()` bytes).
    pub fn encode_tiles(&self, slots: &[u8], coded: &mut [u8]) {
        assert_eq!(slots.len(), self.capacity());
        assert_eq!(coded.len(), self.coded_capacity());
        for (ti, (out, slot)) in coded.chunks_exact_mut(self.tile_coded_len).zip(slots.chunks_exact(self.slot_len)).enumerate() {
            self.coded_tile(ti, slot, out);
        }
    }

    /// Paint channel-coded tiles into `cells` (`320 * 180` palette indices).
    pub fn paint(&self, coded: &[u8], cells: &mut [u8]) {
        assert_eq!(coded.len(), self.coded_capacity());
        assert_eq!(cells.len(), self.template.len());
        cells.copy_from_slice(&self.template);
        let cm = self.cell_modules;
        let bpc = self.bits_per_cell;
        let mask = (1u32 << bpc) - 1;
        for (positions, coded) in self.data_pos.iter().zip(coded.chunks_exact(self.tile_coded_len)) {
            let mut acc: u32 = 0;
            let mut nbits: u32 = 0;
            let mut next = 0usize;
            for &pos in positions {
                while nbits < bpc {
                    let b = if next < coded.len() { coded[next] } else { 0 };
                    next += 1;
                    acc = (acc << 8) | b as u32;
                    nbits += 8;
                }
                let sym = ((acc >> (nbits - bpc)) & mask) as u8;
                nbits -= bpc;
                let pos = pos as usize;
                if cm == 1 {
                    cells[pos] = sym;
                } else {
                    for dy in 0..cm {
                        cells[pos + dy * MODULES_X..pos + dy * MODULES_X + cm].fill(sym);
                    }
                }
            }
        }
    }
}
