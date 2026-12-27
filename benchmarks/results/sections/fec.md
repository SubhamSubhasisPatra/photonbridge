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

