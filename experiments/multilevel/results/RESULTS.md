# Results: Colour cells: 8 and 64 colours

**Simulated.** Produced by `photon-bench experiment --family multilevel`. Static frames through the simulated 4K camera (region at 90% of the frame width, about 1.8 camera pixels per display pixel, nominal noise, crosstalk and vignetting), Reed-Solomon parity 32, 2 frame(s) per point. "Expected transport" is the layout's payload rate at 30 frames per second multiplied by the measured tile success rate; it is not a transfer measurement.

| Modulation | Cell | Camera px per cell | Blur sigma | Raw @30 fps | Tile success | Pre-FEC BER | Expected transport @30 fps |
|---|---:|---:|---:|---:|---:|---:|---:|
| rgb8 | 2 px | 3.6 | 0.5 | 39.86 Mbit/s | 1.000 | 0.00e0 | 33.64 Mbit/s |
| rgb8 | 3 px | 5.4 | 0.5 | 18.01 Mbit/s | 1.000 | 0.00e0 | 15.21 Mbit/s |
| rgb8 | 4 px | 7.2 | 0.5 | 9.93 Mbit/s | 1.000 | 0.00e0 | 8.37 Mbit/s |
| rgb8 | 2 px | 3.6 | 1 | 39.86 Mbit/s | 1.000 | 0.00e0 | 33.64 Mbit/s |
| rgb8 | 3 px | 5.4 | 1 | 18.01 Mbit/s | 1.000 | 0.00e0 | 15.21 Mbit/s |
| rgb8 | 4 px | 7.2 | 1 | 9.93 Mbit/s | 1.000 | 0.00e0 | 8.37 Mbit/s |
| rgb8 | 2 px | 3.6 | 1.5 | 39.86 Mbit/s | 0.694 | 5.53e-3 | 23.34 Mbit/s |
| rgb8 | 3 px | 5.4 | 1.5 | 18.01 Mbit/s | 1.000 | 0.00e0 | 15.21 Mbit/s |
| rgb8 | 4 px | 7.2 | 1.5 | 9.93 Mbit/s | 1.000 | 0.00e0 | 8.37 Mbit/s |
| rgb8 | 2 px | 3.6 | 2 | 39.86 Mbit/s | 0.000 | 1.07e-1 | 0.00 Mbit/s |
| rgb8 | 3 px | 5.4 | 2 | 18.01 Mbit/s | 1.000 | 0.00e0 | 15.21 Mbit/s |
| rgb8 | 4 px | 7.2 | 2 | 9.93 Mbit/s | 1.000 | 0.00e0 | 8.37 Mbit/s |
| rgb64 | 2 px | 3.6 | 0.5 | 76.03 Mbit/s | 0.000 | 2.05e-2 | 0.00 Mbit/s |
| rgb64 | 3 px | 5.4 | 0.5 | 34.58 Mbit/s | 1.000 | 3.44e-4 | 29.58 Mbit/s |
| rgb64 | 4 px | 7.2 | 0.5 | 19.14 Mbit/s | 1.000 | 1.57e-6 | 16.36 Mbit/s |
| rgb64 | 2 px | 3.6 | 1 | 76.03 Mbit/s | 0.000 | 5.56e-2 | 0.00 Mbit/s |
| rgb64 | 3 px | 5.4 | 1 | 34.58 Mbit/s | 0.986 | 3.05e-3 | 29.17 Mbit/s |
| rgb64 | 4 px | 7.2 | 1 | 19.14 Mbit/s | 1.000 | 1.32e-4 | 16.36 Mbit/s |
| rgb64 | 2 px | 3.6 | 1.5 | 76.03 Mbit/s | 0.000 | 1.50e-1 | 0.00 Mbit/s |
| rgb64 | 3 px | 5.4 | 1.5 | 34.58 Mbit/s | 0.000 | 1.68e-2 | 0.00 Mbit/s |
| rgb64 | 4 px | 7.2 | 1.5 | 19.14 Mbit/s | 1.000 | 1.19e-3 | 16.36 Mbit/s |
| rgb64 | 2 px | 3.6 | 2 | 76.03 Mbit/s | 0.000 | 2.82e-1 | 0.00 Mbit/s |
| rgb64 | 3 px | 5.4 | 2 | 34.58 Mbit/s | 0.000 | 5.83e-2 | 0.00 Mbit/s |
| rgb64 | 4 px | 7.2 | 2 | 19.14 Mbit/s | 0.250 | 8.07e-3 | 4.09 Mbit/s |

![expected transport](expected_transport.svg)
