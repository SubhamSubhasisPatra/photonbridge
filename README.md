<div align="center">

<h1>PhotonBridge</h1>

<h3><em>One-way file transfer over light.</em></h3>

<p>
  No network. No cable. No radio. No return path.<br/>
  A display or terminal emits coded optical frames; a camera decodes them<br/>
  on-device and rebuilds every file — verified bit-for-bit with SHA-256.
</p>

<p>
  <a href="docs/index.html"><strong>Documentation Portal</strong></a>
  &nbsp;&middot;&nbsp;
  <a href="docs/installation.md"><strong>Get Started</strong></a>
  &nbsp;&middot;&nbsp;
  <a href="apps/cli-ports/README.md"><strong>Polyglot CLIs</strong></a>
  &nbsp;&middot;&nbsp;
  <a href="docs/protocol-spec.md"><strong>Protocol Spec</strong></a>
  &nbsp;&middot;&nbsp;
  <a href="CONTRIBUTING.md"><strong>Contribute</strong></a>
</p>

<p>
  <a href="https://github.com/SubhamSubhasisPatra/photonbridge/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/SubhamSubhasisPatra/photonbridge/actions/workflows/ci.yml/badge.svg" /></a>
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-141413?style=flat-square" /></a>
  <img alt="Core: Rust 1.80+" src="https://img.shields.io/badge/core-Rust%201.80%2B-C15F3C?style=flat-square" />
  <img alt="CLI: Py · JS · Go · C++ · Java" src="https://img.shields.io/badge/CLI-Py%20%C2%B7%20JS%20%C2%B7%20Go%20%C2%B7%20C%2B%2B%20%C2%B7%20Java-141413?style=flat-square" />
  <img alt="FEC: RaptorQ RFC 6330" src="https://img.shields.io/badge/FEC-RaptorQ%20RFC%206330-C15F3C?style=flat-square" />
  <img alt="Integrity: SHA-256" src="https://img.shields.io/badge/integrity-SHA--256-5C5A52?style=flat-square" />
</p>

</div>

---

> **Honest status before you rely on anything.** PhotonBridge passes all unit tests and simulated display-to-camera end-to-end tests (88/88 simulated transfers verified), with CPU timings measured on Apple M4 Pro. **No real display-to-iPhone hardware transfer has been completed yet.** The best published real-world screen-to-phone transfer is ~3.4 Mbit/s ([`docs/research.md`](docs/research.md)). Every figure below is strictly labeled as **arithmetic**, **simulated**, **measured on host**, or **not measured**.

---

## Run the CLI in any language — just pass a path

Zero external dependencies. Every port in [`apps/cli-ports/`](apps/cli-ports/) accepts only a `<source-path>` and produces a **byte-identical** `PB` container (`SHA-256` manifest + `CRC-32` framed packets) rendered with crisp Unicode half blocks (`▀ ▄ █`).

| Language | Run directly | Notes |
|---|---|---|
| **Python** | `python3 apps/cli-ports/python/pbcli.py <source-path>` | Stdlib only (Python 3.9+) |
| **JavaScript** | `node apps/cli-ports/javascript/pbcli.mjs <source-path>` | Stdlib only (Node.js 18+) |
| **Go** | `(cd apps/cli-ports/go && go run . <source-path>)` | Stdlib only (Go 1.21+) |
| **C++17** | `(cd apps/cli-ports/cpp && make && ./pbcli <source-path>)` | Built-in SHA-256 & CRC-32 |
| **Java** | `java apps/cli-ports/java/PbCli.java <source-path>` | Single-file run (JDK 11+) |
| **Rust (full protocol)** | `(cd apps/cli-transmitter && cargo run --release -- send <source-path>)` | Full RaptorQ + RS + 320&times;180 |

Add `--dry-run` to inspect the manifest, `SHA-256`, `session_id`, packet count, and first `CRC-32` without drawing. All five portable ports match **bit-for-bit** on identical inputs.

---

## Architecture — one core, native shells

Everything that decides what appears on the wire lives once in Rust (`crates/`).

```text
  Mac / Windows / Terminal                                        iPhone
  files → archive → RaptorQ → frames   ~~~~~~~~~~~~~~>   camera → decode → SHA-256 → files
                                            light
```

| Layer | Directory | Role |
|---|---|---|
| **Protocol** | `crates/photon-protocol` | Wire constants, headers, dual descriptors, CRC-32, whitening |
| **Error correction** | `crates/photon-fec` | GF(256), Reed-Solomon, interleaver, RaptorQ (RFC 6330) |
| **Container** | `crates/photon-archive` | PBAR format, per-chunk zstd, SHA-256, safe extraction |
| **Optical codec** | `crates/photon-codec` | 320&times;180 layout, profiles, zero-alloc frame painter |
| **Receiver pipeline** | `crates/photon-decoder` | Finder lock, fiducial mesh, equaliser, demodulator, `RxSession` |
| **Transmitter session** | `crates/photon-renderer` | `TxSession` (files in, frames out) |
| **C ABI bridge** | `crates/photon-ffi` | Static XCFramework interface for Swift apps |
| **Channel simulator** | `crates/photon-benchmark` | Optics/timing simulator and `photon-bench` CLI |

