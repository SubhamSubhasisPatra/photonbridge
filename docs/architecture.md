# Architecture

PhotonBridge moves files from a computer to an iPhone using only light: the
computer shows a stream of coded frames on its display and the phone films
them. There is no return path of any kind.

```
 SOURCE COMPUTER (Windows or macOS)                     iPHONE
 +---------------------------------------+              +--------------------------------------+
 | UI: files, profile, display, start    |              | AVFoundation capture (420f, 4K)      |
 |   |                                   |              |   | CVPixelBuffer planes, zero copy  |
 | photon-archive   pack + zstd + SHA256 |              | photon-decoder                       |
 | photon-fec       RaptorQ symbol stream|   light      |   lock -> register -> sample ->      |
 | photon-codec     tiles -> RS -> cells | ===========> |   equalise -> slice -> RS -> CRC     |
 | photon-renderer  TxSession            |   one way    | photon-fec       RaptorQ decode      |
 |   |                                   |              | photon-archive   verify + extract    |
 | GPU: 1:1 texture, vsync, fullscreen   |              | UI: progress, diagnostics, files     |
 +---------------------------------------+              +--------------------------------------+
```

## One core, three shells

Everything that decides what is on the wire is written once, in Rust:

| Crate | Role |
|---|---|
| `photon-protocol` | Constants, modulation tables, frame descriptor, packet header, CRC, whitening |
| `photon-fec` | GF(256), Reed-Solomon, tile interleaver, RaptorQ stream wrapper, reference LT code |
| `photon-archive` | PBAR container: scan, pack, manifest, per-chunk zstd, SHA-256, safe extraction |
| `photon-codec` | Frame layout, profiles, the `OpticalCodec` trait, the frame painter |
| `photon-decoder` | Camera-side pipeline and the receive session |
| `photon-renderer` | Transmit session: files in, frames out |
| `photon-ffi` | C interface for Swift (`include/photon.h`), built as a static library |
| `photon-benchmark` | Channel simulator and the `photon-bench` tool |

The applications are thin:

* **Windows transmitter** (`apps/windows-transmitter`): Rust, egui + wgpu. Links the crates directly.
* **macOS transmitter** (`apps/macos-transmitter`): Swift, AppKit/SwiftUI + Metal. Links `PhotonCore.xcframework`.
* **iOS receiver** (`apps/ios-receiver`): Swift, SwiftUI + AVFoundation. Links `PhotonCore.xcframework`.

Because both transmitters call the same `TxSession::render`, they show
bit-identical frames; the `--selftest` mode of the desktop transmitter prints
reference checksums (test pattern, fixed session id) so that this can be
checked between real machines.

## Transmit path

1. **Pack** (`photon-archive`). The selection is walked, a manifest is built,
   contents are concatenated and cut into chunks, each chunk is compressed with
   zstd in parallel and kept compressed only if smaller. A SHA-256 per file and
   one over the container are recorded.
2. **Fountain setup** (`photon-fec`). The container becomes a RaptorQ object.
   Repair symbols are generated on demand, per frame.
3. **Frame** (`photon-renderer`, `photon-codec`). For frame `n`, the next
   `tiles` symbols of the stream are wrapped in packets, Reed-Solomon coded and
   whitened (in parallel across tiles), and painted into a preallocated BGRA or
   RGBA buffer over a prebuilt template that already contains finders,
   descriptors, fiducials and pilots. No allocation happens per frame.
4. **Present**. The application uploads the buffer to a texture and draws it at
   one texel per physical pixel, nearest-neighbour, without colour management,
   synchronised to the display refresh. Each data frame is held for a whole
   number of refreshes (`hold`); data rate = refresh rate / hold.

## Receive path

Each camera frame is handed to `pb_rx_push_nv12` as two plane pointers; nothing
is copied or converted.

