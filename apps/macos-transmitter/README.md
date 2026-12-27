# PhotonBridge Transmitter (macOS)

Native macOS sender for PhotonBridge, the one-way optical file link: this app
shows coded frames full-screen on a display, an iPhone camera decodes them.

The app is only a host. Packing, forward error correction, framing and the
pixel rendering of every frame happen in the Rust core, reached through the C
interface in `crates/photon-ffi/include/photon.h` (`import PhotonCore`). No
part of the protocol is implemented in Swift.

- Swift 5 language mode, AppKit lifecycle, SwiftUI for the control window, Metal for output
- macOS 13.0 or later, Apple silicon (arm64)
- Bundle id `dev.photonbridge.transmitter`, ad-hoc signed, App Sandbox off (it reads whatever files you pick)

## Build

Requirements: Xcode (tested with 27.2), [XcodeGen](https://github.com/yonaskolb/XcodeGen)
(`brew install xcodegen`), and a Rust toolchain only if the core has not been built yet.

```sh
apps/macos-transmitter/build.sh
```

The script

1. runs `scripts/build-apple.sh` if `target/apple/PhotonCore.xcframework` is missing,
2. generates `PhotonBridgeTransmitter.xcodeproj` from `project.yml`,
3. runs `xcodebuild -scheme PhotonBridgeTransmitter -configuration Release -derivedDataPath build build`.

Result: `apps/macos-transmitter/build/Build/Products/Release/PhotonBridge Transmitter.app`

The project signs ad hoc (`CODE_SIGN_IDENTITY = "-"`, "Sign to Run Locally"), so
no developer account is needed. After changing the Rust core, rerun
`scripts/build-apple.sh` and then `build.sh`. To work in Xcode, run
`xcodegen generate` in this folder and open the generated project (it is not
checked in).

## Run

```sh
open "apps/macos-transmitter/build/Build/Products/Release/PhotonBridge Transmitter.app"
```

1. **Source** – drop files or folders on the window, or use *Add Files…* / *Add Folder…*
   (⌘O / ⇧⌘O). The selection line shows the core's own count (`pb_scan`).
   *Test Pattern* sends verifiable test tiles instead of files, for measuring the channel.
2. **Optical Link** – profile (from the core, most robust first: safe, sturdy,
   prototype, robust, balanced, fast, dense, extreme; **sturdy** is preselected),
   error-correction strength (Reed–Solomon parity: profile default, 16, 32, 48
   or 64), data frame rate (60 / 30 / 20 / 15 / 10 / 5 fps, i.e. a new frame every
   1 / 2 / 3 / 4 / 6 / 12 refreshes of a 60 Hz display; **10** is preselected),
   pixel scale (screen pixels per frame pixel; automatic = 2 on a Retina panel)
   and *Stop after* (until stopped, or 1.5× / 2× / 3× / 5× the source data).
   *safe* and *sturdy* define their cells in modules (2 and 4/3 of the frame's
   320 × 180 grid), so the cell is about as large on every display and at every
   pixel scale: on a 1920 × 1080 display 12 and 8 pixels; on the built-in
   3024 × 1964 panel at 2× (a 1280 × 720 frame shown on 2560 × 1440 pixels,
   module 8 pixels) 16 and 12 pixels. The other profiles define cells in frame
   pixels, so there the pixel scale multiplies the cell size.
3. **Display** – every attached screen with its pixel size and refresh rate. An
   external screen is preselected when there is one. Warnings appear if the
   screen is not 60 Hz, is in a scaled (non 1:1) mode, or is smaller than 640 × 360 px.
4. **Prepare** – packs the data for that profile and display size (off the main
   thread; large inputs take seconds). The session ID, active region, archive
   size, one-pass time and the two nominal bitrates appear. Changing the files,
   profile, error correction or the display's pixel size discards the session.
5. **Start** – a black borderless window covers the chosen screen above the menu
   bar and Dock, the cursor is hidden and display sleep is blocked. **Esc or a
   click on that screen stops**; so does *Stop* in the control window (visible
   when it is on another screen).

While transmitting the control window shows the data-frame counter, the
measured presentation rate, late frames, dropped refreshes and *Stream sent*.

### What the numbers mean

- **Raw optical bitrate** = `raw_bits_per_frame × data fps`;
  **Max transport bitrate** = `payload_bytes_per_frame × 8 × data fps`.
  Both are upper bounds of the link (every frame captured and decoded), not achieved throughput.
- **Stream sent** = `frames × tiles / source_symbols`. Below 1 it reads
  "pass 1: 62 %" (source symbols still being shown for the first time); after
  that "1.4× the source data (repair symbols)".
- There is **no completion percentage**. The link is one-way; the transmitter
  cannot know what the receiver has decoded. Watch the receiver.
- **Late frames**: data frames whose pixels were not rendered and uploaded when
  they were due; the previous frame stays up for the extra refreshes (a frame is
  never shown for less than its hold time).
- **Dropped refreshes**: display-link callbacks that never arrived, drawables
  that could not be obtained, or drawables that Metal reports as never presented.

## How output stays pixel-exact

- The CAMetalLayer's drawable is the screen's backing pixel size with
  `contentsScale` equal to the screen's scale: one texel per backing pixel.
- The frame is a `.bgra8Unorm` texture (not sRGB) drawn into a `.bgra8Unorm`
  drawable with a NEAREST sampler through a viewport that is exactly the region
  rectangle, centred on black; no blending.
- `layer.colorspace = nil`: per `CAMetalLayer.h`, "If nil, no colormatching
  occurs", so values are not converted into the display profile. EDR is off.
- Pacing counts refreshes of that screen's display link (CADisplayLink from
  `NSScreen` on macOS 14+, CVDisplayLink on 13) on a dedicated thread; the layer
  presents with `displaySyncEnabled`. A drawable is presented once per data
  frame, not once per refresh: presenting every refresh made the display-link
  thread wait in `nextDrawable()` whenever the window server was a frame behind,
  which on the 120 Hz built-in panel was measured to drop every third callback
  (80/s) and stretch each data frame from 4 to 6 refreshes (30 → 20 data fps).
  The next data frame is only put up once the current one has been on the glass
  (per the drawable's `presentedTime`) for its hold time, give or take half a
  refresh. Frames are rendered up to four ahead on a background queue into
  buffers and textures allocated once.

## Command-line checks

The app binary doubles as a test tool. Only `--transmit-test` opens a visible window.

```sh
BIN="apps/macos-transmitter/build/Build/Products/Release/PhotonBridge Transmitter.app/Contents/MacOS/PhotonBridge Transmitter"
"$BIN" --selftest <path> [--profile NAME] [--display WxH] [--bench FRAMES]
"$BIN" --list-displays
"$BIN" --windowtest
"$BIN" --ticktest [--seconds N] [--legacy]
"$BIN" --enginetest <path> [--seconds N] [--fps F] [--display WxH] [--profile NAME] [--legacy]
"$BIN" --snapshot-ui <out.png> [--source PATH] [--dark]
"$BIN" --transmit-test [PROFILE] [--seconds N] [--fps F] [--scale 0|1|2|3|4] [--freeze [--frame N]] \
                       [--dump-frame FILE] [--display-id ID] [--every-refresh]
```

- `--selftest` (CI-friendly, exit 0 on success): enumerates profiles, scans and
  packs `<path>`, prints the session info, renders three frames, checks that
  rendering is deterministic and that bad arguments are rejected, creates a test
  pattern, and draws a frame through the production Metal path into an offscreen
  texture, comparing every byte with the core's output (skipped without a Metal device).
- `--windowtest`: builds the transmission window and layer for each screen
  without showing them and checks level, frame, drawable size, scale, pixel
  format and colour space.
- `--ticktest`: display-link cadence of the main screen (`--legacy` forces the
  CVDisplayLink path used on macOS 13).
- `--enginetest`: the real pacing / render / upload pipeline against a Metal
  layer that is not in any window; reports frames, late frames and render times.
- `--snapshot-ui`: renders the control window's view to a PNG.
- `--transmit-test`: **shows the full-screen test pattern** through the production
  window and engine for N seconds (default 3, at most 5; Esc or a click stops
  it), then prints the window / layer / screen state and what the display link
  and the drawables' presentation times really did (refresh rate, data-frame
  cadence histogram, time spent in `nextDrawable()`). `--scale 0` is the app's
  automatic pixel scale. `--freeze` holds one frame so that a screenshot
  (`screencapture -x shot.png` while it is up) can be compared with
  `--dump-frame` (raw BGRA of that frame) by
  `cargo run --release -p photon-benchmark --example screen_decode -- shot.png --ref FILE --ref-w W --ref-h H --scale M`,
  which also runs the receiver's decoder on the screenshot. `--every-refresh`
  selects the old present-on-every-refresh pacing for comparison.

