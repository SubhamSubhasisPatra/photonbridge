# Research report

Scope: what is known about sending data from a screen to a camera, what the
target hardware can do, which architectures can reach 25 and 100 Mbit/s, and
which algorithms PhotonBridge implements or rejects and why.

Source tags: **[V]** the primary page or paper was read; **[PV]** abstract,
search snippet or secondary source only; **[UNVERIFIED]** could not be
confirmed. Nothing in this document is a PhotonBridge measurement; those are in
`performance.md`.

## 1. Summary

1. The best *measured* screen-to-phone file transfer found is about
   **3.4 Mbit/s** (Decimen, self-reported, one 1 MB run, 49-inch monitor to an
   iPhone 17 Pro Max). The most established open project, libcimbar, reports
   0.85 Mbit/s. Peer-reviewed phone receivers report 0.14–0.3 Mbit/s. Larger
   figures in the literature are either for dedicated cameras at long range
   (PixNet, 12 Mbit/s) or are calculated, not measured.
2. The primary target of 25 Mbit/s verified goodput is therefore roughly
   **7 times the best published measurement**. Arithmetic says the hardware
   allows it; no one has demonstrated it. PhotonBridge implements a design that
   reaches it in simulation and makes no claim beyond that.
3. The limit of Architecture A is the **camera's pixel count and the display's
   response time**, not the screen resolution or the error-correcting code.
4. 100 Mbit/s is out of reach for a 60 Hz 1080p display and a phone camera. It
   needs either a much faster display with a machine-vision camera
   (Architecture B, a research project) or a dedicated emitter and photodiode
   (Architecture C, commodity technology).

## 2. Prior art: screen to camera

| System | Year | Modulation | Best measured throughput | Receiver / display | Tag |
|---|---|---|---|---|---|
| PixNet | 2010 | 2D OFDM | 12 Mbit/s at 10 m | 6 MP camera (not a phone) / 30" LCD | abstract [V], hardware [PV] |
| COBRA | 2012 | 4-colour barcode | 91–172 kbit/s (unconfirmed); 3.0 KB/s goodput when re-measured by RDCode | phone / phone | [PV] |
| LightSync | 2013 | 2 colours + erasure code | about 11 KB/s | phones | [PV] |
| RDCode | 2014 | colour blocks, 3 levels of FEC | 21.8 KB/s, **17.0 KB/s goodput** | Nexus 4, Galaxy S3 / Nexus 7 | [V] |
| Styrofoam | 2014 | RGB + blank frames | 69.1 kbit/s | phones | [V] abstract |
| RainBar | 2015 | colour barcode | about 956 kbit/s | Android phones | [UNVERIFIED] secondary only |
| SoftLight | 2016 | colour + rateless code | 22 KB in 0.6 s (about 290 kbit/s) | Android phones | [PV] |
| InFrame++ | 2015 | hidden in video | 150–240 kbit/s | phone / 120 Hz monitor | [V] |
| ChromaCode | 2018 | hidden in video | 120 kbit/s goodput | phone | [V] |
| MERL visual MIMO | 2020 | RGB QAM, non-binary LDPC | none: mutual information only | tablet cameras / 1080p LCD | [V] |
| Table-based coding | 2026 | lookup-table patterns | none: 34 Gbit/s is calculated for a 76,000 fps camera and a hypothetical micro-LED display | high-speed camera / 4K monitor | [V] |
| libcimbar | 2020– | 16 shapes x 4 colours, RS + wirehair | **852 kbit/s** | phone / monitor | [V] README, self-reported |
| AirQR | 2026 | colour QR + RaptorQ | 53 kB/s | iPhone 17 Pro | [V] README, self-reported |
| Decimen | 2026 | 4 QR codes + LT | **418.5 KB/s** sustained (601.5 peak) | iPhone 17 Pro Max / 49" monitor | [V] README, self-reported |

References:

