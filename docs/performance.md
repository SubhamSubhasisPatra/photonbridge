# Performance

## What kind of number is this?

Every figure in this repository belongs to exactly one of these classes, and is
labelled with it.

| Class | Meaning | Where |
|---|---|---|
| **Arithmetic** | Follows from the frame layout. No channel involved | Section 1 |
| **Simulated** | The real encoder and decoder, connected by a software model of a display and a camera | Sections 2-6 |
| **Measured on the host** | Wall-clock time of the real code on the development Mac (Apple M4 Pro), on synthetic frames | Section 7 |
| **Measured on hardware** | A real display filmed by a real iPhone | **None exist.** `benchmarks/hardware/` is empty |

**No hardware validation has been performed.** The apps compile and pass their
self-tests; none has been run against a real camera or display. The simulated
rates below are far above the best published real-world result (about
3.4 Mbit/s, see `research.md`), and that gap should be read as a measure of
what the simulation leaves out, not as a prediction.

Full tables, all repeats and charts: [`benchmarks/results/REPORT.md`](../benchmarks/results/REPORT.md).
Regenerate with `scripts/run-benchmarks.sh`.

## Four bitrates

| Name | Definition |
|---|---|
| Theoretical capacity / **raw optical bitrate** | data cells x bits per cell x frames per second |
| **Max transport bitrate** | what remains after Reed-Solomon parity, packet headers and CRC, if every tile of every frame is decoded |
| **Decoded transport bitrate** | container bytes actually delivered, divided by total time |
| **Verified goodput** | original file bytes, divided by total time including SHA-256 verification; zero unless every file verified |

Only the last one is file-transfer throughput.

## 1. Frame capacity (arithmetic)

1920 x 1080 frame.

| Profile | Cells | Colours | Raw optical at 30 / 60 frames/s | Max transport at 30 / 60 frames/s | Coding efficiency |
|---|---|---:|---:|---:|---:|
| safe | 12 px (2 modules) | 2 | 0.37 / 0.74 Mbit/s | 0.31 / 0.62 Mbit/s | 84 % |
| sturdy | 8 px (4/3 module) | 2 | 0.84 / 1.68 Mbit/s | 0.71 / 1.43 Mbit/s | 85 % |
| prototype | 4 px | 2 | 3.3 / 6.7 Mbit/s | 2.8 / 5.7 Mbit/s | 85 % |
| robust | 4 px | 8 | 9.9 / 19.9 | 8.4 / 16.7 | 84 % |
| balanced | 3 px | 8 | 18.0 / 36.0 | 15.2 / 30.4 | 84 % |
| fast | 2 px | 8 | 39.9 / 79.7 | 33.6 / 67.3 | 84 % |
| dense | 3 px | 64 | 34.6 / 69.2 | 27.4 / 54.7 | 79 % |
| extreme | 2 px | 64 | 76.0 / 152.1 | 54.8 / 109.7 | 72 % |

### The large-cell profiles: `safe` and `sturdy` (arithmetic)

These two are black and white with 32 parity bytes, and they are meant to be
run slowly: 5 to 15 data frames per second. Their cells are defined in
*modules* (the frame is always 320 x 180 modules), not in display pixels, so
the frame looks the same on every display: `safe` cells are 2 modules, `sturdy`
cells 4/3 module rounded up to whole pixels (never smaller than 4/3, at most
3/2). The six profiles above keep their cell size in pixels instead.

Everything in this table follows from the frame layout; "net" is the max
transport bitrate (payload bytes per frame x 8 x data frames per second), an
upper bound that assumes every tile of every frame is decoded. 1 MB is
1 000 000 bytes of archive (after compression).

