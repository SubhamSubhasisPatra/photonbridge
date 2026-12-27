## 5. Whole transfers (SIMULATED link, including time)

Files are packed, sent through the simulated panel and camera (progressive scan-out, 3 ms pixel response, rolling shutter, unsynchronised clocks with 0.07% drift, hand shake) and reconstructed; a row counts as OK only if every file's SHA-256 verified. Times are *simulated link time* from the moment the first frame appears on the panel (so acquisition is included) to completion; goodput additionally counts the real SHA-256 verification and extraction time on this host. 88 transfers were run; 0 failed.

* `balanced-30` — 3 px cells, 30 data fps, 60 fps camera, nominal channel
* `balanced-60` — 3 px cells, 60 data fps, 120 fps camera, nominal channel
* `fast-60` — 2 px cells, 60 data fps, 120 fps camera, nominal channel
* `robust-30-harsh` — 4 px cells, 30 data fps, 60 fps camera, harsh channel (smaller in frame, tilted, blur sigma 1.5, more noise, crosstalk and vignetting)

Payloads: `random` is incompressible and shows what the link itself delivers. `source` is a tree of real source files (this workspace and a shuffled sample of the local cargo registry, one version per crate, files up to 256 KB); it compresses several-fold before transmission, so its goodput in original bytes is correspondingly higher than the link rate.

Four different rates, never to be confused:

* **Raw optical** — data cells x bits per cell x frame rate.
* **Max transport** — after Reed-Solomon, headers and CRC, if no tile were ever lost.
* **Decoded transport** — archive bytes actually delivered per second.
* **Verified goodput** — original file bytes per second, after decompression and SHA-256.