* Perli, Ahmed, Katabi, "PixNet", MobiCom 2010. https://doi.org/10.1145/1859995.1860012
* Hao, Zhou, Xing, "COBRA", MobiSys 2012. https://doi.org/10.1145/2307636.2307645
* Hu, Gu, Pu, "LightSync", MobiCom 2013. https://doi.org/10.1145/2500423.2500437
* Wang, Ma, Hu, Huai, Peng, Shen, "Enhancing Reliability to Boost the Throughput over Screen-Camera Links" (RDCode), MobiCom 2014. http://anranw.me/papers/rdcode.pdf
* LiKamWa, Ramirez, Holloway, "Styrofoam", VLCS 2014. https://doi.org/10.1145/2643164.2643169
* Wang, Zhou, Ren, Lei, Li, Wang, "RainBar", ICDCS 2015. DOI 10.1109/ICDCS.2015.61
* Du, Liando, Li, "SoftLight", INFOCOM 2016. DOI 10.1109/INFOCOM.2016.7524510
* Fujihashi, Koike-Akino, Orlik, Watanabe, IEEE Trans. Mobile Computing 2020 (MERL TR2020-048). https://merl.com/publications/TR2020-048
* Huang et al., iScience 29(7):116548, 2026. https://doi.org/10.1016/j.isci.2026.116548
* Ashok, Gruteser, Mandayam, Dana et al., CISS 2011 and PerCom 2014. https://www.winlab.rutgers.edu/~gruteser/papers/aashok_PerCom2014.pdf
* InFrame++ https://www.cs.purdue.edu/homes/chunyi/pubs/mobisys15-wang.pdf ; HiLight https://www.cs.columbia.edu/~xia/publication/mobisys15-hilight/mobisys15-hilight.pdf ; DeepLight https://arxiv.org/abs/2105.05092
* libcimbar https://github.com/sz3/libcimbar ; Decimen https://github.com/bashalarmistalt/decimen-optical-transfer ; AirQR https://github.com/Thunzyy/AirQR ; TXQR https://github.com/divan/txqr

### What the literature says limits the link

| Impairment | Finding | Source |
|---|---|---|
| Perspective | Dominant term in the capacity model | Ashok et al., PerCom 2014 [V] |
| Blur | In-focus point-spread variance 0.25 px^2 at 39 cm; blur sigma of about 1.05 px made one display pixel per camera pixel undecodable | PerCom 2014; Huang et al. 2026 [V] |
| Colour crosstalk | Camera RGB is "non-orthogonal and highly nonlinear"; equalising it gave 1.6–1.9x | MERL [V] |
| Mixed frames | A capture that spans two displayed frames is normally undecodable; classical schemes capture at twice the display rate or more | LightSync abstract [V]; PerCom 2014 |
| Rolling shutter | Blocks of one displayed frame land in different captures; each block needs its own ordering information | RDCode [V] |
| Backlight PWM | Adds bands; use full brightness or a PWM-free panel | Chen & Mow, https://arxiv.org/abs/1501.02528 [PV] |
| Chroma subsampling | Not quantified in the literature. Indirect evidence: AirQR's 4 colours beat 8 and 16; libcimbar dropped its 8-colour mode | [UNVERIFIED] |
| Vignetting, moiré | Identified, not quantified | [UNVERIFIED] |

## 3. The target hardware

### iPhone 17 Pro Max

