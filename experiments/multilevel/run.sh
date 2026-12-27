#!/bin/sh
# Re-run this experiment. Results are SIMULATED (see README.md).
set -e
cd "$(dirname "$0")/../.."
cargo run --release -p photon-benchmark --bin photon-bench -- experiment --family multilevel --out experiments/multilevel/results "$@"
