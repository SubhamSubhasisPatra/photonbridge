//! Deterministic frame geometry.
//!
//! Everything here is a pure function of the [`FrameDescriptor`], so the
//! transmitter and the receiver always derive bit-identical layouts.
//!
//! ```text
//!  +----+--------------------------------------------------+----+
//!  | F  |  descriptor (top copy)                top strip  | F  |  9 modules
//!  +----+--------------------------------------------------+----+
//!  | o     o     o     o     o     o     o     o     o     o    |
//!  |   tile 0      |   tile 1      |   tile 2      |   tile 3   |
//!  | o     o     o     o     o     o     o     o     o     o    |  cell grid
//!  |   tile 4      |    ...                                     |  (data, pilots,
//!  | o     o     o     o     o     o     o     o     o     o    |   fiducials "o")
//!  +----+--------------------------------------------------+----+
//!  | F  |  bottom strip             descriptor (bottom copy)| F  |  9 modules
//!  +----+--------------------------------------------------+----+
//!        F = finder pattern, 320 x 180 modules overall
//! ```

use photon_fec::{fountain::symbol_size_for, TileFec};
use photon_protocol::{geometry as g, FrameDescriptor, PACKET_OVERHEAD};
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum LayoutError {
    #[error("invalid descriptor: {0}")]
    Descriptor(String),
    #[error("cell grid too small for this configuration")]
    TooSmall,
    #[error("tiles are too small to carry a packet with the chosen parity")]
    TileCapacity,
}

/// One tile: an independently decodable rectangle of the cell grid.
#[derive(Debug, Clone)]
pub struct Tile {
    /// Cell-grid rectangle `[c0, c1) x [r0, r1)`.
    pub rect: (u32, u32, u32, u32),
    /// Cell indices (`r * cols + c`) of the pilot cells, in pilot order.
    pub pilot_cells: Vec<u32>,
    /// Cell indices of the data cells, in bit-stream order.
    pub data_cells: Vec<u32>,
}

#[derive(Debug)]
pub struct FrameLayout {
    pub desc: FrameDescriptor,
    /// Active region size in physical pixels.
    pub width: u32,
    pub height: u32,
    /// Module side in pixels.
    pub m: u32,
    /// Data cell side in pixels.
    pub cell: u32,
    pub cols: u32,
    pub rows: u32,
    /// Pixel position of the top-left corner of the cell grid.
    pub grid_x0: u32,
    pub grid_y0: u32,
    /// Fiducial side in cells.
    pub fid_cells: u32,
    /// Lattice node positions: first cell column/row of each fiducial.
    pub fid_x: Vec<u32>,
    pub fid_y: Vec<u32>,
    pub tiles: Vec<Tile>,
    pub bits_per_cell: u32,
    /// Bytes of channel-coded data per tile.
    pub tile_coded_len: usize,
    /// Data cells actually consumed per tile for `tile_coded_len` bytes.
    pub tile_cells_used: usize,
    /// Bytes per tile after removing inner-code parity (the "slot").
    pub slot_len: usize,
    /// RaptorQ symbol size carried by one tile packet.
    pub symbol_size: usize,
}

/// Fiducial side in cells for a given cell size (always >= 12 pixels wide and
/// divisible into quarter-size dark core / light ring bands).
pub fn fiducial_cells(cell_px: u32) -> u32 {
    match cell_px {
        1 => 12,
        2 => 6,
        _ => 4,
    }
}

/// Symbol shown in pilot `k` of tile `t` for a palette of `m` symbols.
#[inline]
pub fn pilot_symbol(tile: usize, k: usize, m: usize) -> u8 {
    ((k * 5 + tile * 3 + (k / m) * 7) % m) as u8
}

/// Symbol shown in an unused ("filler") cell.
#[inline]
pub fn filler_symbol(cell_index: u32, m: usize) -> u8 {
    ((cell_index as u64).wrapping_mul(0x9E37_79B9).wrapping_shr(7) % m as u64) as u8
}

fn lattice(extent: u32, fid: u32, spacing: u32) -> Vec<u32> {
    let span = extent - fid;
    let n = ((span as f32 / spacing as f32).round() as u32).max(1) + 1;
    (0..n).map(|i| ((i as u64 * span as u64 + (n as u64 - 1) / 2) / (n as u64 - 1)) as u32).collect()
}

