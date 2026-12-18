#!/usr/bin/env bash
# Copy the helper and its non-system shared libraries next to each other, and
# set an rpath, so the helper runs on systems without libao or FFmpeg installed.
# Usage: bundle-libs.sh <helper-binary> <dest dir>
# Result: <dest dir>/pianobar and <dest dir>/lib/*.so*
set -euo pipefail

HELPER="$1"
DEST="$2"
LIBDIR="$DEST/lib"

mkdir -p "$LIBDIR"
cp "$HELPER" "$DEST/pianobar"
BIN="$DEST/pianobar"

skip() {
    case "$(basename "$1")" in
        libc.so*|libm.so*|libdl.so*|libpthread.so*|librt.so*|ld-linux*|libresolv.so*|libnsl.so*|libutil.so*|libgcc_s.so*|libstdc++.so*)
            return 0
            ;;
    esac
    return 1
}

declare -A seen=()
queue=()

add_lib() {
    local path="$1"
    local base
    base="$(basename "$path")"
    [ -n "${seen[$base]:-}" ] && return
    seen[$base]=1
    cp -L "$path" "$LIBDIR/$base"
    queue+=("$LIBDIR/$base")
}

collect() {
    local target="$1"
    local dep
    while IFS= read -r dep; do
        [ -f "$dep" ] || continue
        if skip "$dep"; then
            continue
        fi
        add_lib "$dep"
    done < <(ldd "$target" 2>/dev/null | awk '/=> \//{print $3} /^[[:space:]]*\//{print $1}')
}

collect "$BIN"

i=0
while [ "$i" -lt "${#queue[@]}" ]; do
    collect "${queue[$i]}"
    i=$((i + 1))
done

patchelf --set-rpath '$ORIGIN/lib' "$BIN"
for lib in "$LIBDIR"/*; do
    patchelf --set-rpath '$ORIGIN' "$lib"
done

echo "Bundled ${#seen[@]} libraries into $LIBDIR"