## Limitations

- **Verified on screen only up to the framebuffer.** On a MacBook Pro's built-in
  3024 × 1964 XDR panel a screenshot of the running window is byte-identical to
  the core's frame (pixel scale 1 and 2), everything around it is (0,0,0), and
  the receiver's decoder reads every tile from the screenshot; the cadence on
  the glass was measured from presentation timestamps. What the panel then emits
  (pixel response time, local dimming, colour) has not been measured with a camera. Exact 1:1 pixel mapping on a
  physical external 1080p panel, the vsync cadence of on-screen presentation
  (including the "presented time" based rate and dropped-refresh figures), and
  multi-display behaviour still need to be confirmed with a monitor and the receiver.
- **Scaled display modes blur the code.** macOS "More Space"/"Larger Text"
  modes and non-native resolutions resample the framebuffer. Use the panel's
  native resolution (or its exact HiDPI half). The app warns when the current
  mode is not the display's native one; if a monitor does not report a native
  mode the app can only say that it could not confirm it.
- **After the framebuffer, the app has no control**: True Tone, Night Shift,
  the display profile's calibration curves, HDR mode, "sharpness"/overdrive/
  dynamic-contrast processing in the monitor and chroma subsampling (4:2:2 /
  4:2:0 over HDMI) all alter what the camera sees. Turn them off and use RGB 4:4:4.
- **60 Hz is the design point.** On other refresh rates each data frame is held
  for `round(refresh / fps)` refreshes, so the real data rate may differ from the
  label (the warning states the actual figure). On a ProMotion panel the display
  link is asked for the maximum rate and counted at that rate. If macOS delivers
  fewer callbacks than the mode's nominal rate (Low Power Mode is expected to cap
  ProMotion at 60 Hz; not tested here), each frame is held proportionally longer
  than labelled; the measured rate in the control window shows it.
- **Render time bounds the frame rate.** `pb_tx_render` is serialised inside the
  core and its duration varies with system load; if it cannot keep up, frames
  are counted as late and shown longer. Four frames of look-ahead absorb short spikes.
- **Preparing cannot be cancelled or show progress**; the core call is one
  blocking function. Entries the core skipped are counted, not named.
- **Memory**: six textures of region size are kept (about 50 MB at 1920 × 1080,
  200 MB at 3840 × 2160), plus the packed archive inside the core.
- On a single-display Mac the transmission window covers the control window, so
  live statistics are only visible afterwards (the last values are kept).
- Apple silicon only; no Intel slice is built.
