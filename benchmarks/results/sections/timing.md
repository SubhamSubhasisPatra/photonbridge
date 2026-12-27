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

