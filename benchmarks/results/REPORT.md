# PhotonBridge benchmark report

> **Read this first.** Sections 2, 3 and 5 come from a *simulated* display-to-camera channel (`crates/photon-benchmark/src/sim.rs`). No real monitor or iPhone was involved. They show how the implemented encoder and decoder behave under stated, adjustable impairments; they are not predictions of what real hardware will achieve. Section 4 is a symbol-level simulation; section 6 is measured on the host CPU. Real-hardware results belong in `benchmarks/hardware/`, which stays empty until someone runs the apps on real devices.

## 1. Frame capacity (arithmetic, 1920x1080 region)

These are properties of the frame layout, not throughput. "Raw" counts every data cell; "max transport" is what is left after Reed-Solomon parity, packet headers and CRCs if *every* tile of *every* frame is received.

| Profile | Modulation | Cell | Grid | Tiles | Raw bits/frame | Payload bytes/frame | Efficiency | Raw @30 / @60 fps | Max transport @30 / @60 fps |
|---|---|---:|---|---:|---:|---:|---:|---:|---:|
| prototype | binary | 4 px | 480x243 | 8 | 110912 | 11776 | 85% | 3.33 / 6.65 Mbit/s | 2.83 / 5.65 Mbit/s |
| robust | rgb8 | 4 px | 480x243 | 20 | 331080 | 34880 | 84% | 9.93 / 19.86 Mbit/s | 8.37 / 16.74 Mbit/s |
| balanced | rgb8 | 3 px | 640x324 | 36 | 600480 | 63360 | 84% | 18.01 / 36.03 Mbit/s | 15.21 / 30.41 Mbit/s |
| fast | rgb8 | 2 px | 960x486 | 80 | 1328640 | 140160 | 84% | 39.86 / 79.72 Mbit/s | 33.64 / 67.28 Mbit/s |
| dense | rgb64 | 3 px | 640x324 | 72 | 1152576 | 114048 | 79% | 34.58 / 69.15 Mbit/s | 27.37 / 54.74 Mbit/s |
| extreme | rgb64 | 2 px | 960x486 | 120 | 2534400 | 228480 | 72% | 76.03 / 152.06 Mbit/s | 54.84 / 109.67 Mbit/s |

_Produced by `photon-bench capacity` in 0 s._

## 2. Channel sweeps (SIMULATED, static frames)

One parameter is varied at a time around the nominal simulated channel (4K sensor, region filling 90% of the frame width = 1.8 camera px per display px, blur sigma 1.0 px, 6% colour crosstalk, 15% vignetting, NV12 4:2:0 output). Each point photographs 3 frame(s) with a cold start (full acquisition). "Tile success" is the share of tiles that pass Reed-Solomon and CRC; the fountain code turns it directly into throughput. A frame on which acquisition fails counts as all tiles lost.

The viewing-angle sweep is run with the region at 70% of the frame width (1.4 camera px per display px) so that the tilted panel stays in view. The 2-pixel profiles are below their minimum scale there and fail at every angle for that reason, not because of the angle.

![tile success vs scale](sweep_scale_tiles.svg)

![BER vs scale](sweep_scale_ber.svg)

![tile success vs blur_sigma](sweep_blur_sigma_tiles.svg)

![BER vs blur_sigma](sweep_blur_sigma_ber.svg)

![tile success vs noise_x](sweep_noise_x_tiles.svg)

![BER vs noise_x](sweep_noise_x_ber.svg)

![tile success vs yaw_deg](sweep_yaw_deg_tiles.svg)

![BER vs yaw_deg](sweep_yaw_deg_ber.svg)

![tile success vs white_level](sweep_white_level_tiles.svg)

![BER vs white_level](sweep_white_level_ber.svg)

![tile success vs crosstalk](sweep_crosstalk_tiles.svg)

![BER vs crosstalk](sweep_crosstalk_ber.svg)

### Effect of the pilot-trained equaliser (simulated)

