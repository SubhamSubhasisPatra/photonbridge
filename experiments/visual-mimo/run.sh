#!/bin/sh
# Re-run this experiment. Results are SIMULATED (see README.md).
set -e
cd "$(dirname "$0")/../.."
cargo run --release -p photon-benchmark --bin photon-bench -- experiment --family visual-mimo --out experiments/visual-mimo/results "$@"
