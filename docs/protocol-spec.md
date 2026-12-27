# PhotonBridge protocol PB/1

This is the wire format: everything a display and a camera-side decoder must
agree on. The reference implementation is `crates/photon-protocol` (constants,
headers), `crates/photon-codec` (frame layout, painting), `crates/photon-fec`
(Reed-Solomon, RaptorQ) and `crates/photon-archive` (the container).
All multi-byte integers are big-endian unless stated otherwise.

The link is strictly one-way. Nothing in the protocol needs, expects or can use
a message from the receiver.

## 1. Layers

```
 files and folders
      |  pack: manifest + solid stream + per-chunk zstd + SHA-256        (photon-archive)
 PBAR object (bytes)
      |  RaptorQ (RFC 6330): endless stream of T-byte encoding symbols   (photon-fec::fountain)
 tile packets:  28-byte header | symbol | CRC-32
      |  interleaved Reed-Solomon, then whitening                        (photon-fec::tile)
 coded tile bytes
      |  bits -> colour symbols -> cells of the frame                    (photon-codec)
 displayed frame (320k x 180k pixels)
```

## 2. Frame geometry

A frame is a rectangle of **320 x 180 modules**. A module is `k x k` physical
display pixels (`module_px`, 2..=64; 6 gives 1920 x 1080, 9 gives 2880 x 1620). The
transmitter picks the largest module that fits the display. For the profiles
`prototype`, `robust`, `balanced`, `fast`, `dense` and `extreme` the cell size
stays the profile's number of physical pixels, so a larger frame holds more
cells. The two large-cell black-and-white profiles tie the cell to the module
instead, so that their frame looks the same at every size: `safe` uses cells of
2 modules (`cell_px = 2 * module_px`: 160 x 81 cells, one tile), `sturdy` cells
of 4/3 module rounded up to whole pixels (`cell_px = ceil(4 * module_px / 3)`:
240 x 121 cells in two tiles when the module is a multiple of 3 pixels). Both
use binary modulation and 32 parity bytes. This is a transmitter-side choice
only: the descriptor carries `module_px` and `cell_px` as numbers, and a
receiver derives the layout from them as for any other frame. Displays must
show the frame at exactly one frame pixel per physical pixel, with no scaling
and no smoothing. If the display is larger than the frame, the frame is centred
on black.

```
 +----+--------------------------------------------------+----+
 | F  |  descriptor (top copy)                top strip  | F  |  9 modules
 +----+--------------------------------------------------+----+
 | o     o     o     o     o     o     o     o     o     o    |
 |   tile 0      |   tile 1      |   tile 2      |   tile 3   |
 | o     o     o     o     o     o     o     o     o     o    |  cell grid, 162 modules
 |   tile 4      |    ...                                     |
 | o     o     o     o     o     o     o     o     o     o    |
 +----+--------------------------------------------------+----+
 | F  |  bottom strip             descriptor (bottom copy)| F  |  9 modules
 +----+--------------------------------------------------+----+
       F = finder, o = fiducial
```

### 2.1 Finders

Each corner holds a finder in a 9 x 9-module box: a 7 x 7 dark square, inside it
a 5 x 5 light square, inside it a 3 x 3 dark core, all surrounded by one module
of light quiet zone. Any line through the centre crosses dark-light-dark-light-dark
runs in the ratio 1:1:3:1:1, as in a QR code. Finder centres are at module
coordinates (4.5, 4.5), (315.5, 4.5), (315.5, 175.5) and (4.5, 175.5). The rest
of both strips is black, apart from the descriptors.

The four finders are identical. The receiver resolves the remaining 180 degree
ambiguity by reading the descriptor (section 2.2) in both orientations; only one
passes its checks. 90 degree rotations are told apart by the aspect ratio.

### 2.2 Frame descriptor

The descriptor tells the receiver how the cell grid is organised. It is drawn
twice, as 64 x 4 binary cells of one module each (white = 1, black = 0):

| Copy | Top-left cell (module coordinates) |
|---|---|
| top | (12, 3) |
| bottom | (244, 173) |

Bits are written row by row, most significant bit of each byte first. The 256
bits are 32 bytes: the 18-byte descriptor followed by 14 Reed-Solomon parity
bytes (section 4.1 code, corrects 7 byte errors).

| Offset | Size | Field |
|---:|---:|---|
| 0 | 2 | magic `0x50 0x42` ("PB") |
| 2 | 1 | protocol version, `1` |
| 3 | 1 | modulation id (section 3) |
| 4 | 1 | `cell_px`: cell side in display pixels |
| 5 | 1 | `module_px`: module side in display pixels |
| 6 | 1 | `tiles_x` |
| 7 | 1 | `tiles_y` |
| 8 | 1 | `rs_parity`: Reed-Solomon parity bytes per codeword (even, 0..=128) |
| 9 | 1 | `fid_spacing`: nominal fiducial pitch in cells |
| 10 | 2 | `pilots_per_tile` |
| 12 | 2 | reserved, zero |
| 14 | 4 | CRC-32 of bytes 0..14 |

