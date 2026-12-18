#!/bin/sh
# Install Pianobox for the current user.
# Files go under ~/.local (or $PREFIX if set). No root access is needed.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
PREFIX="${PREFIX:-$HOME/.local}"
APP_DIR="$PREFIX/lib/pianobox"
BIN_DIR="$PREFIX/bin"
DESKTOP_DIR="$PREFIX/share/applications"
ICON_DIR="$PREFIX/share/icons/hicolor/1024x1024/apps"

mkdir -p "$APP_DIR" "$BIN_DIR" "$DESKTOP_DIR" "$ICON_DIR"
rm -rf "$APP_DIR/lib"
install -m 755 "$HERE/pianobox" "$APP_DIR/pianobox"
install -m 755 "$HERE/pianobar" "$APP_DIR/pianobar"
cp -R "$HERE/lib" "$APP_DIR/lib"
install -m 644 "$HERE/icon.png" "$ICON_DIR/pianobox.png"

cat > "$BIN_DIR/pianobox" <<EOF
#!/bin/sh
exec "$APP_DIR/pianobox" --helper "$APP_DIR/pianobar" "\$@"
EOF
chmod 755 "$BIN_DIR/pianobox"

sed -e "s|@EXEC@|$BIN_DIR/pianobox|" \
    -e "s|@ICON@|$ICON_DIR/pianobox.png|" \
    "$HERE/pianobox.desktop" > "$DESKTOP_DIR/pianobox.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$DESKTOP_DIR" >/dev/null 2>&1 || true
fi

echo "Pianobox is installed."
echo "Run it with: $BIN_DIR/pianobox"
echo "It should also appear in your application menu."
