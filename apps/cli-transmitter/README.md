# pbcli: PhotonBridge in a terminal

`pbcli` sends files one way, optically: it draws PhotonBridge frames **inside a
terminal window** using Unicode half-block characters (`▀ ▄ █` and space, two
stacked modules per character), and the PhotonBridge receiver on an iPhone
films the window and decodes the frames. No network, no cable, no pairing.

It is written against the Rust standard library only: no third-party crates,
no C code, no GUI stack. The same source builds on Windows and macOS (and
Linux).

> **Status: not yet validated against a real camera.** Everything below has
> been checked in software only (unit tests, a self-test, and byte-exact
> comparison of what is written to the terminal with the frames the encoder
> produces). Whether a phone can decode a terminal window, with which font and
> at which frame rate, has not been measured. Treat the rates below as what
> the transmitter emits, not as what arrives.

## Build

You need a Rust toolchain (<https://rustup.rs>) and nothing else.

```sh
cd apps/cli-transmitter
cargo build --release
```

The binary is `target/release/pbcli` (macOS, Linux) or
`target\release\pbcli.exe` (Windows). It is a single file with no runtime
dependencies; copy it anywhere.

`./build.sh` (macOS, Linux) and `.\build.ps1` (Windows) build the release
binary and run `pbcli selftest`.

Cross-building the Windows `.exe` on a Mac needs a Windows linker and import
libraries (for example mingw-w64), which a plain Rust installation does not
contain; build on Windows, or install such a toolchain. `cargo check --target
x86_64-pc-windows-msvc` (and `-gnu`) type-checks the Windows code from any
host.

## Terminal requirements

The picture is 320 x 180 modules, so the terminal must offer at least
**320 columns x 90 rows**. `pbcli send` tells you the current size and starts
by itself as soon as the window is large enough.

* **Shrink the font** until it fits: macOS Terminal / iTerm2: Cmd and minus;
  Windows Terminal: Ctrl and minus. Then **maximise** the window or go
  fullscreen. On a 2560 x 1440 display that is about an 8 px wide cell.
* **Windows: use Windows Terminal** (the default on Windows 11), not the legacy
  console host. `pbcli` needs VT escape sequences and stops with a clear
  message where they are unavailable.
* **Use a font whose block characters tile without gaps**: the half blocks must
  touch their neighbours on all sides. Set line spacing and character spacing
  to 1.0 / default and look at `pbcli test-pattern` closely: thin dark lines
  between rows or columns mean the font or the spacing is wrong. (Which fonts
  work has not been surveyed yet.)
* **Black background, no transparency, no blur, no background image.** The
  frame uses the colour scheme's "black" and "bright white"; pick a scheme in
  which they are really black and white, or pass `--exact-color` (24-bit
  colour, needs a true-colour terminal). `--color` always needs true colour.
* Nothing else may be drawn over the window (no notification banners, no
  scroll bar over the picture). Status is shown in the **window title** only.

## Commands

```text
pbcli send <files or folders...> [options]   show the files as optical frames
pbcli test-pattern [options]                 endless channel-measurement pattern
pbcli info <files or folders...> [options]   print the transmission summary only
pbcli dump <files...> --frame N --out FILE   write one frame as a PGM/PPM image
pbcli selftest                               check this build (no terminal needed)
pbcli --help | --version
```

Coding options (`send`, `test-pattern`, `info`, `dump`):

| Option | Meaning |
|---|---|
| `--parity 16\|32\|48\|64` | Reed-Solomon parity bytes per 255-byte block (default 32) |
| `--color` | 8-colour cells, 3 bits per cell, instead of black and white |
| `--carousel` | repeat the source symbols instead of sending repair symbols |
| `--session HEX` | session id, up to 8 hex digits (default: random) |
| `--created SECONDS` | creation time written into the archive (default: now) |

Display options (`send`, `test-pattern`):

| Option | Meaning |
|---|---|
| `--fps N` | frames per second, 1 to 30 (default 10) |
| `--seconds N` | stop after N seconds |
| `--passes N` | stop after N times the length of the source |
| `--forever` | run until stopped (default) |
| `--exact-color` | black and white as 24-bit `#000000` / `#FFFFFF` |
| `--yes` | skip the 3-second countdown |

Stop with **Ctrl-C** (everywhere) or **q** / **Esc** (macOS, Linux, Windows
console). The terminal is restored (main screen, cursor, line wrap, colours,
console mode) on exit, on Ctrl-C, on SIGTERM/SIGHUP and on a panic, and the
totals are printed: frames shown, late frames, measured frame rate, seconds.

Examples:

```sh
pbcli info report.pdf photos/              # how long will it take?
pbcli send report.pdf photos/              # transmit until Ctrl-C
pbcli send big.zip --fps 15 --passes 2     # two passes, then stop
pbcli test-pattern                         # for measuring the channel
pbcli dump report.pdf --frame 0 --out f.pgm   # look at a frame without a terminal
```

If standard output is not a terminal (a pipe, a file, some IDE consoles),
`send` refuses to run and points to `dump`.

## What the receiver needs

The PhotonBridge iPhone receiver, filming the terminal window so that the whole
picture, including the four corner markers, is in view, steady (a stand helps)
and in focus, with the screen at high brightness and no reflections. The frame
is the PB/1 wire format in a 320 x 180 module "terminal" profile; see
`DESIGN.md` and `crates/pb-frame` for the exact profile the receiver has to
accept. The stream is a fountain code by default: the receiver may start at any
time and may miss frames; it finishes once it has collected slightly more
symbols than the source contains.

## Expected rate

Numbers from `pbcli info` for a 1 000 000-byte file (net payload, after
Reed-Solomon parity, before frame loss):

| Mode | Payload per frame | Net rate at 10 fps | 1 MB, one pass | 1 MB, 25 % of frames lost |
|---|---|---|---|---|
| black and white, parity 16 | 5728 bytes | 57.3 kB/s (3.44 MB/min) | 17.5 s | 23.3 s |
| black and white, parity 32 (default) | 5280 bytes | 52.8 kB/s (3.17 MB/min) | 19.0 s | 25.3 s |
| black and white, parity 48 | 4832 bytes | 48.3 kB/s (2.90 MB/min) | 20.7 s | 27.6 s |
| black and white, parity 64 | 4384 bytes | 43.8 kB/s (2.63 MB/min) | 22.9 s | 30.5 s |
| colour, parity 32 | 15760 bytes | 157.6 kB/s (9.46 MB/min) | 6.4 s | 8.5 s |

The rate scales with `--fps`. These are transmitter-side figures: **none of
them has been confirmed with a camera**, and colour in a terminal is the least
certain (it depends on the terminal's colour rendering and its speed).

What the terminal has to draw, measured on the transmitter: about 69 kB of
escape sequences per black-and-white frame (0.7 MB/s at 10 fps) and about
656 kB per colour frame (6.6 MB/s at 10 fps). A terminal that cannot keep up
shows as "late frames" in the window title and in the totals; lower `--fps`
then.

## Layout

| Crate | Contents |
|---|---|
| `crates/pb-base`, `pb-archive`, `pb-fountain`, `pb-frame` | the PB/1 encoder side, ported to std only (see `DESIGN.md`) |
| `crates/pb-term` | terminal size, VT / raw mode, half-block renderer, frame pacing; the only crate with `unsafe` (OS calls in `src/sys/`) |
| `crates/pbcli` | argument parsing (`args`), transmit loop (`run`), `summary`, `dump`, `selftest` |

Tests: `cargo test` in this directory. `crates/pbcli/tests/send_capture.rs`
runs the real binary, captures every byte it writes, decodes the half blocks
back into module frames and compares them with the encoder's frames.
