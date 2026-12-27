#!/bin/sh
# Build the PhotonBridge iOS receiver (simulator + generic device, unsigned).
#
#   ./build.sh            build both
#   ./build.sh test       also run the unit tests on a booted/available simulator
#
# Signed device installs are done from Xcode with your own team; see README.md.
set -eu
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
XCFRAMEWORK="$ROOT/target/apple/PhotonCore.xcframework"
XCODEGEN="${XCODEGEN:-$(command -v xcodegen || echo /opt/homebrew/bin/xcodegen)}"
DERIVED="${PB_DERIVED_DATA:-$HERE/build/DerivedData}"

if [ ! -d "$XCFRAMEWORK" ]; then
    echo "==> PhotonCore.xcframework missing; building the Rust core"
    "$ROOT/scripts/build-apple.sh"
fi

cd "$HERE"
echo "==> xcodegen"
"$XCODEGEN" generate --spec project.yml

echo "==> iOS Simulator build"
xcodebuild -project PhotonBridge.xcodeproj -scheme PhotonBridge \
    -sdk iphonesimulator -destination 'generic/platform=iOS Simulator' \
    -derivedDataPath "$DERIVED" build CODE_SIGNING_ALLOWED=NO

echo "==> iOS device build (unsigned)"
xcodebuild -project PhotonBridge.xcodeproj -scheme PhotonBridge \
    -sdk iphoneos -destination 'generic/platform=iOS' \
    -derivedDataPath "$DERIVED" build CODE_SIGNING_ALLOWED=NO

if [ "${1:-}" = "test" ]; then
    echo "==> unit tests (simulator)"
    DEST="${PB_TEST_DESTINATION:-platform=iOS Simulator,name=iPhone 17}"
    xcodebuild -project PhotonBridge.xcodeproj -scheme PhotonBridge \
        -sdk iphonesimulator -destination "$DEST" \
        -derivedDataPath "$DERIVED" test CODE_SIGNING_ALLOWED=NO
fi

echo "simulator app: $DERIVED/Build/Products/Debug-iphonesimulator/PhotonBridge.app"
echo "device app:    $DERIVED/Build/Products/Debug-iphoneos/PhotonBridge.app (unsigned)"
