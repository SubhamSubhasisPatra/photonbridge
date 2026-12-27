# PhotonBridge Polyglot CLI Ports

Five clean, **zero-dependency**, directly runnable terminal transmitters that
implement the exact same portable packet format and Unicode half-block optical
frame layout — just point any of them at a file or directory path.

> **Relationship to `apps/cli-transmitter` (Rust `pbcli`):**
> `apps/cli-transmitter/` is the **full** wire-compatible PhotonBridge terminal
> transmitter (RaptorQ RFC 6330 fountain coding, Reed-Solomon parity, PBAR
> container, 320×180 finders/descriptors/pilots).
>
> The ports in this folder (`python`, `javascript`, `go`, `cpp`, `java`) are
> **zero-dependency portable CLI editions** that emit a shared, byte-identical
> `PB` container (`SHA-256` manifest + `CRC-32` framed packets) over a
> corner-finder-bordered ANSI half-block optical stream — runnable anywhere
> without installing packages or toolchains.

## Run in one command

| Language | File | Direct Run Command | Requirements |
|---|---|---|---|
| **Python** | [`python/pbcli.py`](python/pbcli.py) | `python3 apps/cli-ports/python/pbcli.py <source-path>` | Python 3.9+ |
| **JavaScript** | [`javascript/pbcli.mjs`](javascript/pbcli.mjs) | `node apps/cli-ports/javascript/pbcli.mjs <source-path>` | Node.js 18+ |
| **Go** | [`go/main.go`](go/main.go) | `(cd apps/cli-ports/go && go run . <source-path>)` | Go 1.21+ |
| **C++17** | [`cpp/pbcli.cpp`](cpp/pbcli.cpp) | `(cd apps/cli-ports/cpp && make && ./pbcli <source-path>)` | C++17 compiler |
| **Java** | [`java/PbCli.java`](java/PbCli.java) | `java apps/cli-ports/java/PbCli.java <source-path>` | JDK 11+ |
| **Rust (full)** | [`../cli-transmitter/`](../cli-transmitter/) | `(cd apps/cli-transmitter && cargo run --release -- send <source-path>)` | Rust 1.80+ |

## Shared options

```text
<source-path>          File or directory path to transmit (required)
--fps <float>          Frames per second (default: 10)
--cols <int>           Frame module columns (default: 64)
--rows <int>           Frame module rows (default: 32)
--payload-bytes <int>  Payload bytes per packet (default: 128)
--once                 Emit one pass over all packets and exit
--dry-run              Print manifest, SHA-256, packet count, and CRC-32 without drawing
```

## Shared wire format (byte-identical across all 5 ports)

```text
Container:
  [u32 BE manifest_len] [UTF-8 sorted JSON manifest] [raw file bytes...]

Packet:
  [magic "PB" (2B)] [version 1 (1B)] [flags 0 (1B)]
  [session_id u32 BE (4B)] [frame_idx u32 BE (4B)] [total_frames u32 BE (4B)]
  [payload_len u16 BE (2B)] [payload (N bytes)] [crc32 IEEE u32 BE (4B)]
```

Because every port produces the exact same sorted JSON manifest, `SHA-256`,
`session_id`, and `CRC-32`, you can run `--dry-run` across all five languages
and confirm they match character-for-character.
