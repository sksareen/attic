#!/bin/bash
# Build Attic.app (menu bar) into ~/Applications and launch it.
#   macos/build.sh            build + open
#   macos/build.sh --no-open  build only
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
APP_DIR="${ATTIC_APP_DIR:-$HOME/Applications}/Attic.app"

echo "Building the Attic menu bar app..."
cd "$SCRIPT_DIR"
swift build -c release --product AtticBar
BIN="$(swift build -c release --show-bin-path)/AtticBar"

pkill -x AtticBar 2>/dev/null || true
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"
cp "$SCRIPT_DIR/Info.plist" "$APP_DIR/Contents/"
cp "$BIN" "$APP_DIR/Contents/MacOS/AtticBar"
# Ad-hoc sign so "Open at login" accepts the bundle.
codesign --force --sign - "$APP_DIR" >/dev/null 2>&1 || true

echo "Built: $APP_DIR"
if [[ "${1:-}" != "--no-open" ]]; then
    open "$APP_DIR"
    echo "Look for the archive box in your menu bar."
fi