| Stage | What it does | Why |
|---|---|---|
| Lock | Tracks the four finders from the previous frame (flood fill of the dark core, sub-pixel centroid); falls back to a full search (acquisition, below) | Tracking costs well under a millisecond; the full search runs only when tracking fails |
| Descriptor | Samples both descriptor copies in both orientations, Reed-Solomon decodes. During acquisition each cell is one pixel at its centre, sliced against a threshold local to its 24-column neighbourhood; while tracking, a half-module box average and one global midpoint are tried first | Tells the decoder the layout before it has decoded any data; resolves rotation. Point sampling still separates cells at 3 camera pixels per module, and a local threshold survives glare and a clipped screen |
| Registration | Finds every fiducial, refits the homography to all of them by least squares, keeps residuals as a mesh, rejects outliers | Four corners cannot describe lens distortion or a slightly curved panel; a few hundred fiducials can |
| Sampling | Reads each cell at its corrected centre; normalises with black and white levels interpolated from the fiducials | Cancels vignetting, backlight unevenness and exposure in one step |
| Equalisation | Fits one coefficient per channel from the pilots and subtracts the neighbours' leakage (5-tap) | Blur from the lens and the pixel grid mixes each cell with its neighbours; this is the dominant error source at small cells |
| Colour | Fits a matrix from camera colour to display colour and the centre of each level, from the pilots; optional per-tile trim | The camera's colour channels overlap and its response is not linear |
| Decision | Nearest level per channel, de-whiten, Reed-Solomon, CRC | A tile is either provably right or discarded |
| Outer code | RaptorQ over accepted tiles | Lost tiles and lost frames need no retransmission |
| Finish | Container digest, session id, extract, per-file digest | Success is reported only after every check passes |

**Acquisition** (`photon-decoder/src/finder.rs`, `Demodulator::lock`) runs on
every frame until a lock is found:

1. The luma plane is box-downsampled to at most 1920 pixels wide and binarised
   by the midpoint of the darkest and brightest pixel in a 5 x 5 neighbourhood
   of blocks.
2. Every row is scanned for dark-light-dark-light-dark runs in the finder's
   1:1:3:1:1 proportion, confirmed by a vertical and a second horizontal
   cross-section. The proportion is tested on sums of adjacent runs (2, 4, 4
   and 2 modules), which do not change when blur, display gamma or the
   threshold shift both edges of a ring the same way.
3. Hits are clustered; clusters with at least two hits are refined at full
   resolution by flood-filling the dark core.
4. Quadrilaterals are formed from the 40 strongest candidates. A quad is kept
   only if the homography fitted to it predicts, at each corner, a module size
   within a factor of e^0.45 of the size measured on that finder. Up to 60
   quads, best agreement first, are tried in the four rotations until a
   descriptor decodes.
5. If none does, three more binarisations are added (dark = more than 2 below
   the mean of a +-5, +-18 and +-44 pixel box, from one summed-area table), the
   hits of all four are pooled, and steps 3 and 4 are repeated. These find
   finders whose one-module rings no longer reach the min/max midpoint (small
   or blurred frames) and finders next to glare or a much brighter or darker
   surround.

On synthetic captures this needs about 3 camera pixels per module to lock (the
earlier per-run test with the block threshold alone needed about 4.5). Whether
the data cells then decode is a separate limit set by the profile's cell size.
All four finders must be visible.

## Why these choices

**Tiles instead of whole frames.** The camera's rolling shutter and the
display's scan-out are not synchronised, so many captures contain parts of two
display frames. With whole-frame coding such a capture is lost. With tiles, the
rows that are clean still decode, and each tile's header says which display
frame it came from.

**A fountain code instead of retransmission or repetition.** Without a return
channel the transmitter cannot know what was lost. A rateless code makes every
received symbol useful, whatever was lost; repetition (a carousel) wastes most
of the time waiting for specific missing pieces. `benchmarks/results/fec.csv`
has the measured comparison.

**Reed-Solomon inside, RaptorQ outside.** The inner code turns a tile with a few
wrong cells into a correct tile; the outer code replaces tiles that are beyond
repair. The inner code is hard-decision; soft-decision LDPC would gain more but
is not implemented (see `research.md`).

**Fiducials everywhere, pilots in every tile.** The receiver never assumes
anything about brightness, colour or geometry that it has not measured in the
current frame.

**Fixed 320 x 180 module frame.** The receiver needs to find only four finders
to know where everything is, whatever the display resolution.

## Timing

| Mode | Display | Data frames | Camera | Notes |
|---|---|---|---|---|
| Conservative | 60 Hz | 30 /s (hold 2) | 60 fps | Every data frame is fully visible in at least one capture's worth of rows |
| Fast | 60 Hz | 60 /s (hold 1) | 120 fps | Relies on tile-level salvage and the fountain code; limited by LCD response |

The camera should sample at least twice per data frame. The exposure should be
short (1/500 s or less) so that a capture does not integrate across a display
update.

## Threads

* Transmitter: UI thread; a render thread that prepares the next frame one
  refresh ahead; rayon workers inside `encode_tiles`.
* Receiver: capture queue (serial) calls the decoder synchronously; rayon
  workers inside sampling and Reed-Solomon; late frames are dropped by
  AVFoundation, never queued. The UI polls status on the main thread.

## What is and is not verified

See `performance.md`. In short: the core is tested end to end against a
simulated camera; the applications compile; nothing has been run against a real
display and a real iPhone.
