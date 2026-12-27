//! Parameter presets.

use photon_protocol::{FrameDescriptor, Modulation};

/// A named operating point of the optical link.
///
/// The physical trade-off is always the same: smaller cells and more levels
/// carry more raw bits per frame but need a sharper, quieter camera image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile {
    pub module_px: u8,
    pub cell_px: u8,
    /// Cell side in twelfths of a module for profiles whose cells are tied to
    /// the frame rather than to the panel's pixels (16 = 4/3 module, 24 = 2
    /// modules). `0`: the cell is `cell_px` physical pixels on every display.
    pub cell_twelfths: u8,
    pub modulation: Modulation,
    pub rs_parity: u8,
    pub name: &'static str,
}

impl Profile {
    /// Black and white cells of 2 modules (12 px on a 1920x1080 frame). The
    /// "screen is small in the picture or out of focus" profile.
    pub const SAFE: Profile =
        Profile { module_px: 6, cell_px: 12, cell_twelfths: 24, modulation: Modulation::Binary, rs_parity: 32, name: "safe" };
    /// Black and white cells of 4/3 module (8 px on a 1920x1080 frame). The
    /// profile to start a first link with.
    pub const STURDY: Profile =
        Profile { module_px: 6, cell_px: 8, cell_twelfths: 16, modulation: Modulation::Binary, rs_parity: 32, name: "sturdy" };
    /// 4 px binary cells. The "it must just work" bring-up profile.
    pub const PROTOTYPE: Profile =
        Profile { module_px: 6, cell_px: 4, cell_twelfths: 0, modulation: Modulation::Binary, rs_parity: 32, name: "prototype" };
    /// 4 px cells, 8 colours.
    pub const ROBUST: Profile =
        Profile { module_px: 6, cell_px: 4, cell_twelfths: 0, modulation: Modulation::Rgb8, rs_parity: 32, name: "robust" };
    /// 3 px cells, 8 colours. Default.
    pub const BALANCED: Profile =
        Profile { module_px: 6, cell_px: 3, cell_twelfths: 0, modulation: Modulation::Rgb8, rs_parity: 32, name: "balanced" };
    /// 2 px cells, 8 colours.
    pub const FAST: Profile =
        Profile { module_px: 6, cell_px: 2, cell_twelfths: 0, modulation: Modulation::Rgb8, rs_parity: 32, name: "fast" };
    /// 3 px cells, 64 colours.
    pub const DENSE: Profile =
        Profile { module_px: 6, cell_px: 3, cell_twelfths: 0, modulation: Modulation::Rgb64, rs_parity: 48, name: "dense" };
    /// 2 px cells, 64 colours. Research setting; expect it to need ideal optics.
    pub const EXTREME: Profile =
        Profile { module_px: 6, cell_px: 2, cell_twelfths: 0, modulation: Modulation::Rgb64, rs_parity: 64, name: "extreme" };

    /// Every named profile, most robust first. This is the order the
    /// applications list them in; the name is the stable key, not the index.
    pub const ALL: [Profile; 8] =
        [Self::SAFE, Self::STURDY, Self::PROTOTYPE, Self::ROBUST, Self::BALANCED, Self::FAST, Self::DENSE, Self::EXTREME];

    pub fn by_name(name: &str) -> Option<Profile> {
        Self::ALL.iter().copied().find(|p| p.name.eq_ignore_ascii_case(name))
    }

    pub fn custom(module_px: u8, cell_px: u8, modulation: Modulation, rs_parity: u8) -> Profile {
        Profile { module_px, cell_px, cell_twelfths: 0, modulation, rs_parity, name: "custom" }
    }

    /// Largest module size whose 320k x 180k region fits a `width x height`
    /// pixel display (or display sub-region).
    pub fn module_px_for(width: u32, height: u32) -> u8 {
        (width / 320).min(height / 180).min(64) as u8
    }

