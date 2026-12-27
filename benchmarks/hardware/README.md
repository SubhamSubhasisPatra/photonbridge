# Hardware measurements

**This folder is empty on purpose.** No PhotonBridge transfer has been run
between a real display and a real iPhone. When one is, record it here.

## Procedure

1. Transmitter: note the computer, the display (model, native resolution,
   refresh rate, brightness), the app version and the `reference frames` block of `--selftest`.
2. Receiver: note the phone, the iOS version, and from the app's diagnostics
   panel the active capture format (size, frame rate, binned or not, field of
   view), shutter, ISO, and the reported camera pixels per display pixel.
3. Mount the phone. Measure the distance from lens to screen.
4. Channel test first: start **Test pattern** on the transmitter with the
   profile under test and record, after 30 s, the tile success rate, channel
   byte error rate and verified test bytes per second.
5. File test: send each payload three times and record what the receiver shows
   on completion: files, bytes, transfer seconds, transport Mbit/s, verified
   goodput Mbit/s, tile success, display frame loss.
6. Repeat at 20, 30, 40 and 50 cm, and at two screen brightness levels.

## Record format

One CSV per session, `YYYY-MM-DD-<display>-<phone>.csv`, with the columns

```
profile,data_fps,camera_format,camera_fps,shutter_s,iso,distance_cm,brightness,
payload,file_bytes,success,transfer_s,transport_mbps,goodput_mbps,
tile_success,display_frame_loss,channel_byte_error_rate,scale_cam_px_per_display_px,notes
```

Only rows with `success = true` (all SHA-256 checks passed on the phone) count
as goodput. Do not mix these files with the simulated results in `../results/`.
