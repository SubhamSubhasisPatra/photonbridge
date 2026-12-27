# Terminal transmitter: design and module contract

`pbcli` sends files as PhotonBridge optical frames drawn **in a terminal**,
using nothing but the Rust standard library. No third-party crates, no C code,
no GUI stack: `cargo build --release` is the whole build, on Windows and macOS.

## What it shows

A normal PB/1 frame (see `docs/protocol-spec.md`), in a profile chosen for
terminals:

* 320 x 180 modules, **one data cell per module** (descriptor `module_px = 3`,
  `cell_px = 3`), black/white cells by default (8 colours optional). The ratio
  is what matters; 3 is used because the reference draws its fiducial marks on
  whole modules at that size, which it does not at 2.
* One module is one *half* of a terminal character: the glyphs `▀ ▄ █` and
  space draw two stacked modules per character cell. The frame therefore needs
  a terminal of at least **320 columns x 90 rows**.
* The existing receiver decodes it unchanged, because the frame is the same
  wire format as the GUI transmitters produce for
  `Profile::custom(3, 3, Modulation::Binary, parity)`.

Everything must be byte-compatible with the reference implementation in
`crates/` at the repository root. The reference is the oracle: the crates under
`tests/cli-compat/` (members of the root workspace) compare this code with it.

## Crates (one owner each; never edit a crate you do not own)

| Crate | Contents | Mirrors |
|---|---|---|
| `pb-base` | `sha256`, `crc32`, `gf256`, `rs`, `tile`, `protocol` | `sha2`, `crc32fast`, `photon-fec` (gf256, rs, tile), `photon-protocol` |
| `pb-archive` | PBAR packer, chunks always stored (no compression) | `photon-archive` (pack side) |
| `pb-fountain` | RaptorQ encoder, stream order | `photon-fec::fountain` (encoder side) |
| `pb-frame` | layout, frame encoder to `ModuleFrame`, `Session` | `photon-codec` (layout, encoder, profile), `photon-renderer` |
| `pb-term` | terminal size, raw/VT mode, half-block renderer, pacing | new |
| `pbcli` | argument parsing, run loop, self-test | new |

Dependency order: `pb-base` <- `pb-archive`; `pb-base`, `pb-archive`,
`pb-fountain` <- `pb-frame`; `pb-frame`, `pb-term` <- `pbcli`.

### Naming rule

A port keeps the **public names and signatures of the reference item it
mirrors** (encoder side only), so that a crate above it can be written against
the reference source before the port exists. For example
`pb_base::tile::TileFec::{new, coded_len, data_len, parity, blocks, encode}`
has the signatures of `photon_fec::TileFec`, and
`pb_fountain::FountainEncoder::{new, oti, symbol_size, object_len,
total_source_symbols, source_blocks, stream_position, packet_into}` plus
`symbol_size_for` those of `photon_fec`. Error types are plain enums with a
hand-written `Display` (no `thiserror`).

### `pb-frame` public API (fixed; see `crates/pb-frame/src/lib.rs`)

`ModuleFrame`, `Options`, `Info`, `Error`, `Session::{from_paths, from_memory,
test_pattern, info, new_frame, render, stream_fraction}`.

### `pb-term` public API (fixed)

```rust
pub struct TermSize { pub cols: u16, pub rows: u16 }
pub fn size() -> Option<TermSize>;                 // None when stdout is not a terminal
pub struct Terminal;                               // RAII: restores the terminal on drop
impl Terminal {
    pub fn enter() -> std::io::Result<Terminal>;   // VT output + UTF-8 on Windows, alternate screen, hidden cursor, black background, Ctrl-C restores
    pub fn interrupted(&self) -> bool;             // Ctrl-C (or q / Esc where key reading is available) was pressed
    pub fn set_title(&mut self, text: &str);       // status goes to the window title, never into the picture
    pub fn present(&mut self, bytes: &[u8]) -> std::io::Result<()>; // one frame, written in one syscall, synchronised-update wrapped
}
pub struct Placement { pub scale: usize, pub left: u16, pub top: u16 }
pub fn place(frame_w: usize, frame_h: usize, term: TermSize) -> Option<Placement>; // None = terminal too small
pub struct HalfBlockRenderer;                      // reusable buffers
impl HalfBlockRenderer {
    pub fn new() -> Self;
    /// Encode a frame (cells = palette indices, row-major) as terminal bytes.
    pub fn encode(&mut self, cells: &[u8], width: usize, height: usize, palette: &[[u8; 3]], at: Placement) -> &[u8];
}
pub fn decode_for_test(bytes: &[u8], width: usize, height: usize, at: Placement) -> Vec<u8>; // inverse of `encode`, binary palette
pub struct Pacer;                                  // drift-free frame clock on std::time
```

## Rules

* **Zero dependencies.** `[dependencies]` may list only crates of this
  workspace. Operating-system calls go through `extern "C"` / `extern "system"`
  declarations (libc on Unix, kernel32 on Windows), which need no crate.
* No `unsafe` outside `pb-term`'s OS layer.
* Every crate has its own unit tests with fixed test vectors, runnable with
  `cargo test` here; comparison against the reference lives in
  `tests/cli-compat/` at the repository root.
* Nothing may be reported as working on real hardware until it has been filmed
  by the receiver.
