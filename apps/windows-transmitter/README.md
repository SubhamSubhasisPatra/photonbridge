# PhotonBridge Transmitter (Windows)

The sending half of PhotonBridge on a PC: it shows files as a stream of coded
frames on a display, and the iPhone app reads them with its camera. Nothing
travels in the other direction: no network, no cable, no acknowledgement.

It is a native Rust program (`eframe`/`egui` control window, `winit` + `wgpu`
transmission window). All packing, error correction and frame rendering comes
from the shared core crates in `../../crates` (`photon-renderer`,
`photon-codec`, `photon-archive`), the same code the macOS transmitter uses,
so both platforms put identical frames on the screen. This crate only decides
*what* to send and gets the rendered pixels onto the glass unmodified.

Target: Windows 11, x64, 1920x1080 at 60 Hz. The code also builds and runs on
macOS, which is how it is compiled and smoke-tested during development.

> **Status: never run on Windows.** The program was developed and tested on
> macOS (Apple silicon) and type-checked for `x86_64-pc-windows-msvc`. No
> Windows executable has been linked or run yet. See [Verification](#verification-status).

## Build

Prerequisites on Windows:

1. [rustup](https://rustup.rs) with the stable MSVC toolchain
   (`rustup default stable-x86_64-pc-windows-msvc`). Rust 1.95 or newer;
   developed with 1.96.
2. Visual Studio Build Tools 2022 with the **Desktop development with C++**
   workload (linker, Windows SDK, and the C compiler that builds the bundled
   zstd sources).

```powershell
cd apps\windows-transmitter
cargo build --release            # or: .\build.ps1
.\target\release\photonbridge-transmitter.exe
```

`.\build.ps1 -SelfTest` builds and then runs both self-tests described below.
`.\build.ps1 -Test` also runs the unit tests.

This directory is deliberately not part of the repository's Cargo workspace:
it has its own `Cargo.lock` and `target\` so that the GUI stack does not slow
down the core crates' builds. The GUI dependencies are pinned exactly
(`eframe`/`egui` 0.38.1, `wgpu` 30.0.2, `winit` 0.30.13, `rfd` 0.18.0); they
have to move together because the control window and the transmission window
share one event loop and one `wgpu` crate.

On macOS: `./build.sh` (release build), `./build.sh test`, `./build.sh selftest`,
`./build.sh check-windows` (type-check for Windows, see below).

## Use

1. **Source.** Drop files or folders on the window, or use *Add files…* /
   *Add folder…*. The summary shows files, folders and total size. Or switch
   to **Test pattern** to measure the channel without any files.
2. **Link settings.**
   - *Display*: the monitor that will show the frames (the primary one by
     default), with its pixel size, refresh rate and scaling.
   - *Optical profile*:

     | profile | cells | colours | notes |
     |---|---|---|---|
     | safe | 2 modules (12 px at 1080p) | black/white | fallback when nothing decodes: screen small in the picture, soft focus. 1296 bytes per frame, 1 MB in 77 s at 10 fps |
     | **sturdy** | 4/3 module (8 px at 1080p) | black/white | default. 2976 bytes per frame at 1080p, 1 MB in 34 s at 10 fps |
     | prototype | 4 px | black/white | needs a sharp image of a screen that fills the picture |
     | robust | 4 px | 8 | tolerant of distance, focus, glare |
     | balanced | 3 px | 8 | the usual choice once the link is proven |
     | fast | 2 px | 8 | needs a sharp, steady image |
     | dense | 3 px | 64 | needs accurate colour |
     | extreme | 2 px | 64 | research setting |

     They are listed most robust first. *safe* and *sturdy* size their cells
     in modules (the frame is 320 x 180 modules on every display), the others
     in display pixels.

   - *Error correction*: Reed-Solomon parity bytes per codeword
     (profile default, or 16 / 32 / 48 / 64). More parity survives more
     damaged cells and carries less data.
   - *Data frame rate*: 60 / 30 / 20 / 15 / 10 / 5 fps, i.e. each data frame
     is held for 1 / 2 / 3 / 4 / 6 / 12 display refreshes. Default 10 fps. The iPhone must
     catch every data frame at least once, so slower is safer.
   - *Stop after*: until stopped, or automatically after 1.5x / 2x / 3x / 5x
     the source data has been shown.
3. **Prepare.** Packs and compresses the selection and sets up the fountain
   code on a worker thread. Afterwards the session card shows the session id,
   archive size against original size, the time one pass over the data takes,
   and two nominal rates:
   - **raw optical bitrate**: data cells x bits per cell x data frames per second;
   - **max transport bitrate**: payload bytes per frame x 8 x data frames per
     second, i.e. what would arrive if every tile of every frame were decoded.

   Both are upper bounds of the link, not achieved throughput. What the
   receiver actually achieves is shown on the receiver.
4. **Start transmission.** The selected display goes black and shows the
   frames fullscreen, without a cursor. **Esc or a mouse click stops** and
   returns to the control window (so does the Stop button if the control
   window is on another display).

While transmitting, the control window shows the data-frame counter, the
measured presentation rate, the late-frame count and how much of the stream
has been sent: `pass 1: 62 %` while the source symbols go out for the first
time, then a multiple such as `1.4x (repair symbols)`.

There is deliberately **no completion percentage**. The link is one-way, so
the transmitter cannot know what the receiver has decoded. Watch the receiver
for completion, then stop. The stream never ends by itself (unless *Stop
after* is set): after the first pass every further frame carries new repair
symbols, and any sufficiently large set of frames reconstructs the files.

### Display settings to check on Windows

The frame is drawn 1:1 in physical pixels whatever the scaling setting is, so
**display scaling (100 %, 125 %, 150 % …) does not matter**. These do:

- **Resolution**: the panel's native resolution. A non-native mode makes the
  panel or GPU rescale the image, which blurs the cells.
- **Refresh rate 60 Hz** (Settings > System > Display > Advanced display).
  The app warns otherwise; at other rates the frame rates scale with the
  refresh rate. Turn *Dynamic refresh rate* off.
- **HDR off** (Settings > System > Display > Use HDR). In HDR mode Windows
  tone-maps SDR content and the colour levels are no longer the ones sent.
- **Night light off**, and no f.lux or similar. They tint every pixel.
- **"Automatically manage colour for apps" off** if the display offers it
  (Advanced display), for the same reason as HDR.
- **No GPU scaling or image sharpening** in the Intel / NVIDIA / AMD control
  panel (integer scaling, "image sharpening", RSR/NIS, "vivid" colour
  enhancement, adaptive contrast, panel self refresh tweaks).
- Brightness high and steady: no adaptive brightness, no content-adaptive
  brightness control (Settings > System > Display > Brightness).
- Laptop on mains power, so the GPU does not throttle and the panel does not
  dim. The app keeps the display awake while transmitting.

Black/white and 8-colour profiles tolerate mild colour processing because the
receiver calibrates on pilot cells in every tile. The 64-colour profiles
(*dense*, *extreme*) depend on evenly spaced levels and need all of the above.

## Command line

```text
photonbridge-transmitter [PATH...]
    Open the control window, optionally with files/folders preselected.

photonbridge-transmitter --selftest PATH [--profile NAME] [--display WxH] [--session HEX]
    No window. Prepare PATH, render three frames, print the session summary
    and FNV-1a 64-bit checksums of the RGBA pixels, exit 0.

photonbridge-transmitter --gpu-selftest
    No window. Render frames through the presentation pipeline into an
    offscreen target and verify that every byte arrives unchanged.
```

`--selftest` covers everything up to the GPU. Two kinds of checksum come out:

- `frame N fnv1a64`: frames of the given file. These are **only comparable
  between two runs that pack an identical archive**. The archive records its
  creation time and each file's modification time and permissions, so frame 0
  usually differs from run to run and from machine to machine.
- `reference frames`: frame 0 of a test-pattern session with a fixed session
  id, for every profile at 1920x1080. These depend on nothing but the code.
  **Compare these lines between the Windows and the macOS build** to confirm
  that both render identical frames:

  ```text
  safe      fnv1a64 : c29db2026a50ba65
  sturdy    fnv1a64 : 6bc4f7372e85c7a5
  prototype fnv1a64 : 6c92952664a7ae25
  robust    fnv1a64 : 213a78941e341665
  balanced  fnv1a64 : fcc3c080db5d6693
  fast      fnv1a64 : 40bf9303db0c10ed
  dense     fnv1a64 : 7f21aa18a116f9ea
  extreme   fnv1a64 : 32bca0505afdb3f5
  ```

  (values from the macOS arm64 build at the time of writing; they change
  whenever the frame format changes, so compare builds of the same commit).

`--gpu-selftest` pushes real frames and a ramp of all 256 levels per channel
through the same shader and pipeline the transmission window uses, into
offscreen `Bgra8Unorm` and `Rgba8Unorm` targets, reads them back and compares
every pixel, including the black border when the target is larger than the
frame. It proves the pipeline up to the swapchain image; it cannot see what
the compositor, the GPU's output stage or the panel do afterwards.

The release executable is a GUI-subsystem program (no console window). When a
command-line mode is started from a terminal it attaches to that terminal,
but PowerShell does not wait for GUI programs, so pipe the output to make it
wait: `.\photonbridge-transmitter.exe --selftest file.bin | Out-Host`.
Exit codes: 0 success, 1 failure, 2 bad arguments.

Setting `WGPU_BACKEND=vulkan` (or `dx12`) overrides the graphics backend for
troubleshooting; the default on Windows is Direct3D 12.

## How the frame reaches the screen

- **Own window, own swapchain.** The transmission window is a plain `winit`
  window in borderless fullscreen on exactly the selected monitor, with its
  own `wgpu` surface. It is not an egui viewport: egui's image path filters,
  tints, gamma-handles and dithers, none of which is specified to be
  byte-exact (`src/gpu.rs` has the full reasoning).
- **No colour conversion.** The frame is uploaded as an `Rgba8Unorm` texture
  and drawn into an 8-bit `Unorm` swapchain (`Bgra8Unorm` in practice), so
  there is no sRGB decode or encode anywhere and `byte -> byte/255 -> byte`
  is exact. Blending is off.
- **1:1 pixels.** The fragment shader reads the texture with `textureLoad` at
  integer coordinates derived from the fragment position: no sampler, so no
  filtering and no half-texel error. The swapchain has the window's physical
  pixel size, so the monitor's scale factor never enters. The frame is
  centred on whole pixels; the rest is black.
- **Pacing.** A dedicated presentation thread drives the swapchain in
  `PresentMode::Fifo` (vsync). One loop iteration is one refresh; the data
  frame advances every *hold* refreshes. The next frame is rendered right
  after the current one is submitted, into buffers allocated once.
- **Late frames** are refreshes that came more than 1.5 refresh periods after
  the previous one. The count is an indicator of hitches measured on the CPU
  side, not an exact tally of repeated refreshes. A late frame only costs
  time: no particular frame has to be seen.

Development aid: `--ui-snapshot OUT.bmp [PATH...]` opens the control window,
prepares the given paths if any, saves one screenshot of the window as a BMP
file and quits. It never starts a transmission.

Source layout: `main.rs` (command line), `ui.rs` (control window), `host.rs`
(event-loop glue and the transmission window), `present.rs` (presentation
thread), `gpu.rs` (blit pipeline and its self-test), `session.rs`,
`link.rs`, `keepawake.rs`, `util.rs`.

## Verification status

Done on macOS 27 / Apple M4 Pro, Rust 1.96:

- `cargo build --release`, `cargo test` (19 tests, including headless runs of
  the whole control UI) and `cargo clippy` are clean.
- `--selftest` and `--gpu-selftest` pass; the GPU pipeline is byte-exact into
  offscreen Metal targets.
- The control window was launched and screenshotted; a small windowed
  presentation run confirmed that the vsync loop presents and counts frames.
- `./build.sh check-windows` type-checks the whole program, Windows-only code
  included, for `x86_64-pc-windows-msvc`.

Not done, and therefore unverified:

- **The program has never been linked or run on Windows.** A plain
  `cargo check --target x86_64-pc-windows-msvc` on macOS stops in the build
  script of `zstd-sys`, which compiles C code and needs the MSVC C headers.
  `check-windows` works around that for type-checking only, by letting the
  build script "find" zstd through a stub pkg-config file; nothing is
  compiled or linked for zstd in that mode.
- Exact 1:1 pixel mapping on a real Windows panel, vsync cadence and the
  late-frame behaviour under Direct3D 12 / DWM, and byte-exact colour output
  after the Windows compositor and the GPU output stage.
- Fullscreen on a specific monitor, cursor hiding, Esc / click handling,
  keep-awake, drag-and-drop, the file dialogs, multi-monitor and mixed-DPI
  set-ups, and console attachment of the command-line modes on Windows.

First things to do on a Windows machine: `.\build.ps1 -SelfTest`, compare the
`reference frames` lines with the list above, then start a **Test pattern**
transmission with the default *sturdy* profile and check with a magnifier (or the
receiver's statistics) that cells are sharp, unscaled squares.

## Limitations

- One-way link: no receiver feedback, hence no real progress indication.
- The whole selection is packed into memory before the first frame; very
  large inputs need correspondingly much RAM and preparation time.
- The frame is sized for the selected display when the session is prepared.
  Changing the display, its resolution, the profile or the parity requires
  preparing again (the app drops the stale session by itself).
- The display's refresh rate is taken as reported by Windows; data frame
  rates are that rate divided by 1 to 4. The app warns when it is not 60 Hz
  but does not switch display modes.
- Late frames are estimated from CPU-side timing (see above).
- Windows shows monitors by device name (`DISPLAY1`, `DISPLAY2`, …), not by
  model name.
- macOS builds are for development: there, `wgpu` tags the swapchain as sRGB
  and macOS colour-manages it for the panel, so colours are *not* byte-exact
  on screen. Use the native macOS transmitter on a Mac.
- Linux is not a target (no X11/Wayland features are enabled).