impl FrameLayout {
    pub fn new(desc: FrameDescriptor) -> Result<FrameLayout, LayoutError> {
        desc.validate().map_err(|e| LayoutError::Descriptor(e.to_string()))?;
        let m = desc.module_px as u32;
        let cell = desc.cell_px as u32;
        let width = g::MODULES_X * m;
        let height = g::MODULES_Y * m;
        let strip = g::STRIP * m;
        let cols = width / cell;
        let rows = (height - 2 * strip) / cell;
        let fid = fiducial_cells(cell);
        let spacing = desc.fid_spacing as u32;
        if cols < 2 * fid + 8 || rows < 2 * fid + 8 || spacing < fid * 2 {
            return Err(LayoutError::TooSmall);
        }
        let grid_x0 = (width - cols * cell) / 2;
        let grid_y0 = strip + (height - 2 * strip - rows * cell) / 2;
        let fid_x = lattice(cols, fid, spacing);
        let fid_y = lattice(rows, fid, spacing);

        // mark fiducial cells
        let mut is_fid = vec![false; (cols * rows) as usize];
        for &fy in &fid_y {
            for &fx in &fid_x {
                for r in fy..fy + fid {
                    for c in fx..fx + fid {
                        is_fid[(r * cols + c) as usize] = true;
                    }
                }
            }
        }

        let (tx, ty) = (desc.tiles_x as u32, desc.tiles_y as u32);
        if tx > cols / 8 || ty > rows / 8 {
            return Err(LayoutError::TooSmall);
        }
        let pilots = desc.pilots_per_tile as usize;
        let mut tiles = Vec::with_capacity((tx * ty) as usize);
        for j in 0..ty {
            let (r0, r1) = (j * rows / ty, (j + 1) * rows / ty);
            for i in 0..tx {
                let (c0, c1) = (i * cols / tx, (i + 1) * cols / tx);
                let mut usable = Vec::with_capacity(((r1 - r0) * (c1 - c0)) as usize);
                for r in r0..r1 {
                    for c in c0..c1 {
                        let idx = r * cols + c;
                        if !is_fid[idx as usize] {
                            usable.push(idx);
                        }
                    }
                }
                if usable.len() <= pilots * 2 {
                    return Err(LayoutError::TileCapacity);
                }
                // pilots are spread evenly through the tile
                let mut pilot_cells = Vec::with_capacity(pilots);
                let mut is_pilot = vec![false; usable.len()];
                for k in 0..pilots {
                    let pos = ((2 * k + 1) * usable.len()) / (2 * pilots);
                    is_pilot[pos] = true;
                    pilot_cells.push(usable[pos]);
                }
                let data_cells: Vec<u32> =
                    usable.iter().zip(&is_pilot).filter(|(_, &p)| !p).map(|(&c, _)| c).collect();
                tiles.push(Tile { rect: (c0, r0, c1, r1), pilot_cells, data_cells });
            }
        }

        let bits_per_cell = desc.modulation.bits_per_cell();
        let min_cells = tiles.iter().map(|t| t.data_cells.len()).min().unwrap();
        let tile_coded_len = min_cells * bits_per_cell as usize / 8;
        let fec = TileFec::new(tile_coded_len, desc.rs_parity as usize).ok_or(LayoutError::TileCapacity)?;
        let slot_len = fec.data_len();
        if slot_len < PACKET_OVERHEAD + 8 {
            return Err(LayoutError::TileCapacity);
        }
        let symbol_size = symbol_size_for(slot_len - PACKET_OVERHEAD);
        if symbol_size == 0 {
            return Err(LayoutError::TileCapacity);
        }
        let tile_cells_used = (tile_coded_len * 8).div_ceil(bits_per_cell as usize);
        Ok(FrameLayout {
            desc,
            width,
            height,
            m,
            cell,
            cols,
            rows,
            grid_x0,
            grid_y0,
            fid_cells: fid,
            fid_x,
            fid_y,
            tiles,
            bits_per_cell,
            tile_coded_len,
            tile_cells_used,
            slot_len,
            symbol_size,
        })
    }

    /// A fresh inner-code instance for this layout.
    pub fn tile_fec(&self) -> TileFec {
        TileFec::new(self.tile_coded_len, self.desc.rs_parity as usize).expect("validated in new()")
    }

    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    /// Length of the meaningful part of a slot: header + symbol + CRC.
    pub fn packet_len(&self) -> usize {
        PACKET_OVERHEAD + self.symbol_size
    }

