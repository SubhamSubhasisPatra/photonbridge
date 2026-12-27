//! Built-in picture source for debugging the display path without a session
//! (hidden command `pbcli demo`): finder-like squares in three corners and
//! pseudo-random cells that change with every frame. Not a decodable frame.

use pb_frame::ModuleFrame;

pub const WIDTH: usize = 320;
pub const HEIGHT: usize = 180;
const FINDER: usize = 14;

pub struct Demo {
    pub color: bool,
}

impl Demo {
    pub fn new_frame(&self) -> ModuleFrame {
        let palette: Vec<[u8; 3]> = if self.color {
            (0..8u8).map(|i| [(i >> 2 & 1) * 255, (i >> 1 & 1) * 255, (i & 1) * 255]).collect()
        } else {
            vec![[0, 0, 0], [255, 255, 255]]
        };
        ModuleFrame { width: WIDTH, height: HEIGHT, cells: vec![0; WIDTH * HEIGHT], palette }
    }

    pub fn render(&self, frame_seq: u32, out: &mut ModuleFrame) {
        let white = (out.palette.len() - 1) as u8;
        let colors = out.palette.len() as u64;
        // splitmix64 seeded by the frame number: deterministic per frame.
        let mut state = 0x9E37_79B9_7F4A_7C15u64.wrapping_mul(u64::from(frame_seq) + 1);
        let mut next = move || {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        for cell in out.cells.iter_mut() {
            *cell = ((next() >> 32) % colors) as u8;
        }
        for (left, top) in [(0, 0), (WIDTH - FINDER, 0), (0, HEIGHT - FINDER)] {
            for y in 0..FINDER {
                for x in 0..FINDER {
                    // Concentric squares: white margin, black ring, white ring, black core.
                    let ring = x.min(y).min(FINDER - 1 - x).min(FINDER - 1 - y);
                    let lit = matches!(ring, 0 | 3 | 4);
                    out.cells[(top + y) * WIDTH + left + x] = if lit { white } else { 0 };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_deterministic_and_differ() {
        for color in [false, true] {
            let demo = Demo { color };
            let (mut a, mut b, mut c) = (demo.new_frame(), demo.new_frame(), demo.new_frame());
            demo.render(5, &mut a);
            demo.render(5, &mut b);
            demo.render(6, &mut c);
            assert_eq!(a, b);
            assert_ne!(a, c);
            assert!(a.cells.iter().all(|v| (*v as usize) < a.palette.len()));
            assert_eq!(a.cells.len(), WIDTH * HEIGHT);
        }
    }
}