| Property | Value | Tag |
|---|---|---|
| Main camera | 48 MP, 24 mm equivalent, f/1.78, sensor-shift stabilisation | [V] https://support.apple.com/en-us/125091 |
| Video modes | 4K at 24/25/30/60 fps; 4K at 100/120 fps on the main camera only; 1080p up to 240 fps | [V] same page |
| 4K120 delivered to a third-party `AVCaptureVideoDataOutput` | Reported working on iPhone 16 Pro by developers; no Apple statement for the 17 Pro Max | [UNVERIFIED] — the app enumerates formats at run time |
| Binning or crop at 4K120 | Unknown | [UNVERIFIED] — the app shows `isVideoBinned` and the field of view |
| Horizontal field of view | about 71.6 degrees derived from 24 mm equivalent; some formats report other values | derived / [UNVERIFIED] |
| Minimum focus distance | Not published; reports of 15–20 cm; read `minimumFocusDistance` | [UNVERIFIED] |
| Rolling-shutter readout | about 3 ms at 4K on the main camera (iPhone 17 Pro, measured at 25 fps) | [V] https://www.cined.com/lab-test-of-the-iphone-17-pro-rolling-shutter-dynamic-range-trials-and-exposure-challenges/ |
| Native pixel formats | 4:2:0 bi-planar, video or full range; BGRA needs a conversion and about 2.6x the memory | [V] Apple TN3121 |
| Manual control | Custom exposure and ISO, locked focus, locked white balance: single physical cameras only, not the virtual multi-camera devices | [V] Apple developer documentation |

Consequences for the design:

* Use `.builtInWideAngleCamera`. The virtual devices switch lenses when close
  and refuse manual exposure.
* Take the 4:2:0 buffer as it is. Colour resolution is half the luma
  resolution in each direction, which is why the default profiles use few
  levels per colour channel and why cells should span at least about four
  camera pixels.
* At 20 cm the phone may not focus. The practical range is 25–50 cm.

### Displays

A 60 Hz 1080p LCD shows 124 million pixels per second. LCD pixels take several
milliseconds to settle (panel dependent; [UNVERIFIED] for any particular
laptop), which is a large part of the 16.7 ms frame at 60 data frames per
second and a small part of the 33.3 ms frame at 30.

## 4. Capacity of Architecture A

The receiver, not the display, bounds the information per frame. A cell has to
cover roughly 3.5–4 camera pixels on a side to survive blur, the Bayer colour
filter and 4:2:0 chroma. A 3840 x 2160 capture that the display fills 90 %
across has about 1.8 camera pixels per display pixel, so:

| Cell | Camera pixels per cell | Cells per frame | 8 colours (3 bit) raw | After coding (about 85 %) at 30 / 60 frames per second |
|---|---:|---:|---:|---:|
| 4 px | 7.2 | about 108,000 | 0.32 Mbit | 8 / 16 Mbit/s |
| 3 px | 5.4 | about 200,000 | 0.60 Mbit | 15 / 30 Mbit/s |
| 2 px | 3.6 | about 440,000 | 1.33 Mbit | 34 / 67 Mbit/s |

These are **theoretical capacities of the frame layout**, assuming every tile
of every frame is decoded. They show that 25 Mbit/s needs either 3-pixel cells
at 60 data frames per second (a 120 fps 4K camera and a fast panel) or 2-pixel
cells at 30 (very good focus and alignment). Either is beyond anything
published. The exact figures for the implemented profiles are in
`benchmarks/results/capacity.csv`.

## 5. Architectures

### A. Standard display and iPhone camera — implemented

Uses only what the operator already has. Rate is bounded as above; measured
prior art is 0.1–3.4 Mbit/s; 25 Mbit/s is plausible on paper and unproven.

### B. High-density display and high-speed camera — not implemented

| Component | Example | Tag |
|---|---|---|
| Camera | Basler ace 2 a2A1920-160ucBAS: global shutter, 1920 x 1200, 164 fps, USB 3 | [V] https://docs.baslerweb.com/a2a1920-160ucbas |
| Camera | Teledyne FLIR Oryx ORX-10GS-51S5: 5 MP, 162 fps, 10 GigE, about USD 2,300 | [V] https://www.teledynevisionsolutions.com/products/oryx-10gige |
| Display | ASUS PG27AQDP: 1440p OLED, 480 Hz, sub-millisecond transitions | [PV] |
| Display | ASUS PG248QP: 1080p TN, 540 Hz, measured about 1.8 ms transitions (about one frame period) | [V] spec, [PV] measurement |