    /// Total cells in the grid.
    pub fn cell_count(&self) -> usize {
        (self.cols * self.rows) as usize
    }

    /// Centre of cell (`c`, `r`) in region pixel coordinates.
    #[inline]
    pub fn cell_center_px(&self, c: f32, r: f32) -> (f32, f32) {
        (
            self.grid_x0 as f32 + (c + 0.5) * self.cell as f32,
            self.grid_y0 as f32 + (r + 0.5) * self.cell as f32,
        )
    }

    /// Fraction of all displayed pixels that carry payload cells.
    pub fn data_area_fraction(&self) -> f64 {
        let cells = self.tile_cells_used * self.tiles.len();
        (cells as f64 * (self.cell * self.cell) as f64) / (self.width as f64 * self.height as f64)
    }

    /// Raw optical bits per frame (all data cells, before any coding).
    pub fn raw_bits_per_frame(&self) -> usize {
        self.tile_cells_used * self.tiles.len() * self.bits_per_cell as usize
    }

    /// Fountain-symbol payload bytes per frame (after RS, header and CRC).
    pub fn payload_bytes_per_frame(&self) -> usize {
        self.symbol_size * self.tiles.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photon_protocol::Modulation;

    fn desc(cell: u8, modu: Modulation) -> FrameDescriptor {
        crate::profile::Profile::custom(6, cell, modu, 32).descriptor()
    }

    #[test]
    fn cells_are_partitioned_exactly_once() {
        for cell in [2u8, 3, 4, 6] {
            let l = FrameLayout::new(desc(cell, Modulation::Rgb8)).unwrap();
            let mut seen = vec![0u8; l.cell_count()];
            for t in &l.tiles {
                for &c in t.pilot_cells.iter().chain(&t.data_cells) {
                    seen[c as usize] += 1;
                }
            }
            let mut fid = 0usize;
            for &fy in &l.fid_y {
                for &fx in &l.fid_x {
                    for r in fy..fy + l.fid_cells {
                        for c in fx..fx + l.fid_cells {
                            assert_eq!(seen[(r * l.cols + c) as usize], 0, "fiducial cell reused");
                            seen[(r * l.cols + c) as usize] = 1;
                            fid += 1;
                        }
                    }
                }
            }
            assert!(seen.iter().all(|&s| s == 1), "cell {cell}: grid not exactly partitioned");
            assert!(fid * 20 < l.cell_count(), "fiducials must stay under 5% of the grid");
            assert_eq!(*l.fid_x.last().unwrap() + l.fid_cells, l.cols);
            assert_eq!(*l.fid_y.last().unwrap() + l.fid_cells, l.rows);
        }
    }

    #[test]
    fn capacities_are_consistent() {
        let l = FrameLayout::new(desc(3, Modulation::Rgb8)).unwrap();
        assert_eq!((l.width, l.height), (1920, 1080));
        assert_eq!((l.cols, l.rows), (640, 324));
        assert!(l.tile_cells_used <= l.tiles.iter().map(|t| t.data_cells.len()).min().unwrap());
        assert_eq!(l.symbol_size % 8, 0);
        assert!(l.packet_len() <= l.slot_len);
        assert!(l.slot_len < l.tile_coded_len);
        // 3 bits per 3x3-pixel cell on 90% of the screen: ~0.6 Mbit raw per frame
        assert!(l.raw_bits_per_frame() > 550_000 && l.raw_bits_per_frame() < 625_000);
    }

    #[test]
    fn pilots_cover_the_whole_palette() {
        for modu in Modulation::ALL {
            let l = FrameLayout::new(desc(3, modu)).unwrap();
            let m = modu.palette_size();
            let mut count = vec![0usize; m];
            for (ti, t) in l.tiles.iter().enumerate() {
                for k in 0..t.pilot_cells.len() {
                    count[pilot_symbol(ti, k, m) as usize] += 1;
                }
            }
            let (lo, hi) = (count.iter().min().unwrap(), count.iter().max().unwrap());
            assert!(*lo >= 16, "{modu:?}: every symbol needs enough pilots ({lo})");
            assert!(hi - lo <= hi / 4 + 2, "{modu:?}: pilots unbalanced {lo}..{hi}");
        }
    }
}
