#!/usr/bin/env bash
# Builds and tests Pane on Linux (Ubuntu). $OUT gets pictures of the window, and $OUT/dist the program.
set -euo pipefail
cd "$(dirname "$0")/../.."
cargo test --manifest-path press/Cargo.toml
