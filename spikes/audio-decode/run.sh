#!/usr/bin/env bash
# Build the spike, make test samples, and decode each one with the Rust crates.
set -euo pipefail
cd "$(dirname "$0")"

cargo build --release
BIN=target/release/decode-compare

"$BIN" --make-samples samples

for f in samples/he-aac-*.aac samples/he-aac-*.m4a samples/aac-lc-*.aac samples/aac-lc-*.m4a samples/mp3-*.mp3; do
    "$BIN" "$f"
done
