# Troubleshooting

None of the advice below has been confirmed on real hardware yet; it follows
from how the decoder works and from the simulated experiments. Treat it as a
starting point, and trust the receiver's diagnostics panel over this page.

## First light on new hardware

Do these in order. Do not skip to a fast profile.

**Start with *sturdy* at 10 data frames per second** (the transmitters'
defaults). If nothing decodes, switch to ***safe* at 5-10 data frames per
second**. *sturdy* is black and white with cells of 4/3 module (8 pixels on a
1920 x 1080 display) and moves 1 MB in about 35-45 s at 10 frames per second;
*safe* has cells of 2 modules (12 pixels), survives a screen that is small in
the picture or slightly out of focus, and needs about 80 s per MB at 10 frames
per second (2.6 minutes at 5). Both define their cells relative to the frame,
so they look the same on every display and at every pixel scale.

1. Transmitter: profile **sturdy**, 10 data frames per second, **Test
   pattern**.
2. Phone on a stand, 30-40 cm from the screen, square to it, landscape. The
   coded area should fill most of the preview without being cut off.
3. Receiver: wait for the outline to turn green. Read the line in the status
   card (`3840x2160 420f · cap 59 fps · dec 41 fps · 12 ms · 5.3 px/cell ·
   rejected 0`) and the tile success rate. "px/cell" must be above about 3.5
   and "rejected" must stay 0.
4. If nothing decodes, or the tile success rate stays below about 80 %,
   switch to **safe** at 10 and then 5 data frames per second before changing
   anything else.
5. If it is above 95 %, send files with it. For more speed raise the frame
   rate to 15 and 30 first, then move to **prototype** (4-pixel cells),
   **robust** and **balanced**, each time checking the test pattern before
   sending a file.
6. Only then try 60 data frames per second, and only if the receiver's active
   format shows 100 fps or more.

## The receiver never locks (outline never appears)

| Check | Why |
|---|---|
| All four corner squares are in the picture, with some margin | The decoder needs all four finders |
| The frame is not too small in the picture: at least half the picture width at 1080p, a third at 4K | Acquisition needs about 3 camera pixels per module (the frame is 320 modules wide); in simulation it locked every time at 3.0 and never at 2.4. A lock this small is not enough for 4-pixel cells to decode, see the next section |
| The status line is not red and "rejected" is 0 | A red line means the decoder refuses the camera's frames; the reason is shown under it |
| The phone is in landscape, like the screen | Portrait is searched for too, but the frame is then about 1.8x smaller on the sensor, so the finders may be too small to find |
| The image is in focus | The receiver keeps continuous autofocus (near range). At 20 cm many phones cannot focus; move back to 30 cm |
| No reflections of lamps or windows on the screen | A highlight over a finder hides it. Glare elsewhere on the screen, a bright room or a dark room no longer prevent the lock by themselves |
| The screen is not dimmed below about half brightness | Low contrast, and many panels flicker (PWM) when dimmed |
| The transmission window really is fullscreen on the intended display | A scaled or windowed frame has the wrong geometry |

## It locks (yellow outline) but no tiles decode

* **Scaling on the transmitter.** The frame must be shown at one frame pixel
  per physical pixel. On macOS choose a display mode without scaling for the
  external monitor (System Settings › Displays › *Show all resolutions*, pick
  the native one, not "looks like"). On Windows the app handles scaling, but
  GPU-driver features such as image sharpening or integer scaling must be off.
  Monitors: turn off sharpness, dynamic contrast, overdrive extremes and any
  "game" picture modes.
* **Night Shift, True Tone, HDR, f.lux.** Turn them off; they change the colours.
* **Cells too small for the distance.** The status card shows "px/cell"
  (camera pixels per data cell). Below about 3.5 the profile is too dense and
  the receiver says so in red: "Too dense for this distance: move closer, hold
  the phone in landscape, or pick a larger-cell profile on the computer".
  Portrait costs a factor of about 1.8 here.