| Profile | Blur sigma | BER without equaliser | BER with equaliser | Tiles without | Tiles with |
|---|---:|---:|---:|---:|---:|
| prototype | 0 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| prototype | 0.5 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| prototype | 1 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| prototype | 1.5 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| prototype | 2 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| prototype | 2.5 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| prototype | 3 | 8.39e-3 | 0.00e0 | 0.583 | 1.000 |
| robust | 0 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| robust | 0.5 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| robust | 1 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| robust | 1.5 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| robust | 2 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| robust | 2.5 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| robust | 3 | 4.30e-3 | 0.00e0 | 0.750 | 1.000 |
| balanced | 0 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| balanced | 0.5 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| balanced | 1 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| balanced | 1.5 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| balanced | 2 | 1.19e-3 | 0.00e0 | 0.972 | 1.000 |
| balanced | 2.5 | 2.79e-2 | 9.10e-4 | 0.000 | 0.981 |
| balanced | 3 | 8.22e-2 | 8.22e-2 | 0.000 | 0.000 |
| fast | 0 | 0.00e0 | 0.00e0 | 1.000 | 1.000 |
| fast | 0.5 | 1.25e-6 | 0.00e0 | 1.000 | 1.000 |
| fast | 1 | 1.22e-3 | 0.00e0 | 0.996 | 1.000 |
| fast | 1.5 | 3.06e-2 | 5.70e-3 | 0.000 | 0.646 |
| fast | 2 | 1.07e-1 | 1.07e-1 | 0.000 | 0.000 |
| fast | 2.5 | 1.83e-1 | 1.83e-1 | 0.000 | 0.000 |
| fast | 3 | 2.37e-1 | 2.37e-1 | 0.000 | 0.000 |
| dense | 0 | 3.54e-4 | 2.26e-4 | 1.000 | 1.000 |
| dense | 0.5 | 1.17e-3 | 3.58e-4 | 1.000 | 1.000 |
| dense | 1 | 1.83e-2 | 3.05e-3 | 0.000 | 1.000 |
| dense | 1.5 | 6.86e-2 | 1.70e-2 | 0.000 | 0.042 |
| dense | 2 | 1.25e-1 | 5.88e-2 | 0.000 | 0.000 |
| dense | 2.5 | 2.00e-1 | 1.32e-1 | 0.000 | 0.000 |
| dense | 3 | 2.64e-1 | 2.64e-1 | 0.000 | 0.000 |
| extreme | 0 | 3.08e-2 | 1.66e-2 | 0.000 | 0.192 |
| extreme | 0.5 | 4.99e-2 | 2.06e-2 | 0.000 | 0.003 |
| extreme | 1 | 1.13e-1 | 5.53e-2 | 0.000 | 0.000 |
| extreme | 1.5 | 2.03e-1 | 1.51e-1 | 0.000 | 0.000 |
| extreme | 2 | 2.81e-1 | 2.81e-1 | 0.000 | 0.000 |
| extreme | 2.5 | 3.32e-1 | 3.32e-1 | 0.000 | 0.000 |
| extreme | 3 | 3.68e-1 | 3.68e-1 | 0.000 | 0.000 |

_Produced by `photon-bench sweep` in 296 s._

## 3. Working distance (SIMULATED geometry)

A camera with a 70 degree horizontal field of view sees a strip 280 mm wide at 20 cm and 700 mm at 50 cm. The transmitter therefore shrinks the active region (module size) until it fits the field of view; closer means a smaller region photographed at higher magnification. Cell size is then chosen so a cell covers about 5 or about 3.5 camera pixels. Focus is assumed perfect at every distance, which a real phone will not deliver at 20 cm.