### 2.3 Cell grid, fiducials, tiles

Let `W = 320*module_px`, `H = 180*module_px`, `S = 9*module_px` (strip height)
and `c = cell_px`.

* `cols = floor(W / c)`, `rows = floor((H - 2S) / c)`; the grid is centred in the
  area between the strips.
* **Fiducials.** A fiducial is a square of `f x f` cells with `f = 12, 6, 4` for
  `c = 1, 2, >=3` (so it is always at least 12 pixels wide): light, with a dark
  centre half its side. Fiducial columns start at
  `x_i = round(i * (cols - f) / (n - 1))`, `n = max(1, round((cols - f) / fid_spacing)) + 1`,
  and likewise for rows; the lattice therefore always touches all four edges of the grid.
  (Integer form: `(i*span + (n-1)/2) / (n-1)` with integer division.)
* **Tiles.** Tile `(i, j)` covers columns `[i*cols/tiles_x, (i+1)*cols/tiles_x)` and
  rows `[j*rows/tiles_y, (j+1)*rows/tiles_y)`; its index is `j*tiles_x + i`.
  Its *usable* cells are all its cells that are not part of a fiducial, in
  row-major order.
* **Pilots.** With `U` usable cells and `P = pilots_per_tile`, pilot `k` is the
  usable cell at position `floor((2k+1) * U / (2P))`. Pilot `k` of tile `t`
  displays palette symbol `(5k + 3t + 7*floor(k/M)) mod M` for a palette of `M`
  symbols, so every tile shows every colour several times at known places.
* **Data cells** are the remaining usable cells, in row-major order.
* All tiles carry the same number of bytes:
  `tile_coded_len = floor(min_data_cells * bits_per_cell / 8)`. Data cells beyond
  what that needs show a fixed filler symbol,
  `((cell_index * 0x9E3779B9) >> 7) mod M`, and are ignored by the receiver.

## 3. Modulation

| Id | Name | Bits per cell | Levels |
|---:|---|---:|---|
| 0 | `binary` | 1 | black / white |
| 1 | `gray4` | 2 | 4 grey levels |
| 2 | `gray8` | 3 | 8 grey levels |
| 3 | `gray16` | 4 | 16 grey levels |
| 4 | `rgb8` | 3 | R, G, B each on or off |
| 5 | `rgb64` | 6 | R, G, B each at 4 levels |

A cell is a `c x c` square of one solid colour. Channel values are evenly spaced
8-bit display codes: level `l` of `L` is `round(255*l/(L-1))`. Bit groups are
Gray-mapped to levels (`level = gray_to_binary(bits)`), so mistaking a level for
its neighbour costs one bit. For the colour schemes the symbol's most
significant bit group drives red, the next green, the last blue.

The coded tile bytes are read as a bit stream, most significant bit first, and
cut into `bits_per_cell`-bit symbols that are assigned to the data cells in
order.

## 4. Channel coding of a tile

### 4.1 Reed-Solomon

GF(2^8) with primitive polynomial `x^8+x^4+x^3+x^2+1` (0x11D), generator roots
`alpha^0 .. alpha^(p-1)`, systematic codewords `data || parity`, shortened as
needed. `p` parity bytes correct `p/2` byte errors.

### 4.2 Tile interleaving

A tile's `tile_coded_len` bytes are `B = ceil(tile_coded_len / 255)` codewords
of nearly equal length (the first `tile_coded_len mod B` are one byte longer),
each with `rs_parity` parity bytes. Byte `j` of codeword `i` sits at coded
position `j*B + i`. A run of damaged cells is thereby spread evenly over all
codewords. The data parts concatenated in codeword order form the tile's
**slot** of `slot_len = tile_coded_len - B*rs_parity` bytes.

### 4.3 Whitening