A global shutter removes tearing; an OLED removes the response-time limit. A
5 MP camera at 160 fps sees about 800 million pixels per second, against about
500 million for the phone at 4K60 — a modest gain per pixel, but every frame is
clean, so 120–160 data frames per second become usable. Plausible range:
50–200 Mbit/s. This is a laboratory setup: the camera needs a lens, a mount, a
host computer and strict alignment.

### C. Dedicated LED or laser and photodiode — not implemented

| Technology | Rate | Tag |
|---|---|---|
| IrDA VFIR | 16 Mbit/s | [PV] |
| Plastic-fibre Fast Ethernet transceiver (Toshiba TODX2701A) | 20–125 Mbit/s | [PV] |
| 100BASE-FX fibre | 100 Mbit/s | [PV] |
| Gigabit media converters used one-way ("data diode") | 1 Gbit/s | [V] https://github.com/Vrolijk/OSDD/blob/main/datadiode_hardware_setups.md |
| IEEE 802.11bb Li-Fi products | 250 Mbit/s – 1 Gbit/s | [V] https://spectrum.ieee.org/lifi-standards |
| Laboratory records (micro-LED, laser diode, WDM LEDs) | 3–15 Gbit/s | [PV] |

A single fast emitter and detector trade the camera's millions of slow
parallel channels for one channel that is a million times faster. This is the
only family in which 100 Mbit/s is routine. Every option needs hardware
attached to the transmitting computer.

### Comparison

| | A: display + iPhone | B: fast display + machine-vision camera | C: emitter + photodiode |
|---|---|---|---|
| Extra hardware on the sender | none | a new monitor | an emitter or network adapter |
| Extra hardware on the receiver | none | camera, lens, mount, host computer | a detector or network adapter |
| Best measured in the literature | 3.4 Mbit/s (self-reported) | 12 Mbit/s (PixNet, different goal) | above 1 Gbit/s (products) |
| Plausible ceiling | 15–60 Mbit/s | 50–200 Mbit/s | above 1 Gbit/s |
| Receives on an iPhone | yes | no | no (not without an accessory) |
| Status here | implemented, simulated, not hardware-tested | analysed | analysed |

### Minimum upgrades

**To reach 25 Mbit/s** (keeping Architecture A):

1. A camera mode that delivers 3840 x 2160 at 120 fps to the app, so that 60
   data frames per second are sampled twice each. Whether the 17 Pro Max does
   this for third-party apps is the first thing to check on the device.
2. A display whose pixels settle in well under 8 ms (an OLED, or a fast IPS
   panel). On a slow panel, stay at 30 data frames per second and use the
   2-pixel `fast` profile instead, which needs precise focus.
3. A rigid mount for the phone at 30–40 cm, square to the screen.

No purchase is strictly required if the laptop panel is fast enough; a stand
and, if not, an external OLED monitor are the realistic minimum.

**To reach 100 Mbit/s:**

* Cheapest reliable route: Architecture C. Two USB Ethernet adapters and a pair
  of fibre media converters with only the transmit fibre connected give
  100 Mbit/s to 1 Gbit/s one-way for well under USD 100. The receiver is then
  a computer, not an iPhone.
* Keeping a camera: Architecture B with a 240 Hz or faster OLED monitor and a
  global-shutter camera of at least 5 MP at 160 fps on a host computer. This
  needs new receiver software for the camera's SDK; the PhotonBridge core
  (protocol, codec, decoder) is reusable as it is.
* With an iPhone and a 60 Hz 1080p display: not achievable. Only the densest
  experimental profile (64 colours in 2-pixel cells at 60 data frames per
  second) reaches 100 Mbit/s even on paper (110 Mbit/s if every tile of every
  frame were decoded), and it does not decode under the simulated nominal
  channel, let alone a real one.

## 6. Algorithms: what was implemented, what was not, and why

