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