| Panel | Distance | Region shown | Camera px / display px | Profile | Tile success | Expected transport @30 / @60 fps |
|---|---:|---|---:|---|---:|---:|
| 24" 1080p monitor | 20 cm | 640x360 px (177 mm wide) | 3.79 | 1 px cells, 8 colours | 1.000 | 15.14 / 30.27 Mbit/s |
| 24" 1080p monitor | 30 cm | 1280x720 px (354 mm wide) | 2.53 | 2 px cells, 8 colours | 1.000 | 15.28 / 30.55 Mbit/s |
| 24" 1080p monitor | 30 cm | 1280x720 px (354 mm wide) | 2.53 | 1 px cells, 8 colours | 0.000 | 0.00 / 0.00 Mbit/s |
| 24" 1080p monitor | 40 cm | 1600x900 px (442 mm wide) | 1.90 | 3 px cells, 8 colours | 1.000 | 10.23 / 20.47 Mbit/s |
| 24" 1080p monitor | 40 cm | 1600x900 px (442 mm wide) | 1.90 | 2 px cells, 8 colours | 1.000 | 23.22 / 46.45 Mbit/s |
| 24" 1080p monitor | 50 cm | 1920x1080 px (531 mm wide) | 1.52 | 3 px cells, 8 colours | 1.000 | 15.21 / 30.41 Mbit/s |
| 24" 1080p monitor | 50 cm | 1920x1080 px (531 mm wide) | 1.52 | 2 px cells, 8 colours | 1.000 | 33.64 / 67.28 Mbit/s |
| 15.6" 1080p laptop | 20 cm | 1280x720 px (229 mm wide) | 2.46 | 2 px cells, 8 colours | 1.000 | 15.28 / 30.55 Mbit/s |
| 15.6" 1080p laptop | 20 cm | 1280x720 px (229 mm wide) | 2.46 | 1 px cells, 8 colours | 0.000 | 0.00 / 0.00 Mbit/s |
| 15.6" 1080p laptop | 30 cm | 1920x1080 px (344 mm wide) | 1.64 | 3 px cells, 8 colours | 1.000 | 15.21 / 30.41 Mbit/s |
| 15.6" 1080p laptop | 30 cm | 1920x1080 px (344 mm wide) | 1.64 | 2 px cells, 8 colours | 1.000 | 33.64 / 67.28 Mbit/s |
| 15.6" 1080p laptop | 40 cm | 1920x1080 px (344 mm wide) | 1.23 | 4 px cells, 8 colours | 1.000 | 8.37 / 16.74 Mbit/s |
| 15.6" 1080p laptop | 40 cm | 1920x1080 px (344 mm wide) | 1.23 | 3 px cells, 8 colours | 1.000 | 15.21 / 30.41 Mbit/s |
| 15.6" 1080p laptop | 50 cm | 1920x1080 px (344 mm wide) | 0.98 | 5 px cells, 8 colours | 1.000 | 5.21 / 10.43 Mbit/s |
| 15.6" 1080p laptop | 50 cm | 1920x1080 px (344 mm wide) | 0.98 | 4 px cells, 8 colours | 1.000 | 8.37 / 16.74 Mbit/s |

_Produced by `photon-bench distance` in 2 s._

## 4. Erasure coding: transmitted symbols needed, as a multiple of K (symbol-level simulation)

Independent random symbol loss, no optics involved. "Ideal" is what a perfect erasure code needs. A value of 1.25 means the transmitter had to show 1.25 x K symbols before the receiver could finish.

| K (source symbols) | Loss | Ideal 1/(1-p) | RaptorQ | LT (robust soliton) | Repeat (carousel) |
|---:|---:|---:|---:|---:|---:|
| 10 | 0% | 1.000 | 1.000 | 1.777 | 1.000 |
| 10 | 5% | 1.053 | 1.058 | 1.877 | 1.282 |
| 10 | 20% | 1.250 | 1.255 | 2.185 | 1.878 |
| 10 | 50% | 2.000 | 1.915 | 3.802 | 4.195 |
| 36 | 0% | 1.000 | 1.000 | 1.628 | 1.000 |
| 36 | 5% | 1.053 | 1.047 | 1.683 | 1.642 |
| 36 | 20% | 1.250 | 1.235 | 2.075 | 2.740 |
| 36 | 50% | 2.000 | 1.954 | 3.185 | 6.142 |
| 100 | 0% | 1.000 | 1.000 | 1.379 | 1.000 |
| 100 | 5% | 1.053 | 1.056 | 1.456 | 2.010 |
| 100 | 20% | 1.250 | 1.259 | 1.731 | 3.372 |
| 100 | 50% | 2.000 | 1.992 | 2.796 | 7.868 |
| 1000 | 0% | 1.000 | 1.000 | 1.171 | 1.000 |
| 1000 | 5% | 1.053 | 1.056 | 1.260 | 2.640 |
| 1000 | 20% | 1.250 | 1.247 | 1.455 | 4.437 |
| 1000 | 50% | 2.000 | 1.963 | 2.291 | 9.973 |
| 10000 | 0% | 1.000 | 1.000 | 1.077 | 1.000 |
| 10000 | 5% | 1.053 | 1.051 | 1.135 | 3.607 |
| 10000 | 20% | 1.250 | 1.251 | 1.343 | 6.717 |
| 10000 | 50% | 2.000 | 2.000 | 2.142 | 13.246 |

