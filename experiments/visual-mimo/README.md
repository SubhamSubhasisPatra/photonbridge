# Spatial multiplexing ("visual MIMO")

A display and a camera form a channel with a very large number of parallel
paths: every display cell is a transmitter and every camera pixel a receiver.
The visual-MIMO literature (Ashok et al.) models the capacity of that channel
as limited by perspective and blur. This experiment measures where the
implemented receiver stops being able to separate the paths.

**Setup.** `rgb8`, cells of 1-6 display pixels (1.8-10.8 camera pixels), blur
sigma 0.5-2.0 camera pixels, Reed-Solomon parity 32.

**Result (simulated).** See [`results/RESULTS.md`](results/RESULTS.md).

* From 6 down to 2 pixels the rate grows with the number of cells, about
  1/cell^2: 3.7, 5.2, 8.4, 15.2, 33.6 Mbit/s at 30 frames per second.
* At 1 pixel nothing decodes: the cells are smaller than the blur.
* The usable minimum is about 3.5 camera pixels per cell for a sharp image and
  about 5 for blur sigma 2.

So the number of usable parallel paths is set by the camera's resolution
divided by about 3.5^2 to 5^2 — roughly 330,000 to 680,000 cells for a 4K
capture that the screen fills. More display pixels do not help; more camera
pixels, a sharper lens position or a larger share of the frame do.

Not implemented here, and the natural next steps from the literature: joint
(sequence) detection of neighbouring cells instead of a linear equaliser, and
soft-decision decoding.

Re-run: `./run.sh`
