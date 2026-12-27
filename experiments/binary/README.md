# Binary cells

**Question.** With one bit per cell (black or white), how small can a cell be
before the camera can no longer separate it from its neighbours?

**Setup.** `binary` modulation, cells of 1-4 display pixels in a 1920 x 1080
frame, Reed-Solomon parity 32, simulated 4K camera at 1.8 camera pixels per
display pixel, blur sigma 0.5-2.0 camera pixels.

**Result (simulated).** See [`results/RESULTS.md`](results/RESULTS.md).

* 1-pixel cells (1.8 camera pixels each) do not decode at any blur. This
  matches the published observation that one display pixel per camera pixel is
  undecodable at a blur of about 1 pixel.
* 2-pixel cells decode cleanly up to sigma 1.0, lose some tiles at 1.5 and fail at 2.0.
* 3- and 4-pixel cells survive everything tested.

Binary is the most robust scheme but carries one third of the bits of the
8-colour scheme at the same cell size, with no robustness advantage at 3 pixels
and above in this model. It is kept as the `prototype` profile for first light
on new hardware.

Re-run: `./run.sh`