| Topic | Decision | Reason |
|---|---|---|
| Binary, 4/8/16 grey levels, 8 and 64 colours | **Implemented**, selectable per profile behind one `OpticalCodec` trait | Lets the choice be made by measurement, not opinion |
| Square cells on a fixed module grid | **Implemented** | Simple to sample; the receiver needs only four finders to know the geometry |
| 2D OFDM (PixNet, MERL) | Rejected for this version | Needs linear light response and tolerates blur well, but phone image pipelines are non-linear (tone mapping, sharpening) and cannot be turned off; high peak-to-average ratio wastes the display's 8 bits |
| Hidden / imperceptible codes (InFrame, HiLight, ChromaCode) | Rejected | They trade three orders of magnitude of rate for invisibility, which is not a goal here |
| Shape symbols (libcimbar) | Rejected | Shapes need about 8 x 8 pixels per symbol for 4 bits; plain colour cells carry 3 bits in 3 x 3 |
| Per-frame finders + dense fiducial lattice + mesh | **Implemented** | Corrects lens distortion and panel curvature that a homography cannot |
| In-band pilots, per-frame calibration | **Implemented** | No assumption about exposure, white balance or panel colour survives contact with a real camera |
| Linear equaliser trained on pilots | **Implemented** (5-tap, one coefficient per channel) | Blur is the dominant impairment at small cells; removes most of it for almost no cost |
| Volterra / non-linear equaliser (MERL) | Not implemented | Would need more pilots and a per-device model; worth trying once real captures exist |
| Tile-level salvage of mixed frames | **Implemented** (independent tiles with their own header and CRC) | Follows RDCode's finding that blocks need their own ordering information |
| Blank frames between data frames (Styrofoam) | Rejected | Halves the rate; holding each frame for two refreshes achieves the same at the same cost and is already an option (`hold`) |
| Reed-Solomon inner code, hard decision | **Implemented** | Exact, fast, burst-tolerant with interleaving |
| Soft-decision LDPC or non-binary LDPC | Not implemented | The largest remaining coding gain (the literature suggests it needs soft information to pay off); a substantial piece of work that should be tuned on real captures |
| RaptorQ (RFC 6330) outer code | **Implemented** via the `raptorq` crate (Apache-2.0) | Near-zero reception overhead at every object size; decodes 33 MB in about 75 ms on the development machine |
| LT codes | Implemented as a **reference for comparison only** | Measured overhead is far higher for small objects (`benchmarks/results/fec.csv`) |
| Carousel (plain repetition) | Implemented as a **baseline only** | Measured to need several times more transmission under loss |
| Wirehair | Not used | Comparable to RaptorQ in function; RaptorQ has a specification (RFC 6330) and a maintained Rust implementation |
| zstd per chunk, only when it helps | **Implemented** | Source trees shrink 4–5x; compressed media is stored as is |
| Probabilistic shaping, precoding (MERL) | Rejected | Precoding needs feedback; shaping gains are small next to the unsolved basics |
| Machine-learned demodulator | Not implemented | Needs a large set of real captures, which does not exist yet |

### Small files

For objects of a few dozen symbols, the systematic part of the stream is the
whole story when nothing is lost: the receiver finishes as soon as it has seen
every source symbol once, with no decoding. When tiles are lost, RaptorQ still
needs only about `K` symbols of any kind, while a carousel must wait for the
specific missing ones to come round again and an LT code needs a large excess
at small `K`. The measured numbers are in section 4 of
`benchmarks/results/REPORT.md`. The implemented stream — source symbols first,
then repair symbols without end — is therefore used for every size.

## 7. Open questions that only hardware can answer

1. Does the 17 Pro Max deliver 4K at 120 fps to `AVCaptureVideoDataOutput`, and
   is that mode binned or cropped?
2. How long do the pixels of the actual laptop panel and monitor take to
   settle, and does the panel dim with PWM?
3. How much do the phone's sharpening, noise reduction and tone mapping (which
   cannot be disabled in this capture path) disturb 2- and 3-pixel cells?
4. What cell size survives hand-held use, as opposed to a stand?
5. Does the phone sustain 4K decoding thermally for minutes?

Until these are answered, every rate in this repository other than host CPU
timings is a simulation result.
