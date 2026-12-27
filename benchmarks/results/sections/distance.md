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

