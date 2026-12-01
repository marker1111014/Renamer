#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -lt 3 ]; then
    echo "Usage: $0 <binary-path> <version> <output-dir>" >&2
    exit 1
fi

BIN_PATH="$1"
VERSION="$2"
OUT_DIR="$3"
ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"

if [ ! -f "$BIN_PATH" ]; then
    echo "Binary not found: $BIN_PATH" >&2
    exit 1
fi

STAGE_DIR="$(mktemp -d)"
chmod 0755 "$STAGE_DIR"
trap 'rm -rf "$STAGE_DIR"' EXIT

mkdir -p \
    "$STAGE_DIR/DEBIAN" \
    "$STAGE_DIR/usr/bin" \
    "$STAGE_DIR/usr/share/applications" \
    "$STAGE_DIR/usr/share/icons/hicolor/scalable/apps" \
    "$STAGE_DIR/usr/share/doc/renamer" \
    "$OUT_DIR"

install -m 0755 "$BIN_PATH" "$STAGE_DIR/usr/bin/renamer"
ln -s renamer "$STAGE_DIR/usr/bin/Renamer"
install -m 0644 "$ROOT_DIR/packaging/linux/renamer.desktop" "$STAGE_DIR/usr/share/applications/renamer.desktop"
install -m 0644 "$ROOT_DIR/crates/renamer-gui/ui/icons/app-logo.svg" "$STAGE_DIR/usr/share/icons/hicolor/scalable/apps/renamer.svg"
install -m 0644 "$ROOT_DIR/README.md" "$STAGE_DIR/usr/share/doc/renamer/README.md"

INSTALLED_SIZE="$(du -sk "$STAGE_DIR/usr" | cut -f1)"

cat > "$STAGE_DIR/DEBIAN/control" <<EOF
Package: renamer
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: amd64
Installed-Size: ${INSTALLED_SIZE}
Maintainer: marker1111014
Homepage: https://github.com/marker1111014/Renamer
Depends: libc6, libfontconfig1, libfreetype6, fonts-noto-cjk | fonts-wqy-microhei | fonts-wqy-zenhei
Recommends: xdg-desktop-portal
Description: Fast, modern batch file renamer built with Rust and Slint
 Lightweight desktop batch file renaming utility featuring live preview,
 classic and pipeline rule modes, drag-and-drop sorting, trash backup on
 overwrite, and single-step transaction undo.
EOF

chmod 0755 "$STAGE_DIR/DEBIAN"
chmod 0644 "$STAGE_DIR/DEBIAN/control"

DEB_OUT="$OUT_DIR/renamer_${VERSION}_amd64.deb"
dpkg-deb --root-owner-group --build "$STAGE_DIR" "$DEB_OUT"
echo "Built $DEB_OUT"
