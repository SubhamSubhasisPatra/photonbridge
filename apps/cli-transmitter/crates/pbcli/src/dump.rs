//! `pbcli dump`: one frame as a binary PGM (grey palettes) or PPM image.

use std::io::Write;
use std::path::Path;

use pb_frame::ModuleFrame;

/// Encode `frame` with every module `scale` x `scale` pixels. Returns the
/// file bytes and whether the image is greyscale (PGM) or colour (PPM).
pub fn encode_image(frame: &ModuleFrame, scale: usize) -> (Vec<u8>, bool) {
    let scale = scale.max(1);
    let grey = frame.palette.iter().all(|c| c[0] == c[1] && c[1] == c[2]);
    let (w, h) = (frame.width * scale, frame.height * scale);
    let channels = if grey { 1 } else { 3 };
    let mut out = format!("P{}\n{} {}\n255\n", if grey { 5 } else { 6 }, w, h).into_bytes();
    out.reserve(w * h * channels);
    let mut line = Vec::with_capacity(w * channels);
    for y in 0..frame.height {
        line.clear();
        for x in 0..frame.width {
            let index = frame.cells[y * frame.width + x] as usize;
            // An index outside the palette would be an encoder bug: make it visible.
            let rgb = frame.palette.get(index).copied().unwrap_or([255, 0, 255]);
            for _ in 0..scale {
                line.extend_from_slice(&rgb[..channels]);
            }
        }
        for _ in 0..scale {
            out.extend_from_slice(&line);
        }
    }
    (out, grey)
}

pub fn write_image(frame: &ModuleFrame, scale: usize, path: &Path) -> Result<(usize, bool), String> {
    let (bytes, grey) = encode_image(frame, scale);
    let mut file = std::fs::File::create(path).map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    file.write_all(&bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok((bytes.len(), grey))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pgm_bytes_for_a_tiny_frame() {
        let frame = ModuleFrame { width: 2, height: 2, cells: vec![0, 1, 1, 0], palette: vec![[0, 0, 0], [255, 255, 255]] };
        let (bytes, grey) = encode_image(&frame, 2);
        assert!(grey);
        let mut expected = b"P5\n4 4\n255\n".to_vec();
        expected.extend_from_slice(&[0, 0, 255, 255, 0, 0, 255, 255, 255, 255, 0, 0, 255, 255, 0, 0]);
        assert_eq!(bytes, expected);
    }

    #[test]
    fn ppm_for_colour_palettes() {
        let frame = ModuleFrame { width: 2, height: 1, cells: vec![1, 0], palette: vec![[0, 0, 0], [255, 0, 0]] };
        let (bytes, grey) = encode_image(&frame, 1);
        assert!(!grey);
        let mut expected = b"P6\n2 1\n255\n".to_vec();
        expected.extend_from_slice(&[255, 0, 0, 0, 0, 0]);
        assert_eq!(bytes, expected);
    }
}
