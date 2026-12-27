//! The terminal profile: which PB/1 frame descriptor the terminal shows.
//!
//! Port of `photon_codec::Profile` (encoder side). The terminal draws one
//! module per half character cell, so the profile is "one data cell per
//! module": `module_px == cell_px`. The pixel size itself is only a number in
//! the descriptor (the receiver measures the real size from the finders), but
//! it selects the fiducial shape, and that has to fall on module boundaries:
//!
//! * `module_px = cell_px = 2`: fiducials are 6 cells with a dark core that
//!   starts 1.5 cells in. Not drawable with whole modules.
//! * `module_px = cell_px = 3`: fiducials are 4 cells with a 2 x 2 core that
//!   starts 1 cell in. Drawable, and the densest such choice. **Used here.**

use pb_base::protocol::{FrameDescriptor, Modulation};

/// Descriptor value of `module_px` and `cell_px` for the terminal profile.
pub const TERMINAL_MODULE_PX: u8 = 3;

/// A named operating point of the optical link (see the reference crate).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile {
    pub module_px: u8,
    pub cell_px: u8,
    pub modulation: Modulation,
    pub rs_parity: u8,
    pub name: &'static str,
}

impl Profile {
    #[allow(dead_code)]
    pub fn custom(module_px: u8, cell_px: u8, modulation: Modulation, rs_parity: u8) -> Profile {
        Profile { module_px, cell_px, modulation, rs_parity, name: "custom" }
    }

    /// The profile a terminal shows: one cell per module, black and white or
    /// 8 colours.
    pub fn terminal(color: bool, rs_parity: u8) -> Profile {
        let modulation = if color { Modulation::Rgb8 } else { Modulation::Binary };
        Profile { module_px: TERMINAL_MODULE_PX, cell_px: TERMINAL_MODULE_PX, modulation, rs_parity, name: "terminal" }
    }

    /// Expand into a full frame descriptor, choosing tile grid, fiducial
    /// spacing and pilot count automatically. Must stay identical to the
    /// reference, arithmetic included (the receiver never sees this code,
    /// only the descriptor, but the compatibility tests compare frames).
    pub fn descriptor(&self) -> FrameDescriptor {
        let m = self.module_px as u32;
        let cell = (self.cell_px as u32).max(1);
        let cols = 320 * m / cell;
        let rows = 162 * m / cell;
        let bits = self.modulation.bits_per_cell();
        let frame_bytes = (cols * rows * bits / 8) as f32;
        let want = (frame_bytes / 2200.0).round().max(1.0);
        let tiles_x = if cols >= 600 {
            4
        } else if cols >= 200 {
            2
        } else {
            1
        };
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
