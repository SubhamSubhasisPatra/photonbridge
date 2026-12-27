# Security Policy

## Scope

PhotonBridge is designed for **one-way, operator-authorised** file transfer
between machines the operator owns (for example, moving files off an isolated
lab machine). It intentionally contains no networking code, no return path, and
no telemetry.

Security-sensitive areas include:

- **Archive extraction (`photon-archive`):** path traversal, symlink escape,
  zip-bomb / decompression amplification, and overwriting existing files.
- **Integrity verification (`photon-archive`, `photon-decoder`):** container
  digest, per-file SHA-256, CRC-32, and Reed-Solomon acceptance rules.
- **FFI boundary (`photon-ffi`):** pointer safety, buffer lengths, and panic
  containment across the C/Swift interface.
- **Decoder robustness (`photon-decoder`):** handling malformed or adversarial
  camera frames without panicking or out-of-bounds memory access.

## Supported Versions

PhotonBridge is currently pre-1.0 (`0.1.x`). Security fixes are applied to the
latest state of the default branch:

| Version | Supported |
| --- | --- |
| `0.1.x` / `main` | Yes |
| Older commits | No |

## Reporting a Vulnerability

Please **do not** open a public GitHub issue or pull request for security
vulnerabilities.

Instead, report privately via
[GitHub Security Advisories](https://github.com/SubhamSubhasisPatra/photonbridge/security/advisories/new).
Please include:

- A description of the vulnerability and its potential impact
- Steps to reproduce or a minimal proof of concept
- Affected crates, apps, or commit hash

## Response Timeline

- **Acknowledgement:** Within 3 business days
- **Initial triage:** Within 7 days
- **Coordinated disclosure:** We will work with you on a fix and credit you in
  the release notes / advisory if desired.
