# Changelog

All notable changes to PhotonBridge are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0] - 2026-12-27

### Added
- **Rust core workspace (`crates/`):** `photon-protocol`, `photon-fec`
  (Reed-Solomon + RaptorQ RFC 6330), `photon-archive` (PBAR container with
  per-chunk Zstandard and SHA-256 verification), `photon-codec`,
  `photon-decoder`, `photon-renderer`, `photon-ffi` (C ABI / Apple
  XCFramework), and `photon-benchmark`.
- **Native applications:**
  - `apps/macos-transmitter` — Swift / AppKit / Metal transmitter
  - `apps/windows-transmitter` — Rust / egui / wgpu cross-platform transmitter
  - `apps/ios-receiver` — Swift / SwiftUI / AVFoundation 4K NV12 receiver with
    diagnostic capture (`DiagnosticCapture.swift`)
- **Zero-dependency terminal transmitters:**
  - `apps/cli-transmitter` (`pbcli`) — Rust standard-library-only PB/1 terminal
    transmitter with reference compatibility tests (`tests/cli-compat/`)
  - `apps/cli-ports` — zero-dependency portable CLIs in Python, JavaScript, Go,
    C++17, and Java with cross-language byte-identical parity verification
    (`scripts/test-cli-ports.sh`)
- **Large-cell monochrome profiles:** `safe` and `sturdy` profiles defined in
  modules for reliable first-light framing across displays.
- **Verification & diagnostics:** End-to-end simulated-camera integration tests
  (`tests/end_to_end.rs`, `tests/robustness.rs`), channel experiments
  (`experiments/`), and replay/stress tooling (`pbcap_replay`, `screen_decode`,
  `stress_lab`).
- **Documentation & open-source standards:** Interactive documentation portal
  (`docs/index.html`), full guides (`docs/`), `CONTRIBUTING.md`,
  `CODE_OF_CONDUCT.md`, `SECURITY.md`, `THIRD_PARTY_LICENSES.md`, issue/PR
  templates, Dependabot config, and GitHub Actions CI.
