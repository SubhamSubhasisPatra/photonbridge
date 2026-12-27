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