* **Exposure.** White areas must not be clipped. The receiver meters with a
  -0.7 EV bias and, once tiles decode, pins the exposure at 1/250 s by itself
  (auto-tune). If white still clips, use manual exposure and lower the ISO
  until the white squares are clearly below pure white. Avoid shutter times
  much shorter than 1/250 s on dimmed panels: backlight flicker (PWM) then
  shows as dark bands.
* **Still nothing.** Open Diagnostics on the phone and tap **Save diagnostic
  capture (8 frames)** while aiming at the screen at the distance that fails.
  Copy `Documents/Diagnostics/*.pbcap` to the computer (Files app, the share
  button, or `xcrun devicectl device copy from --device <name|udid>
  --domain-type appDataContainer --domain-identifier dev.photonbridge.receiver
  --source Documents/Diagnostics --destination ./pbcap`) and run
  `cargo run --release -p photon-benchmark --example pbcap_replay -- <file>`:
  it decodes the exact camera frames on the desktop and writes them as PNGs.

## The outline is green but the card keeps saying "Searching"

The transmission on screen was already received and verified by this phone;
a looping transmitter is not received twice. The card says "This transfer was
already received. Start a new one on the computer to receive again."

## Tiles decode but the rate is poor

| Symptom | Likely cause | Try |
|---|---|---|
| Tile success 40-70 % in bands that move up or down the picture | Captures straddle two display frames | 30 data frames per second; a shorter shutter; a camera format with a higher frame rate |
| Tile success falls off toward the corners | Focus or lens softness at the edges | Move back slightly; re-focus on a corner; a larger-cell profile |
| Good at first, worse after a minute | The phone moved, or it is getting hot (see the thermal state) | Use the stand; 60 or 30 fps instead of 120 |
| Nothing decodes with a pixel-cell profile (*prototype* ... *extreme*) | Cells of 2-4 display pixels blur together when the screen is small in the picture or out of focus | *sturdy* at 10 data frames per second; if that fails, *safe* at 5-10 |
| Fine in *balanced*, nothing in *fast* | 2-pixel cells need about 3.5 sharp camera pixels each | Stay with *balanced*; raise the frame rate instead |
| 64-colour profiles never work | Camera tone mapping and chroma subsampling | Use the 8-colour profiles |
| Channel byte error rate above about 2 % | Too close to the Reed-Solomon limit | Raise error correction to 48 or 64 |
| Frame rate shown by the receiver is lower than selected | The phone lowered it (heat, low light) | More screen brightness; let the phone cool |

## The transfer stalls just before 100 %

It should not: with a fountain code the last symbol is as easy to get as the
first. If progress stops entirely, the receiver has lost lock; see above. If
the transmitter was set to stop after a multiple of the data and has stopped,
start it again: the receiver keeps what it has as long as the session id is
the same (the same files, without re-preparing).

## "Verification failed"

The receiver reassembled an object whose SHA-256 did not match, and deleted
it. With a CRC-32 on every tile this is very unlikely to be channel damage; it
more likely means two transmitters with the same session id, or a bug. Send
again; if it repeats, keep the transmitter's `--selftest` output and report it.

## Transmitter

| Symptom | Try |
|---|---|
| "Late frames" counter climbs | Close other GPU-heavy applications; plug in the laptop; pick 30 data frames per second |
| The display is not 60 Hz | Set it to 60 Hz. Other rates work if the camera samples at least twice per data frame, but only 60 Hz has been simulated |
| Preparing takes long | Packing compresses with zstd; 1 GB of source code takes tens of seconds. Already-compressed files are stored as they are |
| Windows: wrong monitor goes fullscreen | Choose the display by name in the list; the primary display is the default |
| macOS: the menu bar or a notification covers the frame | The window is placed above the menu bar; enable a Focus mode to silence notifications |

## Building

| Problem | Fix |
|---|---|
| `PhotonCore.xcframework` not found | Run `scripts/build-apple.sh` (needs the Rust targets listed in `installation.md`) |
| `xcodegen: command not found` | `brew install xcodegen` |
| iOS app builds but will not install | Open the generated project in Xcode and select your own signing team |
| `cargo test` is slow | The end-to-end tests simulate a 4K camera; use `cargo test --release` |
