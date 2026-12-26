#!/usr/bin/env bash
# Builds and installs pdfnotes for macOS.
#
#   scripts/install-macos.sh              # build + install to /Applications
#   scripts/install-macos.sh --run        # ... and launch it afterwards
#   TARGET_DIR=~/Applications scripts/install-macos.sh   # install elsewhere
#
# Requirements: macOS with the Xcode Command Line Tools (`xcode-select --install`)
# and Rust (https://rustup.rs — the script tells you if it is missing).
set -euo pipefail
cd "$(dirname "$0")/.."

RUN_AFTER=0
if [ "${1:-}" = "--run" ]; then
    RUN_AFTER=1
fi

# --- prerequisites ----------------------------------------------------------
if ! command -v git >/dev/null 2>&1; then
    echo "error: git is missing. Install the Xcode Command Line Tools:" >&2
    echo "       xcode-select --install" >&2
    exit 1
fi
if [ ! -d /Library/Developer/CommandLineTools ] && ! xcode-select -p >/dev/null 2>&1; then
    echo "error: the Xcode Command Line Tools are missing. Install them with:" >&2
    echo "       xcode-select --install" >&2
    exit 1
fi
if ! command -v cargo >/dev/null 2>&1; then
    echo "error: Rust (cargo) is missing. Install it from https://rustup.rs:" >&2
    echo "       curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh" >&2
    echo "       # then open a new terminal (or: source \"\$HOME/.cargo/env\")" >&2
    exit 1
fi

# --- build ------------------------------------------------------------------
# Only the desktop app (the release profile uses thin LTO + strip, ~1-2 min).
echo "==> building pdfnotes (release)…"
cargo build --release -p pdfnotes-desktop

BIN="$(pwd)/target/release/pdfnotes-desktop"
APP_NAME="pdfnotes"
DEST_DIR="${TARGET_DIR:-/Applications}"
APP="$DEST_DIR/$APP_NAME.app"

# --- bundle + install -------------------------------------------------------
# A tiny .app bundle (Info.plist) so it shows up in Spotlight / Launchpad / the
# Dock with a proper name, and ad-hoc sign it so macOS lets it run locally.
if [ ! -w "$DEST_DIR" ]; then
    echo "note: $DEST_DIR is not writable — installing to ~/Applications instead."
    DEST_DIR="$HOME/Applications"
    APP="$DEST_DIR/$APP_NAME.app"
fi
mkdir -p "$DEST_DIR"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/$APP_NAME"

cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>pdfnotes</string>
    <key>CFBundleDisplayName</key>
    <string>pdfnotes</string>
    <key>CFBundleIdentifier</key>
    <string>com.pdfnotes.desktop</string>
    <key>CFBundleVersion</key>
    <string>0.1.0</string>
    <key>CFBundleShortVersionString</key>
    <string>0.1.0</string>
    <key>CFBundleExecutable</key>
    <string>pdfnotes</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>LSMinimumSystemVersion</key>
    <string>12.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key>
            <string>PDF document</string>
            <key>CFBundleTypeRole</key>
            <string>Editor</string>
            <key>LSItemContentTypes</key>
            <array><string>com.adobe.pdf</string></array>
        </dict>
    </array>
</dict>
</plist>
PLIST

# Ad-hoc signature (the binary is built locally, so this is enough; no
# Developer ID needed). Ignored if codesign is unavailable.
codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true

echo "==> installed: $APP"
echo "    open it with:  open \"$APP\"  (or drag a PDF onto it)"
if [ "$RUN_AFTER" = "1" ]; then
    open "$APP"
fi
