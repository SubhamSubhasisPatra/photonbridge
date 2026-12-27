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