    /// Cell side in pixels of a cell of `twelfths / 12` modules on a frame
    /// with `module_px`-pixel modules: rounded *up*, so that the cell is never
    /// smaller relative to the frame than the profile promises, and kept
    /// within what a descriptor can express (2..=64 px).
    pub fn scaled_cell_px(twelfths: u8, module_px: u8) -> u8 {
        (twelfths as u32 * module_px as u32).div_ceil(12).clamp(2, 64) as u8
    }

    /// Same profile with another module size. Profiles with pixel-defined
    /// cells keep `cell_px`; `safe` and `sturdy` rescale their cells with the
    /// module. Prefer this over writing `module_px` directly.
    pub fn with_module_px(self, module_px: u8) -> Profile {
        let cell_px = if self.cell_twelfths == 0 { self.cell_px } else { Self::scaled_cell_px(self.cell_twelfths, module_px) };
        Profile { module_px, cell_px, ..self }
    }

    /// Same profile, rescaled for a display of `width x height` pixels. For
    /// the six pixel-cell profiles the cell size in *pixels* is kept:
    /// resolution buys more cells, not bigger ones. `safe` and `sturdy` keep
    /// their cell size in *modules* instead, so the frame looks the same on
    /// every display and through pixel replication.
    pub fn for_display(self, width: u32, height: u32) -> Profile {
        self.with_module_px(Self::module_px_for(width, height))
    }

    /// Cell side in modules.
    pub fn cell_modules(&self) -> f32 {
        self.cell_px as f32 / self.module_px.max(1) as f32
    }

