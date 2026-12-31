#!/usr/bin/env bash
# Builds and tests Pane on a Mac. $OUT gets pictures of the window, and $OUT/dist the program.
set -euo pipefail
cd "$(dirname "$0")/../.."
cargo build --manifest-path press/Cargo.toml --color never
lldb -b -o run -k bt -k quit -- press/target/debug/press --shot /tmp/x.png https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html || true
bash press/ci.sh