After Reed-Solomon encoding, the coded bytes of tile `t` are XORed with a
SplitMix64 stream seeded with `0x50484F544F4E4252 XOR ((t+1) << 32)`, eight
bytes per step, little-endian. The displayed cells therefore look like uniform
noise whatever the payload, which keeps every colour equally frequent in every
neighbourhood (the receiver's calibration and equaliser rely on that). The
receiver removes the whitening before Reed-Solomon decoding.

## 5. Tile packet

The slot holds one packet, zero-padded to `slot_len`:

| Offset | Size | Field |
|---:|---:|---|
| 0 | 1 | high nibble: protocol version (1); low nibble: kind (0 data, 1 test pattern) |
| 1 | 1 | flags, zero |
| 2 | 4 | session id |
| 6 | 12 | RaptorQ object transmission information (RFC 6330 sections 3.3.2 and 3.3.3) |
| 18 | 4 | RaptorQ payload id: source block number (8 bits), encoding symbol id (24 bits) |
| 22 | 4 | `frame_seq`: index of the display frame |
| 26 | 2 | `tile_index` |
| 28 | T | encoding symbol |
| 28+T | 4 | CRC-32 (IEEE 802.3) of everything before it |

`T`, the symbol size, is the largest multiple of 8 not exceeding `slot_len - 32`.

Every packet is self-describing: it carries the session id and the complete
object parameters. A receiver can therefore start from any single decoded tile
at any time, which is what makes late joining and acknowledgement-free
operation possible.

A tile is accepted only if Reed-Solomon decoding succeeds **and** the CRC
matches. Anything else is an erasure for the outer code.

## 6. Transport: the symbol stream

The PBAR object (section 7) of `F` bytes is a RaptorQ object with symbol size
`T`, split into source blocks of at most 16,384 symbols (symbol alignment 8,
one sub-block). Let `K` be the total number of source symbols.

The transmitter defines an endless stream of symbols, indexed from 0:

* indices `0 .. K-1`: the source symbols in object order (the code is systematic);
* index `K + j`: repair symbol `floor(j / Z) mod (2^24 - K_b - 1)` of source block
  `b = j mod Z`, where `Z` is the number of blocks and `K_b` that block's size.

Display frame `n` carries stream symbols `n*tiles .. (n+1)*tiles - 1`, one per
tile, in tile order. A receiver that sees everything is finished after the
first `K` symbols without doing any decoding work; one that misses tiles keeps
collecting until it holds about `K` distinct symbols per block, whichever ones
they are. RFC 6330 bounds the failure probability at 1 % with `K`, 10^-4 with
`K+1` and 10^-6 with `K+2` received symbols.

The transmitter cannot know when the receiver is done; it stops when the
operator stops it or after a configured multiple of `K`.

**Session handling.** The session id is random per transfer. A receiver follows
one session at a time; it switches to another only after 8 consecutive foreign
packets while no transfer is complete, and it ignores sessions it has already
completed (so a transmitter that keeps looping does not restart the transfer).

**Test pattern.** Packets of kind 1 carry `T` deterministic bytes: a SplitMix64
stream seeded with `(session_id << 32 | frame_seq) XOR (tile_index << 17) XOR 0xA5A55A5A`.
They let a receiver measure tile and byte error rates without any file.

**Carousel mode** (benchmark baseline only): the stream repeats the `K` source
symbols forever and never sends repair symbols.

## 7. PBAR container

```
 +--------------------+ 0
 | fixed header (32)  |  magic "PBAR", version, flags, session id, lengths
 | chunk table (9*n)  |  raw length, stored length, method per chunk
 | manifest           |  zstd-compressed binary manifest
 | chunk 0 .. n-1     |  solid content stream cut into chunks
 | SHA-256 (32)       |  digest of every preceding byte
 +--------------------+
```

* The manifest lists, in order: session id, creation time, entry count, total
  file bytes, then per entry: kind (file, directory, symlink), Unix mode,
  modification time, size, relative path (`/`-separated UTF-8, never absolute,
  never containing `..`), and the SHA-256 of the content (files) or the link
  target (symlinks).
* File contents are concatenated in manifest order into one stream, so many
  small files compress together. The stream is cut into fixed-size chunks; each
  chunk is zstd-compressed and stored compressed **only if that is smaller**,
  otherwise raw. Already-compressed data costs neither time nor bytes.
* The exact byte layout is defined by `crates/photon-archive/src/{lib,manifest,pack}.rs`.

### Integrity rule

A receiver may report success only if **all** of the following hold: the
container SHA-256 matches, the manifest's session id equals the session id of
the packets, and every file's SHA-256 matches after extraction. Extraction goes
to a new directory; on any failure the partial output is deleted. Paths that
could escape the destination are rejected.

## 8. Receiver procedure (informative)

1. Find the four finders (1:1:3:1:1 runs in two directions), or track them from
   the previous frame.
2. Fit a homography to the finder centres; read both descriptor copies in both
   orientations; keep the one that decodes.
3. Locate every fiducial near its predicted position; refit the homography to
   all of them and keep the residual displacements as a correction mesh. Each
   fiducial also gives the local black and white levels.
4. Sample every cell at its corrected centre, normalising by the interpolated
   black and white levels.
5. Train on the pilots: an equaliser against blur from neighbouring cells, the
   colour mixing matrix, and the centre of every palette level.
6. Slice each cell to the nearest level, rebuild the coded bytes, remove the
   whitening, Reed-Solomon decode, check the CRC.
7. Feed accepted symbols to the RaptorQ decoder; when the object is complete,
   verify and extract (section 7).

## 9. Limits

| Quantity | Limit |
|---|---|
| Object size | 4 GiB (implementation limit; RFC 6330 allows far more) |
| Source blocks | 256 |
| Symbols per block | 16,384 (implementation choice; RFC 6330 allows 56,403) |
| `module_px` | 2..=64 (frame 640 x 360 and up; 1920 x 1080 at 6) |
| Reed-Solomon parity | even, 0..=128 bytes per codeword |
