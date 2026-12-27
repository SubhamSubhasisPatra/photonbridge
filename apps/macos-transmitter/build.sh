#!/bin/sh
# Build "PhotonBridge Transmitter.app" (Release, arm64, ad-hoc signed).
# Usage: apps/macos-transmitter/build.sh
# Output: apps/macos-transmitter/build/Build/Products/Release/PhotonBridge Transmitter.app
set -eu
cd "$(dirname "$0")"

XCFRAMEWORK=../../target/apple/PhotonCore.xcframework
if [ ! -d "$XCFRAMEWORK" ]; then
    echo "PhotonCore.xcframework is missing; building the Rust core first"
    ../../scripts/build-apple.sh
fi

XCODEGEN=$(command -v xcodegen || echo /opt/homebrew/bin/xcodegen)
if [ ! -x "$XCODEGEN" ]; then
    echo "error: xcodegen not found (brew install xcodegen)" >&2
    exit 1
fi
"$XCODEGEN" generate --spec project.yml

xcodebuild \
    -project PhotonBridgeTransmitter.xcodeproj \
    -scheme PhotonBridgeTransmitter \
    -configuration Release \
    -derivedDataPath build \
    -destination 'platform=macOS,arch=arm64' \
    build

APP="build/Build/Products/Release/PhotonBridge Transmitter.app"
if [ ! -x "$APP/Contents/MacOS/PhotonBridge Transmitter" ]; then
    echo "error: build reported success but $APP is missing" >&2
    exit 1
fi
echo "built $(pwd)/$APP"
