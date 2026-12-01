#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -lt 2 ]; then
    echo "Usage: $0 <binary-path> <output-dir>" >&2
    exit 1
fi

BIN_PATH="$1"
OUT_DIR="$2"
ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"

if [ ! -f "$BIN_PATH" ]; then
    echo "Binary not found: $BIN_PATH" >&2
    exit 1
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

PKG_DIR="$TMP_DIR/renamer-linux-x86_64"
mkdir -p "$PKG_DIR" "$OUT_DIR"

install -m 0755 "$BIN_PATH" "$PKG_DIR/renamer"
install -m 0644 "$ROOT_DIR/packaging/linux/renamer.desktop" "$PKG_DIR/renamer.desktop"
install -m 0644 "$ROOT_DIR/crates/renamer-gui/ui/icons/app-logo.svg" "$PKG_DIR/renamer.svg"
install -m 0644 "$ROOT_DIR/README.md" "$PKG_DIR/README.md"

TAR_OUT="$OUT_DIR/renamer-linux-x86_64.tar.gz"
tar -C "$TMP_DIR" -czf "$TAR_OUT" "renamer-linux-x86_64"
echo "Built $TAR_OUT"