| Scenario | Payload | Size | OK | Archive | Compression | Raw optical | Max transport | Decoded transport | **Verified goodput** | Total time | Tile success | Sent / K |
|---|---|---:|:-:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| balanced-30 | random | 100 KB | yes | 0.10 MB | 1.00x | 18.01 | 15.21 | 14.82 | **14.50** Mbit/s | 0.05 s | 0.917 | 1.26 |
| balanced-60 | random | 100 KB | yes | 0.10 MB | 1.00x | 36.03 | 30.41 | 27.56 | **26.70** Mbit/s | 0.03 s | 0.861 | 1.26 |
| fast-60 | random | 100 KB | yes | 0.10 MB | 1.00x | 79.72 | 67.28 | 48.09 | **45.74** Mbit/s | 0.02 s | 1.000 | 1.38 |
| robust-30-harsh | random | 100 KB | yes | 0.10 MB | 1.00x | 9.93 | 8.37 | 9.17 | **9.06** Mbit/s | 0.09 s | 0.900 | 1.03 |
| balanced-30 | source | 100 KB | yes | 0.02 MB | 4.98x | 18.01 | 15.21 | 4.82 | **22.59** Mbit/s | 0.03 s | 1.000 | 3.00 |
| balanced-60 | source | 100 KB | yes | 0.02 MB | 4.98x | 36.03 | 30.41 | 9.64 | **43.18** Mbit/s | 0.02 s | 1.000 | 3.00 |
| fast-60 | source | 100 KB | yes | 0.02 MB | 4.98x | 79.72 | 67.28 | 9.64 | **42.92** Mbit/s | 0.02 s | 1.000 | 6.67 |
| robust-30-harsh | source | 100 KB | yes | 0.02 MB | 4.98x | 9.93 | 8.37 | 4.82 | **22.73** Mbit/s | 0.03 s | 1.000 | 1.67 |
| balanced-30 | random | 1 MB | yes | 1.00 MB | 1.00x | 18.01 | 15.21 | 15.38 | **15.24** Mbit/s | 0.52 s | 0.851 | 1.01 |
| balanced-60 | random | 1 MB | yes | 1.00 MB | 1.00x | 36.03 | 30.41 | 29.57 | **29.07** Mbit/s | 0.27 s | 0.737 | 1.08 |
| fast-60 | random | 1 MB | yes | 1.00 MB | 1.00x | 79.72 | 67.28 | 62.02 | **59.93** Mbit/s | 0.13 s | 0.803 | 1.12 |
| robust-30-harsh | random | 1 MB | yes | 1.00 MB | 1.00x | 9.93 | 8.37 | 8.39 | **8.35** Mbit/s | 0.95 s | 0.870 | 1.01 |
| balanced-30 | source | 1 MB | yes | 0.19 MB | 5.37x | 18.01 | 15.21 | 17.05 | **82.21** Mbit/s | 0.09 s | 0.889 | 1.02 |
| balanced-60 | source | 1 MB | yes | 0.19 MB | 5.37x | 36.03 | 30.41 | 27.55 | **123.84** Mbit/s | 0.05 s | 0.794 | 1.36 |
| fast-60 | source | 1 MB | yes | 0.19 MB | 5.37x | 79.72 | 67.28 | 51.21 | **187.80** Mbit/s | 0.03 s | 0.891 | 1.50 |
| robust-30-harsh | source | 1 MB | yes | 0.19 MB | 5.37x | 9.93 | 8.37 | 7.95 | **40.37** Mbit/s | 0.19 s | 0.875 | 1.12 |
| balanced-30 | random | 10 MB | yes | 10.00 MB | 1.00x | 18.01 | 15.21 | 15.24 | **15.11** Mbit/s | 5.25 s | 0.879 | 1.00 |
| balanced-60 | random | 10 MB | yes | 10.00 MB | 1.00x | 36.03 | 30.41 | 30.35 | **29.87** Mbit/s | 2.64 s | 0.769 | 1.01 |
| fast-60 | random | 10 MB | yes | 10.00 MB | 1.00x | 79.72 | 67.28 | 66.95 | **64.49** Mbit/s | 1.20 s | 0.775 | 1.01 |
| robust-30-harsh | random | 10 MB | yes | 10.00 MB | 1.00x | 9.93 | 8.37 | 8.38 | **8.34** Mbit/s | 9.55 s | 0.936 | 1.00 |
| balanced-30 | source | 10 MB | yes | 1.80 MB | 5.57x | 18.01 | 15.21 | 15.08 | **75.67** Mbit/s | 0.95 s | 0.843 | 1.02 |
| balanced-60 | source | 10 MB | yes | 1.80 MB | 5.57x | 36.03 | 30.41 | 30.02 | **134.80** Mbit/s | 0.48 s | 0.740 | 1.02 |
| fast-60 | source | 10 MB | yes | 1.80 MB | 5.57x | 79.72 | 67.28 | 65.15 | **250.41** Mbit/s | 0.22 s | 0.793 | 1.09 |
| robust-30-harsh | source | 10 MB | yes | 1.80 MB | 5.57x | 9.93 | 8.37 | 8.36 | **43.87** Mbit/s | 1.72 s | 0.864 | 1.01 |
| balanced-30 | random | 50 MB | yes | 50.00 MB | 1.00x | 18.01 | 15.21 | 15.20 | **15.07** Mbit/s | 26.32 s | 0.916 | 1.00 |
| balanced-60 | random | 50 MB | yes | 50.00 MB | 1.00x | 36.03 | 30.41 | 30.39 | **29.88** Mbit/s | 13.16 s | 0.826 | 1.00 |
| fast-60 | random | 50 MB | yes | 50.00 MB | 1.00x | 79.72 | 67.28 | 67.23 | **64.84** Mbit/s | 5.95 s | 0.832 | 1.00 |
| robust-30-harsh | random | 50 MB | yes | 50.00 MB | 1.00x | 9.93 | 8.37 | 8.37 | **8.33** Mbit/s | 47.79 s | 0.930 | 1.00 |
| balanced-30 | source | 50 MB | yes | 8.88 MB | 5.63x | 18.01 | 15.21 | 15.16 | **76.84** Mbit/s | 4.68 s | 0.870 | 1.01 |
| balanced-60 | source | 50 MB | yes | 8.88 MB | 5.63x | 36.03 | 30.41 | 30.29 | **141.06** Mbit/s | 2.34 s | 0.761 | 1.01 |
| fast-60 | source | 50 MB | yes | 8.88 MB | 5.63x | 79.72 | 67.28 | 66.88 | **255.84** Mbit/s | 1.06 s | 0.775 | 1.01 |
| robust-30-harsh | source | 50 MB | yes | 8.88 MB | 5.63x | 9.93 | 8.37 | 8.37 | **44.21** Mbit/s | 8.48 s | 0.927 | 1.00 |
| balanced-30 | random | 100 MB | yes | 100.00 MB | 1.00x | 18.01 | 15.21 | 15.20 | **14.96** Mbit/s | 52.62 s | 0.919 | 1.00 |
| balanced-60 | random | 100 MB | yes | 100.00 MB | 1.00x | 36.03 | 30.41 | 30.41 | **29.83** Mbit/s | 26.31 s | 0.826 | 1.00 |
| fast-60 | random | 100 MB | yes | 100.00 MB | 1.00x | 79.72 | 67.28 | 67.25 | **65.17** Mbit/s | 11.90 s | 0.845 | 1.00 |
| robust-30-harsh | random | 100 MB | yes | 100.00 MB | 1.00x | 9.93 | 8.37 | 8.37 | **8.34** Mbit/s | 95.55 s | 0.931 | 1.00 |
| balanced-30 | source | 100 MB | yes | 17.78 MB | 5.62x | 18.01 | 15.21 | 15.21 | **77.42** Mbit/s | 9.35 s | 0.932 | 1.00 |
| balanced-60 | source | 100 MB | yes | 17.78 MB | 5.62x | 36.03 | 30.41 | 30.36 | **127.33** Mbit/s | 4.68 s | 0.801 | 1.00 |
| fast-60 | source | 100 MB | yes | 17.78 MB | 5.62x | 79.72 | 67.28 | 67.11 | **263.08** Mbit/s | 2.12 s | 0.783 | 1.01 |
| robust-30-harsh | source | 100 MB | yes | 17.78 MB | 5.62x | 9.93 | 8.37 | 8.38 | **44.64** Mbit/s | 16.98 s | 0.957 | 1.00 |

![goodput, random payloads](transfer_goodput_random.svg)

![goodput, all payloads](transfer_goodput.svg)

First repeat shown; all repeats are in `transfer.csv`. "Sent / K" is how much the transmitter had shown, as a multiple of the source data, when the receiver finished.

_Produced by `photon-bench transfer` in 309 s._

