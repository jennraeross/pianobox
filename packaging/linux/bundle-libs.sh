#!/usr/bin/env bash
# Copy the helper and its ALSA library next to each other, and set an rpath,
# so the helper runs on systems without the ALSA runtime library installed.
# Usage: bundle-libs.sh <helper-binary> <dest dir>
# Result: <dest dir>/pianobar and <dest dir>/lib/libasound.so.2 (if needed)
set -euo pipefail

HELPER="$1"
DEST="$2"
LIBDIR="$DEST/lib"

mkdir -p "$LIBDIR"
cp "$HELPER" "$DEST/pianobar"
BIN="$DEST/pianobar"

ALSA="$(ldd "$BIN" 2>/dev/null | awk '/libasound\\.so/ {print $3; exit}')"
if [ -n "$ALSA" ] && [ -f "$ALSA" ]; then
    cp -L "$ALSA" "$LIBDIR/libasound.so.2"
    chmod u+w "$LIBDIR/libasound.so.2"
    patchelf --set-rpath '$ORIGIN/lib' "$BIN"
    echo "Bundled libasound.so.2 into $LIBDIR"
else
    echo "No libasound.so.2 dependency; the helper uses the system ALSA library"
fi
