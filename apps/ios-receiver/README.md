# PhotonBridge receiver (iOS)

Native iPhone receiver for PhotonBridge, the one-way optical file link: a
computer screen shows coded frames, the iPhone camera reads them and rebuilds
the files on the device. There is no network code and no network entitlement
in this app; the camera is the only input.

The app is a thin SwiftUI/AVFoundation shell. Detection, perspective
correction, calibration, demodulation, Reed-Solomon, fountain decoding,
SHA-256 verification and file extraction all run in the Rust core
(`crates/photon-ffi`, linked as `target/apple/PhotonCore.xcframework`). The
two planes of each 420f camera buffer are passed to `pb_rx_push_nv12`
directly: no copy, no BGRA conversion, no video encoding.

## Requirements

- Xcode with the iOS SDK (built here with Xcode 27.2, Swift 6 language mode)
- [XcodeGen](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`)
- Rust with the `aarch64-apple-ios` and `aarch64-apple-ios-sim` targets, only
  if the xcframework has to be rebuilt (`scripts/build-apple.sh`)
- iOS 17.0 or later, iPhone only. Developed for the iPhone 17 Pro Max.

## Build

```sh
./build.sh          # xcframework check, xcodegen, simulator + device builds (unsigned)
./build.sh test     # the same, then the unit tests on a simulator
```

`build.sh` runs:

```sh
xcodegen generate --spec project.yml
xcodebuild -project PhotonBridge.xcodeproj -scheme PhotonBridge -sdk iphonesimulator \
    -destination 'generic/platform=iOS Simulator' build CODE_SIGNING_ALLOWED=NO
xcodebuild -project PhotonBridge.xcodeproj -scheme PhotonBridge -sdk iphoneos \
    -destination 'generic/platform=iOS' build CODE_SIGNING_ALLOWED=NO
```

Products land in `build/DerivedData/Build/Products/`. The simulator build is
arm64 only (the Rust core has no x86_64 simulator slice). For the tests,
`PB_TEST_DESTINATION` picks the simulator, for example
`PB_TEST_DESTINATION='platform=iOS Simulator,name=iPhone 18 Pro' ./build.sh test`.

`PhotonBridge.xcodeproj` and `Support/Info.plist` are generated from
`project.yml`; edit `project.yml`, not the project.

## Install on your iPhone

The unsigned device build from `build.sh` cannot be installed. Sign with your
own team:

1. `xcodegen generate`, then open `PhotonBridge.xcodeproj` in Xcode.
2. Target **PhotonBridge** > **Signing & Capabilities**: tick *Automatically
   manage signing* and choose your team. If the bundle identifier
   `dev.photonbridge.receiver` is taken for your team, change it to one of
   your own.
3. Connect the iPhone (Developer Mode on), select it as the run destination
   and press Run. A free Apple ID works; its builds expire after seven days.

From the command line, with a team id:

```sh
xcodebuild -project PhotonBridge.xcodeproj -scheme PhotonBridge \
    -destination 'platform=iOS,name=<your iPhone>' \
    PB_DEVELOPMENT_TEAM=XXXXXXXXXX -allowProvisioningUpdates build
```

Use a Release configuration for real measurements (`-configuration Release`);
the Rust core is always optimised, the Swift shell is not in Debug. The debug
menu exists only in Debug builds.

## Use

1. Start a transmission on the computer and leave its window fully visible.
2. Open PhotonBridge on the iPhone and allow camera access.
3. Hold the phone in **landscape**, parallel to the screen, so the coded frame
   fills most of the preview. An outline appears over the four finder marks:
   yellow means the frame is found but nothing decodes yet, green means tiles
   are decoding. Portrait decodes too, but landscape gives about 1.8x more
   camera pixels per cell.
4. Keep it still until the status card reads **Verified · Complete**. The
   progress bar is the decoder's own figure (share of the needed fountain
   symbols held), not a timer.
5. The results screen lists the files. Tap one for a preview, share a file or
   the whole folder, or find the folder in the Files app under
   **On My iPhone › PhotonBridge › PhotonBridge-<session>**.
6. **Receive another** resets the decoder and starts searching again. A
   transfer that was already received and verified is not received a second
   time: if the computer is still looping it, the card says "This transfer
   was already received. Start a new one on the computer to receive again."

The status card always shows one line about what the camera really delivers,
for example `3840x2160 420f · cap 59 fps · dec 41 fps · 12 ms · 5.3 px/cell ·
rejected 0`: the size and pixel format of the last delivered buffer, capture
and decode rate, decode time per frame, camera pixels per data cell, and the
number of frames the decoder refused. The line turns red, with the reason, as
soon as frames are rejected. Below about 3.5 px/cell a red hint appears: "Too
dense for this distance: move closer, hold the phone in landscape, or pick a
larger-cell profile on the computer".

"Complete" is only ever shown after every file passed its SHA-256 check. A
transfer that was reassembled but failed verification is shown as **Failed**
with the decoder's message, and nothing is presented as received.

### Controls (slider button)

- **Frame-rate target** 120 / 60 / 30 fps (default 60) and **largest size**
  4K / 1080p (default 4K). The app enumerates the formats the camera reports
  and picks the largest 16:9 8-bit 420f format that reaches the target,
  preferring the widest field of view (the full sensor, not a cropped
  readout); the frame rate wins over the size. If the request cannot be met
  it falls back and says what it chose, in a visible "Capture format" note.
  4K at 120 fps is never assumed to exist. Only 420f (else 420v) is used: if
  the camera or the video output offers neither, the app shows a camera error
  instead of guessing.
- **Auto-tune on lock** (on by default): focus is never frozen. It stays on
  continuous autofocus, restricted to the near range. Once at least half the
  tiles of a frame have been decoding for about a second, white balance is
  locked at its current gains and exposure switches to 1/250 s with the ISO
  scaled from the auto-exposure values so the brightness is kept. If the
  format's ISO range cannot do that, the shutter is lengthened just enough and
  the note says so. If not one tile decodes for 1.5 s afterwards (lock lost,
  or locked with nothing decoding), exposure and white balance go back to
  automatic and it tunes again when tiles decode; after three such reverts
  with the frame still locked it stays automatic for that transfer. While
  exposure is automatic it runs with a -0.7 EV bias so a bright screen in a
  dark room is not clipped.
- **Exposure** Auto, or Manual with 1/250 – 1/2000 s and an ISO slider limited
  to the active format's range.
- **Focus** continuous, Lock (at the current lens position) or Manual (lens
  position slider; 0 is near, 1 is far, it is not a distance). The minimum
  focus distance is shown when the camera reports one.
- **White balance** Auto or locked at the current gains.
- **Geometric distortion correction** toggle where supported (on by default).
- **Cell-grid equaliser**: a decoder option; changing it restarts the decoder.

### Diagnostics (pulse button) and Formats (list button)

Diagnostics shows the delivered buffer (size, FourCC, planes), the active
format (size, frame rate actually set, binned or not, field of view),
measured capture and decode rate, decode time per frame,
frames dropped by capture, frames seen / locked, tile success rate (failed
tiles are counted for every locked frame, also before a transfer starts),
display-frame loss, channel byte error rate, camera pixels per display pixel
and per cell, the detected profile and the thermal state. In test-pattern mode it shows the
verified test bytes per second. Files, bytes, transfer seconds, transport
Mbit/s and verified goodput Mbit/s appear only after a verified transfer.

**Save diagnostic capture (8 frames)**, at the top of the panel and present
in Release builds too, writes the next 8 camera frames exactly as the decoder
received them (every plane with its row padding) plus the camera state, the
receiver statistics and the per-frame decode result to
`Documents/Diagnostics/capture-YYYYMMDD-HHMMSS.pbcap` (about 12 MB per 4K
frame). **Save spread capture** keeps every 6th frame instead, so the capture
spans several display frames. A share button appears for the saved file; it
is also in the Files app under **On My iPhone › PhotonBridge › Diagnostics**,
or copy it to the Mac with

```sh
xcrun devicectl device copy from --device <name|udid> --domain-type appDataContainer \
    --domain-identifier dev.photonbridge.receiver --source Documents/Diagnostics --destination ./pbcap
```

and replay it through the desktop decoder (prints the decoder's findings per
frame next to the phone's and writes a PNG of each frame):

```sh
cargo run --release -p photon-benchmark --example pbcap_replay -- ./pbcap/capture-<stamp>.pbcap
```

**Formats** lists every format the camera reports (size, frame-rate ranges,
field of view, binned, pixel format, ISO and shutter limits) with Copy and
Share, so the real capabilities of the phone can be recorded.

## Positioning tips

- Use a tripod or lean the phone against something. Hand-held works for small
  transfers only.
- Prefer landscape. The decoder tries all four rotations, so portrait locks
  and decodes as well, but the 16:9 frame then has to fit the short side of
  the sensor: landscape gives about 1.8x more camera pixels per cell.
- Fill the preview with the coded frame, but keep all four corner marks
  inside it. Watch "px/cell" in the status card: it has to stay above about
  3.5, higher is better, and dense profiles need more of it.
- Stay beyond the camera's minimum focus distance (shown in the controls;
  expect roughly 15–20 cm on recent Pro phones). Too close cannot be focused.
- Square on to the screen, with no reflections of lamps or windows on it.
  Dim the room rather than the screen.
- If the outline stays yellow (locked, nothing decodes), try a lower
  frame-rate target, the 1080p limit, or a more robust transmitter profile.
- Long sessions heat the phone. When the thermal state reaches "serious" the
  system may throttle or pause the camera; take the case off and let it cool.

## Simulator and self-checks

The simulator has no camera. The app starts, shows **Camera unavailable**, and
history and the debug tools keep working. Debug builds add a bug-icon menu:

- **Decode images from Photos / Files**: runs still images (photos of a
  transmitting screen) through `pb_rx_push_bgra`, in order.
- **Loopback transfer (files)** and **Loopback test pattern**: the
  transmitter half of the Rust core renders coded frames in memory and they
  are fed straight back into the receiver. This exercises the whole decode,
  verify and results path. The frames never pass through any optics and the
  timestamps are synthetic, so the rates it shows are not link measurements;
  the results screen says so.
- **Link check**: `pb_version`, `pb_rx_create`, `pb_rx_status`, `pb_rx_free`.
  It also runs at every Debug launch and logs a `LINKCHECK` line.

Launching with `-PBSelfTest files` (or `pattern`) runs the loopback at start
and writes `SELFTEST PASS` or `SELFTEST FAIL` to the unified log (subsystem
`dev.photonbridge.receiver`).

`Tests/` holds unit tests for the format selection and for the loopback
through the C interface on the iOS simulator slice.

## Layout

```
project.yml                 XcodeGen spec (bundle id, Info.plist keys, xcframework)
build.sh                    xcframework check + xcodegen + both builds
Sources/App                 app entry
Sources/Core                PhotonDecoder (FFI wrapper), ReceiverEngine (per-frame logic)
Sources/Camera              format selection, AVCaptureSession, manual controls
Sources/Model               ReceiverModel (main-actor state), TransferStore (files, history)
Sources/UI                  preview + overlay, status card, panels, results, history
Sources/Debug               debug menu, still-image decode, loopback self-test (DEBUG only)
Tests                       unit tests
```

## Limitations

- Nothing here has been run on a physical iPhone by the author of this
  target. Format availability (including 4K at 120 fps through a video data
  output), binning and field of view at high frame rates, manual exposure and
  focus behaviour, the real decode rate against the capture rate, and thermal
  behaviour all have to be read off the device. The Formats sheet and the
  Diagnostics panel exist for exactly that.
- Decoding is synchronous on the capture queue. If a frame takes longer than
  the frame interval, AVFoundation drops the late frames; "frames dropped by
  capture" counts them.
- Verification and file writing happen inside the decoder call that completes
  the transfer, so there is no separate "verifying" phase to show; for large
  transfers the preview may stall for that moment.
- Portrait works but costs resolution (about 1.8x fewer camera pixels per
  cell than landscape); the status card shows a hint.
- A transmitter that keeps looping a session that was already received and
  verified is ignored after **Receive another** (the status card says so). A
  session that failed or was incomplete can be received again.
- One transfer at a time; nothing is resumed across app launches.
- No x86_64 simulator support.
