# Results: Grey-level cells

**Simulated.** Produced by `photon-bench experiment --family grayscale`. Static frames through the simulated 4K camera (region at 90% of the frame width, about 1.8 camera pixels per display pixel, nominal noise, crosstalk and vignetting), Reed-Solomon parity 32, 2 frame(s) per point. "Expected transport" is the layout's payload rate at 30 frames per second multiplied by the measured tile success rate; it is not a transfer measurement.

| Modulation | Cell | Camera px per cell | Blur sigma | Raw @30 fps | Tile success | Pre-FEC BER | Expected transport @30 fps |
|---|---:|---:|---:|---:|---:|---:|---:|
| gray4 | 2 px | 3.6 | 0.5 | 27.01 Mbit/s | 0.413 | 7.22e-3 | 9.49 Mbit/s |
| gray4 | 3 px | 5.4 | 0.5 | 12.15 Mbit/s | 1.000 | 0.00e0 | 10.28 Mbit/s |
| gray4 | 4 px | 7.2 | 0.5 | 6.55 Mbit/s | 1.000 | 0.00e0 | 5.56 Mbit/s |
| gray4 | 2 px | 3.6 | 1 | 27.01 Mbit/s | 0.000 | 4.81e-2 | 0.00 Mbit/s |
| gray4 | 3 px | 5.4 | 1 | 12.15 Mbit/s | 0.979 | 1.74e-3 | 10.06 Mbit/s |
| gray4 | 4 px | 7.2 | 1 | 6.55 Mbit/s | 1.000 | 0.00e0 | 5.56 Mbit/s |
| gray4 | 2 px | 3.6 | 1.5 | 27.01 Mbit/s | 0.000 | 1.32e-1 | 0.00 Mbit/s |
| gray4 | 3 px | 5.4 | 1.5 | 12.15 Mbit/s | 0.000 | 2.25e-2 | 0.00 Mbit/s |
| gray4 | 4 px | 7.2 | 1.5 | 6.55 Mbit/s | 0.929 | 1.65e-3 | 5.17 Mbit/s |
| gray4 | 2 px | 3.6 | 2 | 27.01 Mbit/s | 0.000 | 2.70e-1 | 0.00 Mbit/s |
| gray4 | 3 px | 5.4 | 2 | 12.15 Mbit/s | 0.000 | 7.27e-2 | 0.00 Mbit/s |
| gray4 | 4 px | 7.2 | 2 | 6.55 Mbit/s | 0.000 | 1.56e-2 | 0.00 Mbit/s |
| gray8 | 2 px | 3.6 | 0.5 | 39.86 Mbit/s | 0.000 | 3.75e-2 | 0.00 Mbit/s |
| gray8 | 3 px | 5.4 | 0.5 | 18.01 Mbit/s | 0.986 | 1.97e-3 | 15.00 Mbit/s |
| gray8 | 4 px | 7.2 | 0.5 | 9.93 Mbit/s | 1.000 | 1.96e-5 | 8.37 Mbit/s |
| gray8 | 2 px | 3.6 | 1 | 39.86 Mbit/s | 0.000 | 8.89e-2 | 0.00 Mbit/s |
| gray8 | 3 px | 5.4 | 1 | 18.01 Mbit/s | 0.000 | 2.94e-2 | 0.00 Mbit/s |
| gray8 | 4 px | 7.2 | 1 | 9.93 Mbit/s | 0.325 | 7.17e-3 | 2.72 Mbit/s |
| gray8 | 2 px | 3.6 | 1.5 | 39.86 Mbit/s | 0.000 | 2.12e-1 | 0.00 Mbit/s |
| gray8 | 3 px | 5.4 | 1.5 | 18.01 Mbit/s | 0.000 | 6.08e-2 | 0.00 Mbit/s |
| gray8 | 4 px | 7.2 | 1.5 | 9.93 Mbit/s | 0.000 | 2.88e-2 | 0.00 Mbit/s |
| gray8 | 2 px | 3.6 | 2 | 39.86 Mbit/s | 0.000 | 3.37e-1 | 0.00 Mbit/s |
| gray8 | 3 px | 5.4 | 2 | 18.01 Mbit/s | 0.000 | 1.14e-1 | 0.00 Mbit/s |
| gray8 | 4 px | 7.2 | 2 | 9.93 Mbit/s | 0.000 | 5.24e-2 | 0.00 Mbit/s |
| gray16 | 2 px | 3.6 | 0.5 | 53.08 Mbit/s | 0.000 | 6.02e-2 | 0.00 Mbit/s |
| gray16 | 3 px | 5.4 | 0.5 | 24.22 Mbit/s | 0.000 | 1.37e-2 | 0.00 Mbit/s |
| gray16 | 4 px | 7.2 | 0.5 | 13.04 Mbit/s | 0.839 | 4.78e-3 | 9.29 Mbit/s |
| gray16 | 2 px | 3.6 | 1 | 53.08 Mbit/s | 0.000 | 1.38e-1 | 0.00 Mbit/s |
| gray16 | 3 px | 5.4 | 1 | 24.22 Mbit/s | 0.000 | 5.00e-2 | 0.00 Mbit/s |
| gray16 | 4 px | 7.2 | 1 | 13.04 Mbit/s | 0.000 | 2.12e-2 | 0.00 Mbit/s |
| gray16 | 2 px | 3.6 | 1.5 | 53.08 Mbit/s | 0.000 | 2.75e-1 | 0.00 Mbit/s |
| gray16 | 3 px | 5.4 | 1.5 | 24.22 Mbit/s | 0.000 | 9.88e-2 | 0.00 Mbit/s |
| gray16 | 4 px | 7.2 | 1.5 | 13.04 Mbit/s | 0.000 | 4.85e-2 | 0.00 Mbit/s |
| gray16 | 2 px | 3.6 | 2 | 53.08 Mbit/s | 0.000 | 3.79e-1 | 0.00 Mbit/s |
| gray16 | 3 px | 5.4 | 2 | 24.22 Mbit/s | 0.000 | 1.67e-1 | 0.00 Mbit/s |
| gray16 | 4 px | 7.2 | 2 | 13.04 Mbit/s | 0.000 | 8.48e-2 | 0.00 Mbit/s |

![expected transport](expected_transport.svg)
