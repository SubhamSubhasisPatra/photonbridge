# PhotonBridge Documentation

Everything you need to build, run, understand, and validate PhotonBridge.

## Getting Started

| Guide | What it covers |
|---|---|
| [Installation & Use](installation.md) | Requirements, building the core, Windows/macOS/CLI transmitters, iOS receiver, profiles, and running your first transfer |
| [Troubleshooting](troubleshooting.md) | First-light checklist, framing and focus, glare, rolling shutter, and diagnostics |

## Technical Reference

| Document | What it covers |
|---|---|
| [Architecture](architecture.md) | One-core/thin-shells design, transmit path, receive pipeline, finder acquisition, and design trade-offs |
| [Protocol Specification](protocol-spec.md) | Wire format, 320×180 module grid, descriptors, tile layout, Reed-Solomon, RaptorQ, and PBAR container |
| [Performance](performance.md) | Strict classification of arithmetic, simulated, host-measured, and hardware numbers |
| [Research](research.md) | Prior art, physical channel limits, published benchmarks, and upgrade paths |

## Apps & CLIs

| App | Platform | README |
|---|---|---|
| macOS Transmitter | macOS (Swift + Metal) | [`apps/macos-transmitter/README.md`](../apps/macos-transmitter/README.md) |
| Windows Transmitter | Windows / macOS / Linux (Rust + egui + wgpu) | [`apps/windows-transmitter/README.md`](../apps/windows-transmitter/README.md) |
| Terminal Transmitter (`pbcli`) | Any terminal (zero-dependency Rust, full PB/1) | [`apps/cli-transmitter/README.md`](../apps/cli-transmitter/README.md) |
| Polyglot CLI Ports | Python, JavaScript, Go, C++17, Java (zero-dependency) | [`apps/cli-ports/README.md`](../apps/cli-ports/README.md) |
| iOS Receiver | iOS (Swift + AVFoundation) | [`apps/ios-receiver/README.md`](../apps/ios-receiver/README.md) |

## Interactive Portal

- **Documentation Portal:** [`index.html`](index.html) — Self-contained interactive docs site covering quick start, polyglot CLI tabs, architecture, profiles, live throughput calculator, and benchmarks.

## Repository Standards

- [Contributing](../CONTRIBUTING.md)
- [Code of Conduct](../CODE_OF_CONDUCT.md)
- [Security Policy](../SECURITY.md)
- [Changelog](../CHANGELOG.md)
- [License (MIT)](../LICENSE)
- [Third-Party Licenses](../THIRD_PARTY_LICENSES.md)
