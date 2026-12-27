#!/bin/sh
# Run every automated check that needs no display or camera.
set -e
cd "$(dirname "$0")/.."

echo "== core workspace: unit and end-to-end tests (simulated camera) =="
cargo test --workspace --release

echo "== terminal transmitter (pbcli): unit and capture tests =="
( cd apps/cli-transmitter && cargo test --release --locked )

echo "== desktop transmitter: build and frame self-test =="
( cd apps/windows-transmitter && cargo build --release )
tmp="$(mktemp -d)"
head -c 200000 /dev/urandom > "$tmp/sample.bin"
apps/windows-transmitter/target/release/photonbridge-transmitter --selftest "$tmp/sample.bin"
apps/windows-transmitter/target/release/photonbridge-transmitter --gpu-selftest
( cd apps/windows-transmitter && cargo test --release --locked )
rm -rf "$tmp"

if command -v python3 >/dev/null 2>&1 && command -v node >/dev/null 2>&1 \
   && command -v go >/dev/null 2>&1 && command -v java >/dev/null 2>&1; then
  echo "== polyglot CLI ports: cross-language parity =="
  scripts/test-cli-ports.sh
else
  echo "== polyglot CLI ports: skipped (requires python3, node, go, c++, java) =="
fi

echo "all checks passed"
