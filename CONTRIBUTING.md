# Contributing to PhotonBridge

Thank you for contributing to PhotonBridge! We welcome bug reports, real
hardware validation results, decoder improvements, documentation fixes, tests,
and platform contributions.

By participating in this project, you agree to abide by the
[Code of Conduct](CODE_OF_CONDUCT.md).

## Engineering Principles

1. **Honesty about numbers.** Every performance figure belongs to one of four
   classes — *arithmetic*, *simulated*, *measured on host*, or *measured on
   hardware*. Always label it accurately and never extrapolate simulated numbers
   as real-world hardware results.
2. **One core, thin shells.** Anything that affects what appears on the wire
   lives in the Rust workspace (`crates/`). Native transmitters and receivers
   must remain thin platform shells over `photon-renderer`, `photon-decoder`,
   and `photon-ffi`.
3. **Fail closed.** A transfer succeeds only when the container digest and every
   file's SHA-256 verify. Never weaken CRC-32, Reed-Solomon, path-containment,
   or digest checks to boost apparent speed.
4. **Tests before merge.** Every change must pass the automated test suites
   below, and bug fixes should include a regression test.

## Repository Map

| Directory | Purpose |
|---|---|
| `crates/photon-protocol` | Wire constants, headers, dual descriptors, CRC-32, whitening |
| `crates/photon-fec` | GF(256), Reed-Solomon inner code, interleaver, RaptorQ outer code |
| `crates/photon-archive` | PBAR container, per-chunk zstd, SHA-256, safe extraction |
| `crates/photon-codec` | 320×180 module layout, profiles, zero-alloc frame painter |
| `crates/photon-decoder` | Finder lock, fiducial mesh, equaliser, demodulator, `RxSession` |
| `crates/photon-renderer` | `TxSession` (files in, coded frames out) |
| `crates/photon-ffi` | C ABI + XCFramework bridge for Swift apps |
| `crates/photon-benchmark` | Synthetic camera simulator and `photon-bench` CLI |
| `apps/macos-transmitter` | macOS Swift/Metal transmitter |
| `apps/windows-transmitter` | Windows/cross-platform Rust `egui` + `wgpu` transmitter |
| `apps/cli-transmitter` | Zero-dependency Rust terminal transmitter (`pbcli`, full PB/1) |
| `apps/cli-ports` | Zero-dependency portable CLIs in Python, JS, Go, C++17, and Java |
| `apps/ios-receiver` | iOS Swift/AVFoundation 4K receiver |
| `tests/` | End-to-end simulated-camera tests, robustness suite, and CLI compat tests |
| `docs/` | Architecture, protocol spec, installation, performance, and troubleshooting |

## Great Ways to Contribute

- **Hardware validation reports** — Real display-to-camera measurements on any
  monitor + phone pairing are the highest-value contribution right now. Use the
  **Hardware validation report** issue template.
- **Decoder robustness** — Improving finder lock under glare, moiré, blur, or
  rolling shutter (backed by `stress_lab` and `tests/robustness.rs`).
- **Platform transmitters & receivers** — Testing `windows-transmitter` on real
  Windows 11 GPUs, packaging improvements, or Android/Linux camera receivers.
- **Polyglot CLI parity** — Keeping all five ports in `apps/cli-ports/`
  zero-dependency and bit-for-bit identical.
- **Documentation & tests** — Clarifying setup instructions, protocol diagrams,
  or edge-case unit tests.

## Development Setup

- **Core workspace, tests, benchmarks:** Rust 1.89+ via
  [rustup](https://rustup.rs) (`apps/cli-transmitter` builds on Rust 1.80+).
- **Windows transmitter:** Rust 1.95+ (MSVC toolchain / Visual Studio Build
  Tools on Windows 11; also compiles and smoke-tests on macOS/Linux).
- **macOS / iOS apps:** macOS 13+, Xcode 15+, and
  [XcodeGen](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`).
- **Polyglot CLI ports (optional):** Python 3.9+, Node.js 18+, Go 1.21+,
  C++17 compiler, JDK 11+.

## Running Checks

```sh
# 1. Core workspace unit + simulated-camera end-to-end + CLI compat tests
cargo test --workspace --release --locked

# 2. Formatting, lints, and strict docs
cargo fmt --all -- --check
cargo clippy --workspace --all-targets
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps

# 3. Terminal transmitter (pbcli)
(cd apps/cli-transmitter && cargo test --release --locked)

# 4. Polyglot CLI ports byte-identical parity check
scripts/test-cli-ports.sh

# 5. Full headless verification (core + pbcli + desktop self-test + CLI ports)
scripts/test-all.sh

# 6. Quick benchmark suite
scripts/run-benchmarks.sh --quick
```

For the Apple static library and native apps (macOS only):

```sh
rustup target add aarch64-apple-darwin aarch64-apple-ios aarch64-apple-ios-sim
scripts/build-apple.sh
(cd apps/macos-transmitter && ./build.sh)
(cd apps/ios-receiver && ./build.sh)
```

## Pull Request Workflow

1. **Fork** the repository on GitHub and clone your fork locally.
2. **Create a branch** from `main` with a descriptive name (e.g.
   `fix/finder-glare`, `docs/hardware-guide`, `feat/soft-decision`).
3. **Keep changes focused and minimal** — avoid mixing unrelated refactors with
   behavior changes.
4. **Follow repository formatting** (`.editorconfig` and `rustfmt.toml`).
5. **Add tests** for bug fixes or new protocol behavior. If you touch
   `apps/cli-ports/`, verify `scripts/test-cli-ports.sh` passes with zero drift.
6. **Update `docs/` and `CHANGELOG.md`** when changing wire format, profiles,
   CLI flags, or setup steps.
7. **Run the checks above** and confirm `git status` contains no local artifacts,
   credentials, or personal machine paths.
8. **Open a Pull Request** targeting `main` and fill out the PR template.

## Security Issues

Please do **not** report security vulnerabilities in public issues or PRs.
Follow the private reporting process in [SECURITY.md](SECURITY.md).

## License

By contributing to PhotonBridge, you agree that your contributions will be
licensed under the [MIT License](LICENSE). See
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) for third-party crate
attributions.
