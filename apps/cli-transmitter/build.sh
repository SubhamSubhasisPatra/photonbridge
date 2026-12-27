#!/bin/sh
# Build the release binary and check it. Needs only a Rust toolchain.
set -eu
cd "$(dirname "$0")"
cargo build --release -p pbcli
./target/release/pbcli selftest
echo
echo "Built: $(pwd)/target/release/pbcli"
echo "Try:   ./target/release/pbcli send <file>"
# A Windows .exe cannot be linked from macOS/Linux with a plain Rust
# installation (no Windows linker libraries); run build.ps1 on Windows.
# The Windows code can still be type-checked from here:
#   cargo check --target x86_64-pc-windows-msvc -p pb-term -p pbcli
