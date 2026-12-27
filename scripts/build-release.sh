#!/bin/sh
# Build everything that can be built on this machine into dist/.
set -e
cd "$(dirname "$0")/.."
root="$(pwd)"
mkdir -p dist
echo "== core (release) =="
cargo build --release --workspace
cp target/release/photon-bench dist/
echo "== desktop transmitter (native) =="
( cd apps/windows-transmitter && cargo build --release )
cp apps/windows-transmitter/target/release/photonbridge-transmitter dist/ 2>/dev/null || true
if [ "$(uname)" = "Darwin" ]; then
  echo "== Apple static library =="
  scripts/build-apple.sh
  echo "== macOS transmitter =="
  ( cd apps/macos-transmitter && ./build.sh )
  echo "== iOS receiver (unsigned; sign with your own team in Xcode to install) =="
  ( cd apps/ios-receiver && ./build.sh )
  find apps/macos-transmitter/build -maxdepth 4 -name "*.app" -path "*Release*" -exec cp -R {} "$root/dist/" \; 2>/dev/null || true
fi
echo "artifacts:"
ls -1 dist
