#!/usr/bin/env bash
# Download an audio stream URL and test the Rust decoders on it.
# usage: try-url.sh <url> [name]
# A partial download is fine for MP3 and ADTS. For MP4/M4A the file needs the
# header; the whole song is small, so the script waits for it to finish
# (up to 4 minutes).
set -euo pipefail
cd "$(dirname "$0")"

url="${1:?usage: try-url.sh <url> [name]}"
name="${2:-stream-$(date +%Y%m%d-%H%M%S)}"
mkdir -p samples

cargo build --release --quiet
out="samples/$name.bin"
echo "downloading $url"
echo "  -> $out"
curl -fsSL --max-time 240 -o "$out" "$url" || echo "curl stopped early (code $?); trying the part it saved"
target/release/decode-compare "$out" --save-wav "samples/$name.wav"
