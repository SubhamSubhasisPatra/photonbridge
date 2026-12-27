# Grey-level cells

**Question.** Is it worth putting more than one bit into the brightness of a cell?

**Setup.** `gray4`, `gray8`, `gray16` (2, 3, 4 bits per cell), cells of 2-4
display pixels, otherwise as in `../binary`.

**Result (simulated).** See [`results/RESULTS.md`](results/RESULTS.md).

* 4 levels work at 3-pixel cells for mild blur and at 4-pixel cells up to sigma 1.5.
* 8 levels work only for the sharpest image; 16 levels essentially never.

More levels divide the same brightness range into smaller steps, so the same
blur and noise cause more errors. For the same three bits per cell, three
on/off colour channels (`rgb8`) are far more robust than eight grey levels:
compare with `../multilevel`. The grey schemes remain available (a monochrome
camera, or a channel with unusable colour) but no default profile uses them.

Caveat: the display's gamma curve makes evenly spaced codes unevenly spaced in
light. The receiver learns the real level positions from the pilots, but the
dark levels are still closer together than the bright ones. A transmitter-side
level table tuned to a measured panel would help the multi-level schemes; that
is not implemented.

Re-run: `./run.sh`