| Profile, display | Cell | Cell grid | Tiles per frame | Symbol size | Payload per frame | Net at 5 / 10 / 15 / 30 data frames/s | 1 MB at 10 frames/s |
|---|---|---|---:|---:|---:|---:|---:|
| safe, 1920 x 1080 (module 6 px) | 12 px = 2 modules | 160 x 81 | 1 | 1296 B | 1296 B | 51.8 / 103.7 / 155.5 / 311.0 kbit/s | 77 s |
| sturdy, 1920 x 1080 (module 6 px) | 8 px = 4/3 module | 240 x 121 | 2 (2 x 1) | 1488 B | 2976 B | 119.0 / 238.1 / 357.1 / 714.2 kbit/s | 34 s |
| safe, MacBook 3024 x 1964 at 2x pixel scale (1280 x 720 frame, module 8 screen px) | 16 screen px = 2 modules | 160 x 81 | 1 | 1296 B | 1296 B | 51.8 / 103.7 / 155.5 / 311.0 kbit/s | 77 s |
| sturdy, same MacBook panel | 12 screen px = 3/2 module | 213 x 108 | 2 (2 x 1) | 1152 B | 2304 B | 92.2 / 184.3 / 276.5 / 553.0 kbit/s | 43 s |

`safe` carries the same 1296 bytes per frame on every display. `sturdy`
carries 2304 to 2976 bytes depending on how 4/3 module rounds to pixels.
At the default 10 data frames per second `sturdy` moves 1 MB in 34 to 43 s;
`safe` needs 77 s at 10 and 51 s at 15.

The end-to-end tests send a small folder tree (38.7 kB packed) with both
profiles at 10 data frames per second through the simulated 60 fps camera, and
with `safe` also over the harsh channel of section 2 (**simulated**;
`tests/end_to_end.rs`). All three finish within one pass over the data: 1.2 s
of stream for `sturdy`, 2.9 s for `safe` on both channels. About one capture in
six straddles two data frames and is discarded, which costs nothing at this
rate because every data frame is filmed six times. A second test renders both
profiles at every module size from 2 to 12 pixels and decodes every tile, from
the rendered pixels and through the simulated camera.

## 2. Whole transfers (simulated)

Files are packed, shown frame by frame to the simulated camera with realistic
timing (scan-out, 3 ms pixel response, rolling shutter, clocks drifting by
0.07 %, hand shake of 0.6 px), decoded, reassembled and verified. Total time
runs from the first frame appearing on the panel to completion, so acquisition
is included. 88 transfers were run (3 repeats up to 10 MB, 1 above); **all 88
completed and verified**.

Scenarios:

* `balanced-30`: 3-pixel cells, 30 data frames/s, 60 fps camera, nominal channel
* `balanced-60`: 3-pixel cells, 60 data frames/s, 120 fps camera, nominal channel
* `fast-60`: 2-pixel cells, 60 data frames/s, 120 fps camera, nominal channel
* `robust-30-harsh`: 4-pixel cells, 30 data frames/s, 60 fps camera; screen smaller in the frame, tilted, blur sigma 1.5 px, more noise, crosstalk and vignetting

### Incompressible (random) payloads: verified goodput, Mbit/s

This is the link itself; compression contributes nothing.

| Size | balanced-30 | balanced-60 | fast-60 | robust-30-harsh |
|---|---:|---:|---:|---:|
| 100 KB | 14.5 | 26.7 | 45.7 | 9.1 |
| 1 MB | 15.2 | 29.1 | 59.9 | 8.4 |
| 10 MB | 15.1 | 29.9 | 64.5 | 8.3 |
| 50 MB | 15.1 | 29.9 | 64.8 | 8.3 |
| 100 MB | 15.0 | 29.8 | 65.2 | 8.3 |
| *Max transport* | *15.2* | *30.4* | *67.3* | *8.4* |
| Time for 100 MB | 52.6 s | 26.3 s | 11.9 s | 95.6 s |
| Tiles decoded | 85-92 % | 74-86 % | 77-100 % | 87-94 % |

Reading it:

* Goodput sits within a few per cent of the layout's maximum. 8-26 % of tiles
  are lost to captures that straddle two display frames, but the camera samples
  every data frame twice, so almost every tile is seen clean once; the fountain
  code needs no more than 1.00-1.01 x the source data for files of 10 MB and up.
* Small files are slower in proportion: a 100 KB file is two or three frames,
  and acquisition plus one lost tile cost a visible share of that.
* For files of only a few frames the rate is quantised by the frame period and
  can read slightly above the maximum (`robust-30-harsh`, 100 KB). It is not
  meaningful to compare such rows to the last digit.