    /// Expand into a full frame descriptor, choosing tile grid, fiducial
    /// spacing and pilot count automatically.
    pub fn descriptor(&self) -> FrameDescriptor {
        let m = self.module_px as u32;
        let cell = (self.cell_px as u32).max(1);
        let cols = 320 * m / cell;
        let rows = 162 * m / cell;
        let bits = self.modulation.bits_per_cell();
        let frame_bytes = (cols * rows * bits / 8) as f32;
        // Aim for ~2.2 kB tiles: small enough that a torn band only costs a
        // few of them, large enough that header overhead stays near 1%.
        let want = (frame_bytes / 2200.0).round().max(1.0);
        let tiles_x = if cols >= 600 { 4 } else if cols >= 200 { 2 } else { 1 };
        let max_ty = (rows / 16).max(1);
        let tiles_y = ((want / tiles_x as f32).round() as u32).clamp(1, max_ty.min(64));
        let fid_spacing = (96 / cell).clamp(24, 96);
        let pilots = (self.modulation.palette_size() * 2).max(32);
        FrameDescriptor {
            modulation: self.modulation,
            cell_px: self.cell_px,
            module_px: self.module_px,
            tiles_x: tiles_x as u8,
            tiles_y: tiles_y as u8,
            rs_parity: self.rs_parity,
            fid_spacing: fid_spacing as u8,
            pilots_per_tile: pilots as u16,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::FrameLayout;

    #[test]
    fn all_presets_build_for_common_displays() {
        for (w, h) in [(1920u32, 1080u32), (2560, 1440), (3840, 2160), (1280, 720), (3024, 1964)] {
            for p in Profile::ALL {
                let p = p.for_display(w, h);
                let l = FrameLayout::new(p.descriptor()).unwrap_or_else(|e| panic!("{} @ {w}x{h}: {e}", p.name));
                assert!(l.width <= w && l.height <= h);
                assert!(l.symbol_size >= 256, "{} @ {w}x{h}: symbol {}", p.name, l.symbol_size);
            }
        }
    }

    #[test]
    fn pixel_cell_profiles_keep_their_cell_size_on_every_display() {
        for p in Profile::ALL.into_iter().filter(|p| p.cell_twelfths == 0) {
            for (w, h) in [(1280u32, 720u32), (1920, 1080), (3024, 1964), (3840, 2160)] {
                let q = p.for_display(w, h);
                assert_eq!(q, Profile { module_px: Profile::module_px_for(w, h), ..p }, "{} @ {w}x{h}", p.name);
            }
        }
        assert_eq!(Profile::ALL.iter().filter(|p| p.cell_twelfths == 0).count(), 6);
    }

    #[test]
    fn named_profiles_are_listed_most_robust_first() {
        let names: Vec<&str> = Profile::ALL.iter().map(|p| p.name).collect();
        assert_eq!(names, ["safe", "sturdy", "prototype", "robust", "balanced", "fast", "dense", "extreme"]);
        for p in Profile::ALL {
            assert_eq!(Profile::by_name(p.name), Some(p));
            // the constants are the 1920x1080 instances
            assert_eq!(p.for_display(1920, 1080), p, "{}", p.name);
        }
    }

    #[test]
    fn scaling_profiles_keep_their_cell_size_in_modules() {
        for m in 2..=12u8 {
            let (w, h) = (320 * m as u32, 180 * m as u32);
            let safe = Profile::SAFE.for_display(w, h);
            let sturdy = Profile::STURDY.for_display(w, h);
            assert_eq!((safe.module_px, safe.cell_px), (m, 2 * m));
            // 4/3 module, rounded up to whole pixels: never below 4/3, never above 3/2
            assert_eq!(sturdy.module_px, m);
            assert_eq!(sturdy.cell_px as u32, (4 * m as u32).div_ceil(3));
            assert!(3 * sturdy.cell_px as u32 >= 4 * m as u32 && 2 * sturdy.cell_px as u32 <= 3 * m as u32, "module {m}: cell {}", sturdy.cell_px);
            for p in [safe, sturdy] {
                assert_eq!(p.modulation, Modulation::Binary);
                let d = p.descriptor();
                d.validate().unwrap_or_else(|e| panic!("{} module {m}: {e}", p.name));
                let l = FrameLayout::new(d).unwrap_or_else(|e| panic!("{} module {m}: {e}", p.name));
                assert_eq!((l.width, l.height), (w, h));
                // fiducials are 4 cells: a dark core and a light ring of whole cells, at least 12 px wide
                assert_eq!(l.fid_cells, 4);
                assert!(l.fid_cells * l.cell >= 12);
                assert!(l.symbol_size >= 256, "{} module {m}: symbol {}", p.name, l.symbol_size);
                // the same frame at every size, give or take the rounding of the cell
                assert!(l.cols >= 160 && l.rows >= 81, "{} module {m}: {}x{}", p.name, l.cols, l.rows);
            }
            let l = FrameLayout::new(safe.descriptor()).unwrap();
            assert_eq!((l.cols, l.rows, l.tile_count()), (160, 81, 1));
        }
        // far beyond any real display the cell stops at the descriptor's limit
        assert_eq!(Profile::SAFE.with_module_px(64).cell_px, 64);
        assert!(Profile::SAFE.with_module_px(64).descriptor().validate().is_ok());
    }

    /// The numbers quoted in the applications' profile descriptions and in
    /// docs/performance.md. If this fails, update those texts too.
    #[test]
    fn documented_capacities_of_the_large_cell_profiles() {
        // (display, profile, cell px, cols, rows, tiles, symbol size, payload bytes per frame)
        let table = [
            ((1920u32, 1080u32), Profile::SAFE, 12u32, 160u32, 81u32, 1usize, 1296usize, 1296usize),
            ((1920, 1080), Profile::STURDY, 8, 240, 121, 2, 1488, 2976),
            // the 3024x1964 MacBook panel at 2x pixel replication
            ((1512, 982), Profile::SAFE, 8, 160, 81, 1, 1296, 1296),
            ((1512, 982), Profile::STURDY, 6, 213, 108, 2, 1152, 2304),
        ];
        for ((w, h), p, cell, cols, rows, tiles, symbol, payload) in table {
            let l = FrameLayout::new(p.for_display(w, h).descriptor()).unwrap();
            assert_eq!(
                (l.cell, l.cols, l.rows, l.tile_count(), l.symbol_size, l.payload_bytes_per_frame()),
                (cell, cols, rows, tiles, symbol, payload),
                "{} @ {w}x{h}",
                p.name
            );
        }
    }
}