![FEC overhead](fec_overhead.svg)

_Produced by `photon-bench fec` in 1 s._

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

## 6. Processing cost (MEASURED on this host: Apple M4 Pro, 12 threads)

Real wall-clock measurements of the actual encoder and decoder, on synthetic 3840x2160 NV12 frames. An iPhone has fewer and slower cores than this machine; these figures bound what the phone can do but do not replace profiling on it.

| Profile | Render (1080p frame) | Decode, tracking (4K NV12) | Decode, cold acquisition | Stages: lock / register / sample / slice+RS |
|---|---:|---:|---:|---|
| prototype | 0.76 ms (1323 fps) | 1.70 ms (587 fps) | 14.0 ms | 0.09 / 0.70 / 0.62 / 0.29 ms |
| robust | 0.80 ms (1253 fps) | 2.01 ms (498 fps) | 11.0 ms | 0.10 / 0.71 / 0.74 / 0.46 ms |
| balanced | 1.31 ms (763 fps) | 2.00 ms (500 fps) | 7.5 ms | 0.09 / 0.47 / 0.77 / 0.66 ms |
| fast | 1.82 ms (549 fps) | 3.22 ms (311 fps) | 9.0 ms | 0.10 / 0.51 / 1.34 / 1.26 ms |
| dense | 1.36 ms (734 fps) | 2.45 ms (408 fps) | 16.2 ms | 0.10 / 0.49 / 0.69 / 1.17 ms |
| extreme | 1.91 ms (523 fps) | 3.71 ms (270 fps) | 14.4 ms | 0.10 / 0.52 / 1.30 / 1.78 ms |

| Payload | Size | Archive | Ratio | Pack + FEC setup |
|---|---:|---:|---:|---:|
| random | 50.0 MB | 50.0 MB | 1.00x | 0.27 s (188 MB/s) |
| source | 50.0 MB | 9.1 MB | 5.49x | 0.32 s (155 MB/s) |

_Produced by `photon-bench speed` in 7 s._

## 7. Example frames

`frame_displayed.png` is one transmitted frame (balanced profile). `frame_captured_crop.png` is the top-left corner of the same frame as the simulated 4K camera sees it.

_Produced by `photon-bench frames` in 0 s._

## 8. Display response and camera frame rate (SIMULATED link)

A 4 MB random file is sent while the simulated panel's pixel response time constant and the camera frame rate are varied; everything else is the nominal channel. "fail" means the transfer did not complete within eight passes over the data. This is the experiment that decides whether 60 data frames per second is usable on a given panel, and what happens if the phone does not offer a 120 fps 4K mode. In quick mode only two time constants are run.

| Profile | Timing | Max transport | Verified goodput at panel time constant 0.5 / 2 / 4 / 6 / 8 / 12 ms |
|---|---|---:|---|
| balanced | 30 data fps, 60 fps camera | 15.21 Mbit/s | 15.00 / 14.90 / 14.88 / 14.97 / 14.97 / 14.96 |
| balanced | 60 data fps, 120 fps camera | 30.41 Mbit/s | 29.73 / 29.54 / 29.48 / 29.65 / 29.58 / 16.27 |
| balanced | 60 data fps, 60 fps camera | 30.41 Mbit/s | 25.18 / 22.59 / 18.37 / 20.60 / 21.12 / 18.98 |
| balanced | 30 data fps, 30 fps camera | 15.21 Mbit/s | 12.52 / 11.44 / 10.26 / 11.62 / 12.87 / 14.84 |
| fast | 30 data fps, 60 fps camera | 33.64 Mbit/s | 32.92 / 32.99 / 32.83 / 32.96 / 32.87 / 32.80 |
| fast | 60 data fps, 120 fps camera | 67.28 Mbit/s | 64.44 / 64.13 / 64.22 / 63.55 / 62.94 / 27.43 |
| fast | 60 data fps, 60 fps camera | 67.28 Mbit/s | 57.63 / 50.16 / 38.27 / 41.51 / 42.18 / 35.45 |
| fast | 30 data fps, 30 fps camera | 33.64 Mbit/s | 29.45 / 25.53 / 20.17 / 23.09 / 25.38 / 30.37 |

![timing balanced](timing_balanced.svg)

![timing fast](timing_fast.svg)

_Produced by `photon-bench timing` in 588 s._

