# Source notes: receiver hardware, upgrade hardware, FEC

Collected 2026-12-24. Tags: **[V]** primary page read; **[PV]** search snippet or
secondary source only; **[UNVERIFIED]** could not be confirmed. These notes feed
`docs/research.md`; nothing here is a PhotonBridge measurement.

## A. iPhone 17 Pro Max capture

1. **Rear cameras [V]** — https://support.apple.com/en-us/125091
   - Fusion Main 48 MP, 24 mm, f/1.78, sensor-shift OIS; 12 MP "optical-quality" 2x (48 mm).
   - Fusion Ultra Wide 48 MP, 13 mm, f/2.2, 120 deg. Fusion Telephoto 48 MP, 100 mm (4x), f/2.8.
2. **Video modes [V]** (same page) — 4K Dolby Vision at 24/25/30/60 fps and 100/120 fps
   on the Fusion Main only. 1080p up to 120 fps; slo-mo 1080p up to 240 fps. ProRes
   4K120 needs external recording; the HEVC 4K120 line carries no such note.
3. **4K120 for third-party apps [PV]** — Kino 1.2 records 4K120 on iPhone 16 Pro
   (https://petapixel.com/2024/11/13/kino-1-2-adds-4k-120fps-camera-control-and-10-new-languages);
   developer reports of 4K120 capture on 16 Pro (https://developer.apple.com/forums/thread/773071).
   An Apple statement that `AVCaptureVideoDataOutput` delivers 4K120 on the 17 Pro Max is
   **UNVERIFIED**: enumerate `device.formats` / `videoSupportedFrameRateRanges` at run time.
   Binning / field-of-view crop at 4K120: **UNVERIFIED** (read `isVideoBinned`, `videoFieldOfView`).
   `isAutoVideoFrameRateEnabled` lowers the frame rate in low light; keep it off [V]
   (https://developer.apple.com/documentation/avfoundation/avcapturedevice/isautovideoframerateenabled).
4. **Minimum focus distance** — Apple publishes no per-model figure; read
   `AVCaptureDevice.minimumFocusDistance` (mm) [V]
   (https://developer.apple.com/documentation/avfoundation/avcapturedevice/minimumfocusdistance).
   Reports: 14 Pro ~200 mm, 15 Pro ~20 cm [PV]; 17 Pro Max ~15 cm from one user report
   [PV]. Exact value **UNVERIFIED**; plan for 15–20 cm.
   The Camera app switches to the Ultra Wide for macro [V]
   (https://support.apple.com/guide/iphone/take-macro-photos-and-videos-iphfaacf2eb0/ios).
   Using `.builtInWideAngleCamera` (a single physical camera) avoids the switch, and
   virtual devices do not support custom exposure or arbitrary focus/white-balance locks [V]
   (https://developer.apple.com/documentation/avfoundation/avcapturedevice/devicetype-swift.struct/builtintriplecamera).
5. **Horizontal field of view** — `videoFieldOfView` is the format's horizontal FOV in
   degrees [V]. Derived (not an Apple figure): 24 mm-equivalent gives ~71.6 deg. Formats
   differ, so read it at run time; the 17 Pro Max value is **UNVERIFIED**.
6. **AVFoundation controls [V]** (https://developer.apple.com/documentation/avfoundation/)
   - `setExposureModeCustom(duration:iso:completionHandler:)`
   - `setFocusModeLocked(lensPosition:completionHandler:)` — 0.0–1.0, not a distance
   - `setWhiteBalanceModeLocked(with:completionHandler:)`
   - `activeVideoMinFrameDuration` / `activeVideoMaxFrameDuration`
   - `AVCaptureConnection.preferredVideoStabilizationMode` (default `.off`)
   - `AVCaptureVideoDataOutput.alwaysDiscardsLateVideoFrames` (default `true`)
   - `isGeometricDistortionCorrectionEnabled` (default `true` where supported)
   - `automaticallyAdjustsVideoHDREnabled` (default `true`; set false, then `isVideoHDREnabled = false`)
   - Pixel formats, TN3121: '420v' and '420f' bi-planar are native; 'BGRA' is not a native
     capture format and costs a conversion and ~2.6x the memory
     (https://developer.apple.com/documentation/technotes/tn3121-selecting-a-pixel-format-for-an-avcapturevideodataoutput).
7. **Rolling shutter [V]** — CineD lab test, iPhone 17 Pro, 24 mm main: ~3 ms at
   3840x2160 (measured at 25 fps); 13 mm: 6 ms; 100 mm: 5.8 ms
   (https://www.cined.com/lab-test-of-the-iphone-17-pro-rolling-shutter-dynamic-range-trials-and-exposure-challenges/).
   Readout time in the 4K120 mode: **UNVERIFIED**.

## B. Upgrade-path hardware

8. **Machine-vision cameras**
   - Teledyne FLIR Blackfly S BFS-U3-51S5: 2448x2048, Sony IMX250 global shutter, 73–75 fps,
     USB 3.1 [V] (https://softwareservices.flir.com/BFS-U3-51S5/latest/Model/spec.html). Price **UNVERIFIED**.
   - Basler ace 2 a2A1920-160ucBAS: IMX392 global shutter, 1920x1200, 164 fps, USB 3.0 [V]
     (https://docs.baslerweb.com/a2a1920-160ucbas). Mono sibling lists around EUR 329 [PV].
   - Teledyne FLIR Oryx 10GigE: ORX-10GS-51S5 5 MP 162 fps (USD 2,258);
     ORX-10GS-123S6 12.3 MP 68 fps (USD 4,666) [V]
     (https://www.teledynevisionsolutions.com/products/oryx-10gige).
9. **Displays**
   - ASUS ROG Swift Pro PG248QP: 1080p TN, 540 Hz [V]; measured ~1.8 ms average transition [PV].
   - ASUS ROG Swift OLED PG27AQDP: 1440p, 480 Hz, 0.03 ms GTG claimed [PV].
   - MSI MPG 322URX: 32" 4K 240 Hz QD-OLED [PV].
   - Inference: on fast LCDs the pixel transition time approaches the frame period, so
     adjacent frames bleed; OLED transitions are sub-millisecond.
10. **Dedicated optical links**
    - IEEE 802.11bb (Li-Fi, 2023): 800–1000 nm, 10 Mbit/s–9.6 Gbit/s; products ~250 Mbit/s–1 Gbit/s
      [V] (https://spectrum.ieee.org/lifi-standards).
    - IEEE 802.15.7-2011: PHY I 11.67–266.6 kb/s, PHY II 1.25–96 Mb/s, PHY III 12–96 Mb/s [PV].
    - Lab records [PV]: >3 Gb/s single GaN micro-LED (Tsonev et al., IEEE PTL 26(7), 2014);
      9 Gb/s 450 nm laser diode over 5 m (Chi et al., Opt. Express 23(10), 2015);
      15.73 Gb/s with four off-the-shelf LEDs (Bian, Tavakkolnia, Haas, JLT 37, 2019,
      DOI 10.1109/JLT.2019.2906464).
    - IrDA: SIR 115.2 kbit/s, FIR 4 Mbit/s, VFIR 16 Mbit/s [PV].
    - TOSLINK audio modules: up to ~15 Mb/s; the 125 Mb/s figure belongs to a Fast-Ethernet
      plastic-fibre transceiver (Toshiba TODX2701A), not the S/PDIF jack [PV].
    - 100BASE-FX: 100 Mb/s over multimode fibre [PV]. Media-converter "data diodes":
      https://github.com/Vrolijk/OSDD/blob/main/datadiode_hardware_setups.md [V].
    - Every one of these needs an emitter, dongle or NIC on the transmitting computer.
      Screen-to-camera is the only option that needs no sender hardware.

## C. Forward error correction

11. **RFC 6330 (RaptorQ) [V]** — Luby, Shokrollahi, Watson, Stockhammer, Minder, Aug 2011
    (https://www.rfc-editor.org/rfc/rfc6330.txt). K'max = 56,403 symbols per block; at most
    256 source blocks. Section 5.8 bounds decoder failure at 1/100 with K' symbols,
    1/10,000 with K'+1 and 1/1,000,000 with K'+2.
12. **LT / Raptor** — M. Luby, "LT codes", FOCS 2002, DOI 10.1109/SFCS.2002.1181950 [PV];
    A. Shokrollahi, "Raptor codes", IEEE Trans. Inf. Theory 52(6), 2006,
    DOI 10.1109/TIT.2006.874390 [PV]. MacKay, "Fountain codes", IEE Proc.-Commun. 152(6),
    2005: LT recovers K ~ 10,000 with "an overhead of about 5%" when tuned; his example
    is closer to 10% [V] (https://www.inference.org.uk/mackay/fountain.pdf).
13. **Rust `raptorq` crate [V]** — Apache-2.0, https://github.com/cberner/raptorq.
    README (Ryzen 9 9950X3D, 1280-byte symbols): decode 7,053 Mbit/s at 1,000 symbols,
    5,060 at 10,000, 2,498 at 50,000. Raspberry Pi 3 B+: decode 182 / 130 / 87 Mbit/s.
14. **Wirehair [V]** — fountain code by C. A. Taylor, BSD-3-Clause
    (https://github.com/catid/wirehair); used by libcimbar together with Reed-Solomon and
    zstd; libcimbar claims 850 kbit/s (~106 kB/s) (https://github.com/sz3/libcimbar).
15. **LDPC** — DVB-S2 (LDPC+BCH) operates about 0.7–1 dB from the Shannon limit [PV]
    (https://dvb.org/?p=8117). The gain depends on soft-decision input [PV]
    (https://arxiv.org/abs/1210.0149). A specific soft-vs-hard dB figure: **UNVERIFIED**.
