# Results: Binary (black/white) cells

**Simulated.** Produced by `photon-bench experiment --family binary`. Static frames through the simulated 4K camera (region at 90% of the frame width, about 1.8 camera pixels per display pixel, nominal noise, crosstalk and vignetting), Reed-Solomon parity 32, 2 frame(s) per point. "Expected transport" is the layout's payload rate at 30 frames per second multiplied by the measured tile success rate; it is not a transfer measurement.

| Modulation | Cell | Camera px per cell | Blur sigma | Raw @30 fps | Tile success | Pre-FEC BER | Expected transport @30 fps |
|---|---:|---:|---:|---:|---:|---:|---:|
| binary | 1 px | 1.8 | 0.5 | 53.42 Mbit/s | 0.097 | 1.74e-2 | 4.37 Mbit/s |
| binary | 2 px | 3.6 | 0.5 | 13.56 Mbit/s | 1.000 | 0.00e0 | 11.61 Mbit/s |
| binary | 3 px | 5.4 | 0.5 | 6.09 Mbit/s | 1.000 | 0.00e0 | 5.16 Mbit/s |
| binary | 4 px | 7.2 | 0.5 | 3.33 Mbit/s | 1.000 | 0.00e0 | 2.83 Mbit/s |
| binary | 1 px | 1.8 | 1 | 53.42 Mbit/s | 0.000 | 1.48e-1 | 0.00 Mbit/s |
| binary | 2 px | 3.6 | 1 | 13.56 Mbit/s | 1.000 | 0.00e0 | 11.61 Mbit/s |
| binary | 3 px | 5.4 | 1 | 6.09 Mbit/s | 1.000 | 0.00e0 | 5.16 Mbit/s |
| binary | 4 px | 7.2 | 1 | 3.33 Mbit/s | 1.000 | 0.00e0 | 2.83 Mbit/s |
| binary | 1 px | 1.8 | 1.5 | 53.42 Mbit/s | 0.000 | 2.50e-1 | 0.00 Mbit/s |
| binary | 2 px | 3.6 | 1.5 | 13.56 Mbit/s | 0.857 | 2.85e-3 | 9.95 Mbit/s |
| binary | 3 px | 5.4 | 1.5 | 6.09 Mbit/s | 1.000 | 0.00e0 | 5.16 Mbit/s |
| binary | 4 px | 7.2 | 1.5 | 3.33 Mbit/s | 1.000 | 0.00e0 | 2.83 Mbit/s |
| binary | 1 px | 1.8 | 2 | 53.42 Mbit/s | 0.000 | 3.09e-1 | 0.00 Mbit/s |
| binary | 2 px | 3.6 | 2 | 13.56 Mbit/s | 0.000 | 9.56e-2 | 0.00 Mbit/s |
| binary | 3 px | 5.4 | 2 | 6.09 Mbit/s | 1.000 | 0.00e0 | 5.16 Mbit/s |
| binary | 4 px | 7.2 | 2 | 3.33 Mbit/s | 1.000 | 0.00e0 | 2.83 Mbit/s |

![expected transport](expected_transport.svg)
