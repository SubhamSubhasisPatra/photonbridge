#!/bin/sh
# Build the Rust core as PhotonCore.xcframework (macOS + iOS device + iOS simulator).
# Usage: scripts/build-apple.sh            (release)
# Output: target/apple/PhotonCore.xcframework
set -eu
cd "$(dirname "$0")/.."
OUT=target/apple
TARGETS="aarch64-apple-darwin aarch64-apple-ios aarch64-apple-ios-sim"
for t in $TARGETS; do
    rustup target list --installed | grep -qx "$t" || rustup target add "$t"
done
# Deployment targets must match the app projects (apps/*/project.yml).
export MACOSX_DEPLOYMENT_TARGET=13.0
export IPHONEOS_DEPLOYMENT_TARGET=17.0
for t in $TARGETS; do
    cargo build --release -p photon-ffi --target "$t"
done
rm -rf "$OUT/PhotonCore.xcframework" "$OUT/headers"
mkdir -p "$OUT/headers"
cp crates/photon-ffi/include/photon.h crates/photon-ffi/include/module.modulemap "$OUT/headers/"
xcodebuild -create-xcframework \
    -library target/aarch64-apple-darwin/release/libphoton_ffi.a -headers "$OUT/headers" \
    -library target/aarch64-apple-ios/release/libphoton_ffi.a -headers "$OUT/headers" \
    -library target/aarch64-apple-ios-sim/release/libphoton_ffi.a -headers "$OUT/headers" \
    -output "$OUT/PhotonCore.xcframework"
echo "built $OUT/PhotonCore.xcframework"
