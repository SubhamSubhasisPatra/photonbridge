# Results: Spatial multiplexing: how many parallel cells the camera can separate

**Simulated.** Produced by `photon-bench experiment --family visual-mimo`. Static frames through the simulated 4K camera (region at 90% of the frame width, about 1.8 camera pixels per display pixel, nominal noise, crosstalk and vignetting), Reed-Solomon parity 32, 2 frame(s) per point. "Expected transport" is the layout's payload rate at 30 frames per second multiplied by the measured tile success rate; it is not a transfer measurement.

| Modulation | Cell | Camera px per cell | Blur sigma | Raw @30 fps | Tile success | Pre-FEC BER | Expected transport @30 fps |
|---|---:|---:|---:|---:|---:|---:|---:|
| rgb8 | 1 px | 1.8 | 0.5 | 148.85 Mbit/s | 0.000 | 1.11e-1 | 0.00 Mbit/s |
| rgb8 | 2 px | 3.6 | 0.5 | 39.86 Mbit/s | 1.000 | 0.00e0 | 33.64 Mbit/s |
| rgb8 | 3 px | 5.4 | 0.5 | 18.01 Mbit/s | 1.000 | 0.00e0 | 15.21 Mbit/s |
| rgb8 | 4 px | 7.2 | 0.5 | 9.93 Mbit/s | 1.000 | 0.00e0 | 8.37 Mbit/s |
| rgb8 | 5 px | 9.0 | 0.5 | 6.19 Mbit/s | 1.000 | 0.00e0 | 5.21 Mbit/s |
| rgb8 | 6 px | 10.8 | 0.5 | 4.38 Mbit/s | 1.000 | 0.00e0 | 3.69 Mbit/s |
| rgb8 | 1 px | 1.8 | 1 | 148.85 Mbit/s | 0.000 | 2.01e-1 | 0.00 Mbit/s |
| rgb8 | 2 px | 3.6 | 1 | 39.86 Mbit/s | 1.000 | 0.00e0 | 33.64 Mbit/s |
| rgb8 | 3 px | 5.4 | 1 | 18.01 Mbit/s | 1.000 | 0.00e0 | 15.21 Mbit/s |
| rgb8 | 4 px | 7.2 | 1 | 9.93 Mbit/s | 1.000 | 0.00e0 | 8.37 Mbit/s |
| rgb8 | 5 px | 9.0 | 1 | 6.19 Mbit/s | 1.000 | 0.00e0 | 5.21 Mbit/s |
| rgb8 | 6 px | 10.8 | 1 | 4.38 Mbit/s | 1.000 | 0.00e0 | 3.69 Mbit/s |
| rgb8 | 1 px | 1.8 | 1.5 | 148.85 Mbit/s | 0.000 | 2.73e-1 | 0.00 Mbit/s |
| rgb8 | 2 px | 3.6 | 1.5 | 39.86 Mbit/s | 0.694 | 5.53e-3 | 23.34 Mbit/s |
| rgb8 | 3 px | 5.4 | 1.5 | 18.01 Mbit/s | 1.000 | 0.00e0 | 15.21 Mbit/s |
| rgb8 | 4 px | 7.2 | 1.5 | 9.93 Mbit/s | 1.000 | 0.00e0 | 8.37 Mbit/s |
| rgb8 | 5 px | 9.0 | 1.5 | 6.19 Mbit/s | 1.000 | 0.00e0 | 5.21 Mbit/s |
| rgb8 | 6 px | 10.8 | 1.5 | 4.38 Mbit/s | 1.000 | 0.00e0 | 3.69 Mbit/s |
| rgb8 | 1 px | 1.8 | 2 | 148.85 Mbit/s | 0.000 | 3.21e-1 | 0.00 Mbit/s |
| rgb8 | 2 px | 3.6 | 2 | 39.86 Mbit/s | 0.000 | 1.07e-1 | 0.00 Mbit/s |
| rgb8 | 3 px | 5.4 | 2 | 18.01 Mbit/s | 1.000 | 0.00e0 | 15.21 Mbit/s |
| rgb8 | 4 px | 7.2 | 2 | 9.93 Mbit/s | 1.000 | 0.00e0 | 8.37 Mbit/s |
| rgb8 | 5 px | 9.0 | 2 | 6.19 Mbit/s | 1.000 | 0.00e0 | 5.21 Mbit/s |
| rgb8 | 6 px | 10.8 | 2 | 4.38 Mbit/s | 1.000 | 0.00e0 | 3.69 Mbit/s |

![expected transport](expected_transport.svg)
