# Colour cells: 8 and 64 colours

**Question.** One bit per colour channel (`rgb8`, 3 bits per cell) or two
(`rgb64`, 6 bits per cell)?

**Setup.** Cells of 2-4 display pixels, otherwise as in `../binary`. The
simulated camera delivers 4:2:0 video, so colour has half the resolution of
brightness, as on the iPhone.

**Result (simulated).** See [`results/RESULTS.md`](results/RESULTS.md).

* `rgb8` decodes cleanly at 2-pixel cells up to blur sigma 1.0 and at 3-pixel
  cells for everything tested.
* `rgb64` needs 3-pixel cells and a sharp image (sigma up to 1.0), or 4-pixel cells.
* At equal robustness the two meet: `rgb64` in 3-pixel cells and `rgb8` in
  2-pixel cells carry about the same rate, and `rgb8` tolerates more blur.

The default profiles follow from this: `robust`, `balanced` and `fast` are
`rgb8` at 4, 3 and 2 pixels; `dense` and `extreme` are `rgb64` for conditions
that turn out better than expected.

What the simulation does not include, and what is likely to hurt `rgb64` more
than `rgb8` on a real phone: tone mapping, local contrast enhancement, noise
reduction and sharpening in the camera pipeline, and the panel's own colour
processing.

Re-run: `./run.sh`
