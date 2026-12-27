# Third-Party Licenses & Notices

PhotonBridge itself is licensed under the [MIT License](LICENSE).

The Rust core workspace and desktop transmitter link against the following
direct third-party open-source crates (their transitive dependencies are pinned
in `Cargo.lock` and `apps/windows-transmitter/Cargo.lock`). The terminal
transmitter (`apps/cli-transmitter`) and polyglot CLI ports (`apps/cli-ports`)
have **zero** third-party dependencies.

## Core Workspace (`crates/`)

| Crate | License | Purpose |
| --- | --- | --- |
| [`raptorq`](https://github.com/cberner/raptorq) | Apache-2.0 | RFC 6330 RaptorQ fountain code |
| [`sha2`](https://github.com/RustCrypto/hashes) | MIT OR Apache-2.0 | SHA-256 container and file integrity digests |
| [`zstd`](https://github.com/gyscos/zstd-rs) (`zstd-safe`, `zstd-sys` / Facebook Zstandard) | MIT / BSD-3-Clause | Adaptive per-chunk archive compression |
| [`crc32fast`](https://github.com/srijs/rust-crc32fast) | MIT OR Apache-2.0 | Hardware-accelerated IEEE CRC-32 |
| [`rayon`](https://github.com/rayon-rs/rayon) | MIT OR Apache-2.0 | Data-parallel frame encoding and decoding |
| [`thiserror`](https://github.com/dtolnay/thiserror) | MIT OR Apache-2.0 | Structured error types |
| [`png`](https://github.com/image-rs/image-png) | MIT OR Apache-2.0 | PNG I/O in `photon-benchmark` |
| [`libc`](https://github.com/rust-lang/libc) | MIT OR Apache-2.0 | Platform bindings in `photon-benchmark` |

## Desktop Transmitter (`apps/windows-transmitter/`)

| Crate | License | Purpose |
| --- | --- | --- |
| [`eframe` / `egui`](https://github.com/emilk/egui) | MIT OR Apache-2.0 | Control window UI |
| [`wgpu`](https://github.com/gfx-rs/wgpu) | MIT OR Apache-2.0 | Hardware-accelerated frame presentation (DX12 / Vulkan / Metal) |
| [`winit`](https://github.com/rust-windowing/winit) | Apache-2.0 | Cross-platform window and display management |
| [`rfd`](https://github.com/PolyMeilex/rfd) | MIT | Native file/folder picker dialogs |
| [`pollster`](https://github.com/zesterer/pollster) | Apache-2.0 OR MIT | Minimal async executor for `wgpu` initialization |
| [`windows-sys`](https://github.com/microsoft/windows-rs) | MIT OR Apache-2.0 | Win32 display/power management bindings (Windows target only) |

## Standards & References

- RaptorQ Forward Error Correction: IETF RFC 6330.
- Contributor Covenant Code of Conduct: version 2.1 (CC BY 4.0).
