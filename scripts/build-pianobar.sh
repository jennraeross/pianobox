#!/usr/bin/env bash
# Fetch, verify, patch and build the pinned pianobar helper.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=../third_party/pianobar/pin.env
source "$ROOT/third_party/pianobar/pin.env"

CACHE="$ROOT/.cache/pianobar"
SRC="$CACHE/src"
OUT="$ROOT/target/pianobar"
TARBALL="$CACHE/pianobar-$PIANOBAR_VERSION.tar.bz2"
PATCH_DIR="$ROOT/patches/pianobar"

mkdir -p "$CACHE" "$OUT"

sha256_check() {
    if command -v shasum >/dev/null 2>&1; then
        printf '%s  %s\n' "$PIANOBAR_SHA256" "$TARBALL" | shasum -a 256 -c -
    else
        printf '%s  %s\n' "$PIANOBAR_SHA256" "$TARBALL" | sha256sum -c -
    fi
}

if [ ! -f "$TARBALL" ]; then
    echo "Fetching pianobar $PIANOBAR_VERSION"
    curl -fsSL --retry 3 -o "$TARBALL" "$PIANOBAR_URL"
fi

if ! sha256_check >/dev/null 2>&1; then
    echo "Checksum mismatch; fetching a fresh copy"
    rm -f "$TARBALL"
    curl -fsSL --retry 3 -o "$TARBALL" "$PIANOBAR_URL"
fi
sha256_check

echo "Extracting pianobar $PIANOBAR_VERSION"
rm -rf "$SRC"
mkdir -p "$SRC"
tar -xjf "$TARBALL" -C "$SRC" --strip-components=1

if compgen -G "$PATCH_DIR/*.patch" >/dev/null; then
    for patch_file in "$PATCH_DIR"/*.patch; do
        echo "Applying $(basename "$patch_file")"
        patch -p1 --forward --batch -d "$SRC" < "$patch_file"
    done
fi

if [ "$(uname -s)" = "Darwin" ] && command -v brew >/dev/null 2>&1; then
    for formula in ffmpeg@5 libao; do
        prefix="$(brew --prefix "$formula" 2>/dev/null || true)"
        if [ -n "$prefix" ] && [ -d "$prefix/lib/pkgconfig" ]; then
            PKG_CONFIG_PATH="$prefix/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
        fi
    done
    export PKG_CONFIG_PATH
fi

if ! pkg-config --exists libavfilter libavcodec libavformat libavutil ao; then
    echo "Missing pianobar build dependencies." >&2
    echo "macOS: brew install ffmpeg@5 libao" >&2
    echo "Linux: install the pkg-config packages for FFmpeg 5, libao, libcurl, libgcrypt and json-c." >&2
    exit 1
fi

case "$(uname -s)" in
    Darwin) DEFAULT_CC="clang -std=c99" ;;
    *)      DEFAULT_CC="cc -std=c99" ;;
esac
CC="${CC:-$DEFAULT_CC}"
JOBS="${JOBS:-$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 2)}"

echo "Building pianobar with $CC"
make -C "$SRC" clean >/dev/null 2>&1 || true
make -C "$SRC" -j"$JOBS" CC="$CC" V="${V:-0}"

install -m 755 "$SRC/pianobar" "$OUT/pianobar"
{
    printf 'version=%s\n' "$PIANOBAR_VERSION"
    printf 'source_sha256=%s\n' "$PIANOBAR_SHA256"
    printf 'binary_sha256=%s\n' "$(shasum -a 256 "$OUT/pianobar" 2>/dev/null | awk '{print $1}' || sha256sum "$OUT/pianobar" | awk '{print $1}')"
} > "$OUT/BUILD_INFO"

echo "Built $OUT/pianobar"
