# Installation and use

## Requirements

| Component | Needs |
|---|---|
| Core, tests, benchmarks | Rust 1.89 or newer (`rustup`), any of macOS, Linux, Windows |
| Windows transmitter | Windows 11, Rust with the MSVC toolchain (Visual Studio Build Tools, "Desktop development with C++"), a GPU with DirectX 12 or Vulkan |
| macOS transmitter | macOS 13 or newer on Apple silicon, Xcode 15 or newer, [XcodeGen](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`) |
| iOS receiver | Xcode 15 or newer, an Apple developer account (a free one is enough to install on your own phone), iOS 17 or newer |

Developed and compiled with Rust 1.96 and Xcode 27 on an Apple M4 Pro.

## 1. Core: build and test

```sh
cargo test --workspace --release     # unit tests + end-to-end transfers through a simulated camera
cargo build --release --workspace
```

`scripts/test-all.sh` runs the same tests plus the desktop transmitter's frame
self-test.

## 2. Windows transmitter

On the Windows 11 laptop:

```powershell
cd apps\windows-transmitter
cargo build --release
.\target\release\photonbridge-transmitter.exe
```

Check before the first run: display at its native resolution and 60 Hz;
HDR off; Night light off; no GPU-driver sharpening or scaling.

The same crate builds and runs on macOS and Linux (`cargo run --release`),
which is how it was compiled and smoke-tested here. **It has not been run on
Windows.**

Self-test without a window:

```sh
photonbridge-transmitter --selftest path/to/file     # session summary, frame checksums
photonbridge-transmitter --gpu-selftest              # the GPU path reproduces frames byte for byte
```

The block headed `reference frames` (test pattern, fixed session id, one line
per profile) must be identical on every machine; compare it between the
Windows laptop and the Mac to confirm that both show the same frames. The
per-file checksums differ from run to run, because the archive records its
creation time.

From macOS or Linux, `./build.sh check-windows` type-checks the Windows code
paths. It does not produce an `.exe`.

## 3. Apple static library

Both Apple apps link the Rust core as `PhotonCore.xcframework`.

```sh
rustup target add aarch64-apple-darwin aarch64-apple-ios aarch64-apple-ios-sim
scripts/build-apple.sh               # writes target/apple/PhotonCore.xcframework
```

## 4. macOS transmitter

```sh
cd apps/macos-transmitter
./build.sh                           # xcodegen + xcodebuild, Release
open build/Build/Products/Release/*.app
```

Connect the external 1080p monitor first. In System Settings › Displays give
it its native resolution (not a scaled "looks like" mode), 60 Hz, and turn off
True Tone, Night Shift and HDR for it.

## 5. iOS receiver

```sh
cd apps/ios-receiver
./build.sh                           # checks that it compiles for simulator and device (unsigned)
xcodegen && open *.xcodeproj         # then: select your team under Signing & Capabilities, choose your iPhone, Run
```

The first launch asks for camera access. The app has no network code and
requests no network permission.

Received folders appear in the Files app under *On My iPhone › PhotonBridge*
and can be shared from the app.

## 6. A transfer

1. **Transmitter.** Drop files or folders on the window. Keep the defaults
   for a first link (profile *sturdy*, 10 data frames per second; if nothing
   decodes, *safe* at 5-10) and pick the display. Press **Prepare**, then **Start**. The display goes fullscreen
   with the coded frames.
2. **Receiver.** Hold or mount the phone 30-40 cm from the screen in
   landscape so that the frame fills most of the picture. The outline turns
   green when tiles decode; the progress bar shows the share of the data
   actually received.
3. **Done.** The phone verifies every file's SHA-256 and only then reports
   success, with the measured transport rate and verified goodput. Stop the
   transmitter (Esc); it cannot know that the receiver has finished.

For first use on new hardware follow the step-by-step in
`troubleshooting.md` ("First light").

### Profiles

| Profile | Cells | Colours | Max transport at 30 / 60 data frames per second | Use |
|---|---|---|---|---|
| safe | 2 modules (12 px at 1080p) | 2 | 0.31 / 0.62 Mbit/s; 104 kbit/s at 10 | Fallback: screen small in the picture, soft focus. 1 MB in 77 s at 10 frames per second |
| sturdy | 4/3 module (8 px at 1080p) | 2 | 0.71 / 1.43 Mbit/s; 238 kbit/s at 10 | **Default.** First link. 1 MB in 34 s at 10 frames per second |
| prototype | 4 px | 2 | 2.8 / 5.7 Mbit/s | Sharp image, screen fills the picture |
| robust | 4 px | 8 | 8.4 / 16.7 Mbit/s | Hand-held, poor focus, 50 cm |
| balanced | 3 px | 8 | 15.2 / 30.4 Mbit/s | The fast setting most of the simulations use |
| fast | 2 px | 8 | 33.6 / 67.3 Mbit/s | Stand, exact focus |
| dense | 3 px | 64 | 27.4 / 54.7 Mbit/s | Experimental: needs a very sharp image |
| extreme | 2 px | 64 | 54.8 / 109.7 Mbit/s | Experimental: fails even the simulated nominal channel |

"Max transport" is what the frame layout can carry if every tile of every
frame is received. It is an upper bound, not a measured rate.

## 7. Benchmarks

```sh
scripts/run-benchmarks.sh --quick    # a few minutes
scripts/run-benchmarks.sh            # full suite, about an hour
```

Results go to `benchmarks/results/`. They are simulations; see
`performance.md`.

## 8. Release build

```sh
scripts/build-release.sh             # builds everything this machine can build into dist/
```