### Source-tree payloads

Real source files (this workspace plus a shuffled sample of the local cargo
registry: one version per crate, files up to 256 KB). They compress about
5.0-5.6 x before transmission, so goodput counted in original bytes is that
much higher than the link rate:

| Size | Compression | balanced-30 | balanced-60 | fast-60 | robust-30-harsh |
|---|---:|---:|---:|---:|---:|
| 1 MB | 5.4 x | 82 | 124 | 188 | 40 |
| 10 MB | 5.6 x | 76 | 135 | 250 | 44 |
| 100 MB | 5.6 x | 77 | 127 | 263 | 45 |

(Verified goodput in Mbit/s of original file bytes.) The decoded transport
rate underneath is the same as for random data (15, 30, 67 and 8.4 Mbit/s).
For these transfers a large part of the total time is verification and writing
thousands of files on the host (about 1 s for 100 MB), which is why goodput is
a little less than link rate times compression ratio.

### Targets, in simulation

| Target (verified goodput) | Simulation, incompressible data | Simulation, source code | Hardware |
|---|---|---|---|
| 5 Mbit/s | met by every scenario | met | **not measured** |
| 15 Mbit/s | met at 30 data frames/s with 3-pixel cells | met | **not measured** |
| 25 Mbit/s (primary) | met only at 60 data frames/s (120 fps camera), or with 2-pixel cells | met | **not measured** |
| 50 Mbit/s | met only by 2-pixel cells at 60 data frames/s | met | **not measured** |
| 100 Mbit/s | **not met** by any profile that decodes | met only through compression | **not measured** |

## 3. Display response and camera frame rate (simulated)

4 MB random file, nominal optics; the panel's pixel response time constant and
the camera rate are varied. Verified goodput in Mbit/s.

| Profile | Timing | 0.5 ms | 2 ms | 4 ms | 6 ms | 8 ms | 12 ms |
|---|---|---:|---:|---:|---:|---:|---:|
| balanced | 30 data fps, 60 fps camera | 15.0 | 14.9 | 14.9 | 15.0 | 15.0 | 15.0 |
| balanced | 60 data fps, 120 fps camera | 29.7 | 29.5 | 29.5 | 29.7 | 29.6 | 16.3 |
| balanced | 60 data fps, 60 fps camera | 25.2 | 22.6 | 18.4 | 20.6 | 21.1 | 19.0 |
| balanced | 30 data fps, 30 fps camera | 12.5 | 11.4 | 10.3 | 11.6 | 12.9 | 14.8 |
| fast | 30 data fps, 60 fps camera | 32.9 | 33.0 | 32.8 | 33.0 | 32.9 | 32.8 |
| fast | 60 data fps, 120 fps camera | 64.4 | 64.1 | 64.2 | 63.6 | 62.9 | 27.4 |
| fast | 60 data fps, 60 fps camera | 57.6 | 50.2 | 38.3 | 41.5 | 42.2 | 35.5 |
| fast | 30 data fps, 30 fps camera | 29.5 | 25.5 | 20.2 | 23.1 | 25.4 | 30.4 |

* With the camera at twice the data rate, the panel's speed barely matters
  until its time constant approaches the frame period (12 ms against 16.7 ms).
* With the camera at the same rate as the data, 20-45 % is lost and the result
  depends on how the two clocks happen to line up (one alignment per point
  here, hence the uneven rows). The transfer still completes, because tiles
  are salvaged individually.
* Practical meaning: if the phone offers no 120 fps 4K mode, run 30 data
  frames per second; 25 Mbit/s then needs the 2-pixel profile.

## 4. Channel tolerance (simulated, static frames)

One parameter varied at a time around the nominal channel (4K sensor, 1.8
camera pixels per display pixel, blur sigma 1.0 px, 6 % colour crosstalk, 15 %
vignetting, 4:2:0 video). A profile "works" where at least 95 % of tiles decode.

