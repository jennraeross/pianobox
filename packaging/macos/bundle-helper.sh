#!/usr/bin/env bash
# Copy the helper and its non-system libraries into an app bundle, and rewrite
# library paths so the app runs without Homebrew installed.
# Usage: bundle-helper.sh <helper-binary> <Contents/MacOS dir>
set -euo pipefail

HELPER="$1"
DEST="$2"
LIBDIR="$DEST/lib"

rm -rf "$LIBDIR"
mkdir -p "$LIBDIR"
cp "$HELPER" "$DEST/pianobar"
BIN="$DEST/pianobar"

is_system() {
    case "$1" in
        /usr/lib/*|/System/*) return 0 ;;
        *) return 1 ;;
    esac
}

rpaths_of() {
    otool -l "$1" | awk '
        /cmd LC_RPATH/ { in_rpath = 1; next }
        in_rpath && /path / {
            sub(/^ *path /, "")
            sub(/ \(offset.*$/, "")
            print
            in_rpath = 0
        }
    '
}

# Find the real file for a library reference.
resolve() {
    local source_real="$1"
    local ref="$2"
    local name candidate rp
    case "$ref" in
        /*)
            name="$(basename "$ref")"
            candidate="$(cd "$(dirname "$ref")" 2>/dev/null && pwd -P)/$name"
            if [ -f "$candidate" ]; then
                printf '%s\n' "$candidate"
                return 0
            fi
            ;;
        @rpath/*)
            name="${ref#@rpath/}"
            while IFS= read -r rp; do
                candidate="$rp/$name"
                if [ -f "$candidate" ]; then
                    printf '%s\n' "$(cd "$(dirname "$candidate")" && pwd -P)/$name"
                    return 0
                fi
            done < <(rpaths_of "$source_real" | sort -u)
            for rp in "$(dirname "$source_real")" /opt/homebrew/lib /usr/local/lib; do
                candidate="$rp/$name"
                if [ -f "$candidate" ]; then
                    printf '%s\n' "$(cd "$(dirname "$candidate")" && pwd -P)/$name"
                    return 0
                fi
            done
            ;;
        @loader_path/*)
            name="${ref#@loader_path/}"
            candidate="$(dirname "$source_real")/$name"
            if [ -f "$candidate" ]; then
                printf '%s\n' "$(cd "$(dirname "$candidate")" && pwd -P)/$(basename "$candidate")"
                return 0
            fi
            ;;
    esac
    return 1
}

queue_paths=("$BIN")
queue_real=("$HELPER")

process() {
    local target="$1"
    local target_real="$2"
    local ref
    while IFS= read -r ref; do
        [ -n "$ref" ] || continue
        case "$ref" in
            @executable_path/*) continue ;;
        esac
        if is_system "$ref"; then
            continue
        fi
        local real base bundled
        if ! real="$(resolve "$target_real" "$ref")"; then
            echo "warning: could not find library $ref (needed by $target)" >&2
            continue
        fi
        base="$(basename "$real")"
        bundled="$LIBDIR/$base"
        if [ ! -f "$bundled" ]; then
            cp "$real" "$bundled"
            chmod u+w "$bundled"
            install_name_tool -id "@executable_path/lib/$base" "$bundled" 2>/dev/null
            queue_paths+=("$bundled")
            queue_real+=("$real")
        fi
        install_name_tool -change "$ref" "@executable_path/lib/$base" "$target" 2>/dev/null
    done < <(otool -L "$target" | tail -n +2 | awk '{print $1}')
}

i=0
while [ "$i" -lt "${#queue_paths[@]}" ]; do
    process "${queue_paths[$i]}" "${queue_real[$i]}"
    i=$((i + 1))
done

for f in "$BIN" "$LIBDIR"/*; do
    codesign --force --sign - "$f" >/dev/null 2>&1 || true
done

echo "Bundled $(find "$LIBDIR" -type f | wc -l | tr -d ' ') libraries into $LIBDIR"