### Applications

- **macOS Transmitter** (`apps/macos-transmitter`) — Swift, AppKit/SwiftUI, Metal
- **Windows Transmitter** (`apps/windows-transmitter`) — Rust, egui, wgpu (also smoke-tests on macOS/Linux)
- **Full Terminal Transmitter** (`apps/cli-transmitter`) — zero-dependency Rust `pbcli`
- **Polyglot CLI Ports** (`apps/cli-ports`) — Python, JavaScript, Go, C++17, Java
- **iOS Receiver** (`apps/ios-receiver`) — Swift, SwiftUI, zero-copy 4K AVFoundation NV12

---

## Performance at a glance

From [`benchmarks/results/REPORT.md`](benchmarks/results/REPORT.md) and [`docs/performance.md`](docs/performance.md).

| Metric | Value | Class |
|---|---|---|
| *sturdy* profile (default, 1080p, 10 fps) | 2,976 B/frame &middot; 238 kbit/s &middot; 1 MB in 34 s | **Arithmetic** |
| *safe* profile (1080p, 10 fps) | 1,296 B/frame &middot; 104 kbit/s &middot; 1 MB in 77 s | **Arithmetic** |
| *balanced* profile (3 px cells, 8 colours) | 15.2 Mbit/s @ 30 fps &middot; 30.4 Mbit/s @ 60 fps | **Arithmetic** |
| 100 MB random file, *balanced*, 30 data fps | 15.0 Mbit/s (52.6 s) | **Simulated** |
| 100 MB random file, *balanced*, 60 data fps @ 120 fps cam | 29.8 Mbit/s (26.3 s) | **Simulated** |
| 100 MB source tree (5.6&times; zstd), *balanced*, 30 fps | 77 Mbit/s original bytes | **Simulated** |
| Simulated transfers verified | 88 / 88 | **Simulated** |
| Encoder cost per 1080p frame | 1.3 ms | **Measured** (M4 Pro) |
| Decoder cost per 4K tracking frame | 2.0 ms | **Measured** (M4 Pro, synthetic) |
| Real display &rarr; real iPhone | — | **Not measured** |

---

## Profiles

| Profile | Cell size | Colours | Max transport (30 / 60 fps) | Recommended use |
|---|---|---:|---:|---|
| **`safe`** | 2 modules (12 px @ 1080p) | 2 | 0.31 / 0.62 Mbit/s | Fallback: small screen, soft focus |
| **`sturdy`** | 4/3 module (8 px @ 1080p) | 2 | 0.71 / 1.43 Mbit/s | **Default.** First hardware link |
| `prototype` | 4 px | 2 | 2.8 / 5.7 Mbit/s | Sharp image filling the frame |
| `robust` | 4 px | 8 | 8.4 / 16.7 Mbit/s | Handheld, soft focus, ~50 cm |
| `balanced` | 3 px | 8 | 15.2 / 30.4 Mbit/s | Simulation baseline |
| `fast` | 2 px | 8 | 33.6 / 67.3 Mbit/s | Tripod mount, exact focus |
| `dense` | 3 px | 64 | 27.4 / 54.7 Mbit/s | Experimental — very sharp optics |
| `extreme` | 2 px | 64 | 54.8 / 109.7 Mbit/s | Experimental — research only |

---

## Verify everything

```sh
# Core workspace unit + simulated-camera end-to-end tests
cargo test --workspace --release --locked

# Zero-dependency terminal transmitter (pbcli)
(cd apps/cli-transmitter && cargo test --release --locked)

# Polyglot CLI ports byte-identical parity check (Py · JS · Go · C++ · Java)
scripts/test-cli-ports.sh

# Full headless verification (core + pbcli + desktop self-test + CLI ports)
scripts/test-all.sh

# Build Apple XCFramework & apps (macOS)
scripts/build-apple.sh
(cd apps/macos-transmitter && ./build.sh)
(cd apps/ios-receiver && ./build.sh)
```

---

## Documentation

Open [`docs/index.html`](docs/index.html) in any browser for the full interactive documentation portal with search, language tabs, live throughput calculator, and sample outputs.

- [Documentation Hub](docs/README.md)
- [Installation & Use](docs/installation.md)
- [Architecture](docs/architecture.md)
- [Protocol Specification](docs/protocol-spec.md)
- [Performance](docs/performance.md)
- [Research & Prior Art](docs/research.md)
- [Troubleshooting](docs/troubleshooting.md)
- [Polyglot CLI Ports](apps/cli-ports/README.md)

## Contributing & License

- [Contributing Guide](CONTRIBUTING.md) &middot; [Code of Conduct](CODE_OF_CONDUCT.md) &middot; [Security Policy](SECURITY.md) &middot; [Changelog](CHANGELOG.md)
- **MIT License** — see [`LICENSE`](LICENSE) and [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md). RaptorQ is provided by the [`raptorq`](https://github.com/cberner/raptorq) crate (Apache-2.0).