| Parameter | robust (4 px) | balanced (3 px) | fast (2 px) |
|---|---|---|---|
| Camera pixels per display pixel | 0.9 and up | 1.1 and up | 1.5 and up |
| Blur sigma, camera pixels | 3.0 and beyond | up to 2.5 | up to 1.0 (65 % of tiles at 1.5) |
| Noise, multiple of nominal | 16 x | 16 x | 8 x |
| Viewing angle off-axis (at 1.4 camera px per display px) | 30 degrees | 20 degrees (75 % of tiles at 30) | not usable at this scale |
| Exposure: panel white at 10-160 % of sensor range | all | all | all but 160 % (95 %) |
| Colour crosstalk up to 20 % per channel | all | all | all |

The pilot-trained equaliser matters most for small cells:

| Profile | Blur sigma | Bit error rate without / with equaliser | Tiles decoded without / with |
|---|---:|---|---|
| balanced | 2.0 | 1.2e-3 / 0 | 97 % / 100 % |
| balanced | 2.5 | 2.8e-2 / 9.1e-4 | 0 % / 98 % |
| fast | 1.0 | 1.2e-3 / 0 | 99.6 % / 100 % |
| fast | 1.5 | 3.1e-2 / 5.7e-3 | 0 % / 65 % |

The 64-colour profiles: `dense` works up to blur sigma 1.0; `extreme` does not
work under the nominal channel at all.

## 5. Working distance (simulated geometry)

A 70 degree lens sees 280 mm at 20 cm and 700 mm at 50 cm. The transmitter
shrinks the coded region until it fits; cell size is then picked for about 5
or about 3.5 camera pixels per cell. Focus is assumed perfect, which a real
phone will not deliver at 20 cm.

| Panel | Distance | Region | Camera px per display px | Largest working rate at 30 / 60 data frames/s |
|---|---:|---|---:|---:|
| 24" 1080p monitor | 20 cm | 640 x 360 | 3.79 | 15.1 / 30.3 Mbit/s (1 px cells) |
| 24" 1080p monitor | 30 cm | 1280 x 720 | 2.53 | 15.3 / 30.6 (2 px) |
| 24" 1080p monitor | 40 cm | 1600 x 900 | 1.90 | 23.2 / 46.5 (2 px) |
| 24" 1080p monitor | 50 cm | 1920 x 1080 | 1.52 | 33.6 / 67.3 (2 px) |
| 15.6" 1080p laptop | 20 cm | 1280 x 720 | 2.46 | 15.3 / 30.6 (2 px) |
| 15.6" 1080p laptop | 30 cm | 1920 x 1080 | 1.64 | 33.6 / 67.3 (2 px) |
| 15.6" 1080p laptop | 40 cm | 1920 x 1080 | 1.23 | 15.2 / 30.4 (3 px) |
| 15.6" 1080p laptop | 50 cm | 1920 x 1080 | 0.98 | 8.4 / 16.7 (4 px) |

The best distance is the one at which the whole screen just fills the picture:
about 30 cm for a 15.6-inch laptop, about 50 cm for a 24-inch monitor. Closer
than that, part of the screen is wasted; farther, cells must grow. These are
"expected" rates (layout rate x tile success on static frames), not transfers.
The applications do not yet shrink the region automatically for close range;
the module size follows the display resolution.

## 6. Erasure coding (symbol-level simulation)

Symbols the transmitter must show before the receiver can finish, as a
multiple of the source size K, under random loss:

| K | Loss | Ideal | RaptorQ | LT | Repetition (carousel) |
|---:|---:|---:|---:|---:|---:|
| 10 | 20 % | 1.25 | 1.26 | 2.19 | 1.88 |
| 36 | 20 % | 1.25 | 1.24 | 2.08 | 2.74 |
| 100 | 20 % | 1.25 | 1.26 | 1.73 | 3.37 |
| 1,000 | 20 % | 1.25 | 1.25 | 1.46 | 4.44 |
| 10,000 | 20 % | 1.25 | 1.25 | 1.34 | 6.72 |
| 10,000 | 50 % | 2.00 | 2.00 | 2.14 | 13.25 |

