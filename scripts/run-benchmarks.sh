#!/bin/sh
# Regenerate benchmarks/results (CSV, SVG charts, REPORT.md).
# Everything except the "speed" section is a simulation; see docs/performance.md.
#   scripts/run-benchmarks.sh            full suite (about an hour)
#   scripts/run-benchmarks.sh --quick    reduced suite (a few minutes)
#   scripts/run-benchmarks.sh speed      one section only
set -e
cd "$(dirname "$0")/.."
cargo build --release -p photon-benchmark
case "$1" in
  ""|--quick) exec target/release/photon-bench all --out benchmarks/results "$@" ;;
  *)          exec target/release/photon-bench "$@" --out benchmarks/results ;;
esac
