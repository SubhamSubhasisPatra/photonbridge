# Benchmarks

| Folder | Contents |
|---|---|
| `results/` | Output of `photon-bench`: CSV files, SVG charts and `REPORT.md`. **Simulated channel**, except the processing-cost section, which is measured on the host CPU. |
| `hardware/` | Reserved for measurements with a real display and a real iPhone. Empty: nothing has been measured on hardware. See `hardware/README.md` for the procedure. |

Regenerate with `scripts/run-benchmarks.sh` (full, about an hour) or
`scripts/run-benchmarks.sh --quick`.

| File in `results/` | What it holds |
|---|---|
| `REPORT.md` | All sections, with tables and charts |
| `capacity.csv` | Bits per frame of every profile (arithmetic) |
| `sweep.csv`, `sweep_*.svg` | Tile success and bit error rate against scale, blur, noise, viewing angle, exposure, colour crosstalk |
| `distance.csv` | Working distances of 20-50 cm for a 24-inch monitor and a 15.6-inch laptop |
| `fec.csv`, `fec_overhead.svg` | RaptorQ against LT and plain repetition under symbol loss |
| `transfer.csv`, `transfer_goodput.svg` | Whole transfers of 100 KB to 100 MB, random and source-tree payloads |
| `timing.csv`, `timing_*.svg` | Effect of panel response time and camera frame rate |
| `speed.csv` | Encoder and decoder cost on this machine |
| `frame_displayed.png`, `frame_captured_crop.png` | What a frame looks like, and what the simulated camera sees |

The four rates reported, in increasing order of honesty:

1. **Raw optical bitrate**: data cells x bits per cell x frames per second.
2. **Max transport bitrate**: after Reed-Solomon parity, headers and CRC, if no tile were ever lost.
3. **Decoded transport bitrate**: container bytes actually delivered, divided by the time taken.
4. **Verified goodput**: original file bytes, divided by the time taken including SHA-256 verification. Zero unless every file verified.