RaptorQ is indistinguishable from the ideal at every size, including objects
of ten symbols. LT needs 7-75 % more than the ideal at 20 % loss and is worst for small
files. Repetition gets worse the larger the file. With no loss, the systematic
RaptorQ stream and plain repetition both finish after exactly K symbols, and
LT still needs 8-78 % extra. This is why one scheme — source symbols first,
then RaptorQ repair symbols — is used for all file sizes.

## 7. Processing cost (measured on the host)

Apple M4 Pro, 12 threads, release build, synthetic 3840 x 2160 4:2:0 frames.

| Profile | Encode one 1080p frame | Decode one 4K frame, tracking | Decode, cold acquisition |
|---|---:|---:|---:|
| prototype | 0.76 ms | 1.7 ms | 5.1 ms |
| robust | 0.80 ms | 2.0 ms | 4.4 ms |
| balanced | 1.31 ms | 2.0 ms | 5.5 ms |
| fast | 1.82 ms | 3.2 ms | 5.9 ms |
| dense | 1.36 ms | 2.5 ms | 5.6 ms |
| extreme | 1.91 ms | 3.7 ms | 7.4 ms |

Cold acquisition is staged: a cheap search first, and a wider one (three extra
threshold passes, 60 candidate quads) only when the first finds no frame. The
column above is the cheap stage succeeding, which is what clean synthetic
frames do. When the wider stage is needed it costs 12-13 ms on this Mac, and
about 20 ms for a picture with no frame in it at all; on a single core those
are 62-64 ms and about 81 ms. That worst case is paid on every camera frame
while no screen is in view, and has not been measured on the phone.

For `balanced`, the 2.0 ms splits into lock 0.09, registration 0.47, cell
sampling 0.77, slicing and Reed-Solomon 0.66 ms.

| Step | Cost |
|---|---|
| Pack 50 MB of random data (stored, not compressed) + fountain setup | 0.27 s |
| Pack 50 MB of source (zstd, 5.5 x) + fountain setup | 0.32 s |
| Start-up before the first frame, 100 MB | 0.5-0.6 s |
| Verify and extract 100 MB (one file) | 0.4-0.8 s |
| RaptorQ decode of a full 16,384-symbol block (33 MB) | about 75 ms |
| Peak memory of the whole benchmark process, 100 MB transfer | about 1.1 GB (includes the simulator and several copies of the payload) |

What this does and does not show:

* The frame budget is 16.7 ms at 60 fps and 8.3 ms at 120 fps. On this Mac the
  decoder uses a quarter to a half of the tighter budget. An iPhone has fewer
  fast cores; **the decode time on the phone is unmeasured**.
* Under load from other processes, individual encode calls were seen to take
  10-50 ms, because the worker threads are ordinary-priority. The transmitters
  render ahead to absorb this; whether that suffices on a busy laptop is untested.
* The receiver keeps the whole object in memory until it is verified. Objects
  of several hundred megabytes may exceed what iOS allows an app; untested.

## 8. Why real hardware will do worse than the simulation

The simulator includes: projection and lens distortion, defocus blur, sensor
noise, vignetting, colour crosstalk, display gamma and black level, ambient
light, 4:2:0 output, panel scan-out and response time, rolling shutter, clock
drift and hand shake.

It does **not** include:

* the phone's image pipeline: tone mapping, local contrast, noise reduction,
  sharpening, HDR — none can be fully disabled in the video data path;
* moiré between the panel's subpixel grid and the sensor's colour filter;
* panel overdrive artefacts, backlight flicker, temporal dithering;
* reflections, glare, dust, fingerprints;
* focus breathing, autofocus hunting, optical stabilisation movement;
* thermal throttling of the phone, frame drops by the capture pipeline;
* compositor and GPU output-stage processing on the transmitter.

Each can cost anywhere from nothing to everything for small cells. The honest
expectation for a first hardware session is that `prototype` and `robust`
work, `balanced` needs tuning, and `fast` may not work at all.

## 9. Measuring it for real

Follow `benchmarks/hardware/README.md`. The receiver reports, after each
verified transfer, the same quantities as above (transfer seconds, decoded
transport rate, verified goodput, tile success, display frame loss, channel
byte error rate), and the transmitter's test-pattern mode measures the channel
without a file.
