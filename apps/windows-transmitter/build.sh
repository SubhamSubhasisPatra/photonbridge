#!/usr/bin/env bash
# PhotonBridge transmitter: build helper for macOS / Linux development hosts.
# The product build is made on Windows with build.ps1.
#
#   ./build.sh                 release build for this machine
#   ./build.sh test            unit tests
#   ./build.sh selftest        build, then run --selftest and --gpu-selftest
#   ./build.sh check-windows   type-check the Windows target from this host
set -euo pipefail
cd "$(dirname "$0")"

BIN=target/release/photonbridge-transmitter

case "${1:-build}" in
  build)
    cargo build --release --locked
    echo "built $(pwd)/$BIN"
    ;;
  test)
    cargo test --locked
    ;;
  selftest)
    cargo build --release --locked
    "$BIN" --selftest "$BIN"
    "$BIN" --gpu-selftest
    ;;
  check-windows)
    # `cargo check` needs no linker, but zstd-sys' build script compiles C
    # code and that needs the MSVC C headers, which only exist on Windows.
    # For type-checking we tell the build script to "find" libzstd through
    # pkg-config instead and hand it a stub description. Nothing is linked
    # during `cargo check`, so no library has to exist. This verifies that
    # the Rust code compiles for Windows; it does NOT produce an .exe.
    command -v pkg-config >/dev/null || { echo "check-windows needs pkg-config on this host" >&2; exit 1; }
    TARGET="${2:-x86_64-pc-windows-msvc}"
    rustup target add "$TARGET"
    STUB="$(pwd)/target/check-windows-pkgconfig"
    mkdir -p "$STUB"
    cat > "$STUB/libzstd.pc" <<PC
prefix=$STUB
Name: libzstd
Description: stub for cargo check only (nothing is linked)
Version: 1.6.0
Libs: -L\${prefix} -lzstd
Cflags: -I\${prefix}
PC
    ZSTD_SYS_USE_PKG_CONFIG=1 PKG_CONFIG_ALLOW_CROSS=1 \
      PKG_CONFIG_PATH="$STUB" PKG_CONFIG_LIBDIR="$STUB" \
      cargo check --release --locked --target "$TARGET"
    ;;
  *)
    echo "usage: $0 [build|test|selftest|check-windows [target]]" >&2
    exit 2
    ;;
esac
