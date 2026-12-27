#!/usr/bin/env bash
set -euo pipefail

# Always resolve the project root so this script works whether run from ./ or ./scripts/
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
cd "${ROOT_DIR}"

cargo build --release --no-default-features --features "gui,player-apple-music,player-vlc,player-jellyfin,player-listenbrainz"

APP_NAME="Ember.app"
OUT_DIR="${ROOT_DIR}/dist/${APP_NAME}"
rm -rf "${OUT_DIR}"
mkdir -p "${OUT_DIR}/Contents/MacOS" "${OUT_DIR}/Contents/Resources"

cp "${ROOT_DIR}/target/release/ember-rpc" "${OUT_DIR}/Contents/MacOS/ember-rpc"
chmod +x "${OUT_DIR}/Contents/MacOS/ember-rpc"

# Build multi-resolution macOS AppIcon.icns from assets/icon.png using sips + iconutil
if [ -f "${ROOT_DIR}/assets/icon.png" ] && command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
    ICONSET_DIR="$(mktemp -d)/AppIcon.iconset"
    mkdir -p "${ICONSET_DIR}"
    for sz in 16 32 128 256 512; do
        sips -z "${sz}" "${sz}" "${ROOT_DIR}/assets/icon.png" --out "${ICONSET_DIR}/icon_${sz}x${sz}.png" >/dev/null
        sz2=$((sz * 2))
        sips -z "${sz2}" "${sz2}" "${ROOT_DIR}/assets/icon.png" --out "${ICONSET_DIR}/icon_${sz}x${sz}@2x.png" >/dev/null
    done
    iconutil -c icns "${ICONSET_DIR}" -o "${OUT_DIR}/Contents/Resources/AppIcon.icns"
    rm -rf "$(dirname "${ICONSET_DIR}")"
fi

printf 'APPL????' > "${OUT_DIR}/Contents/PkgInfo"

cat > "${OUT_DIR}/Contents/Info.plist" << 'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Ember</string>
    <key>CFBundleDisplayName</key>
    <string>Ember</string>
    <key>CFBundleIdentifier</key>
    <string>com.local.ember-rpc</string>
    <key>CFBundleVersion</key>
    <string>1.0.0</string>
    <key>CFBundleShortVersionString</key>
    <string>1.0.0</string>
    <key>CFBundleExecutable</key>
    <string>ember-rpc</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>LSMinimumSystemVersion</key>
    <string>11.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSSupportsAutomaticGraphicsSwitching</key>
    <true/>
    <key>NSAppleEventsUsageDescription</key>
    <string>Ember reads the currently playing track from Apple Music and VLC to display on Discord.</string>
</dict>
</plist>
PLIST

if command -v xattr >/dev/null 2>&1; then
    xattr -cr "${OUT_DIR}" || true
fi
if command -v codesign >/dev/null 2>&1; then
    codesign --force --deep --sign - "${OUT_DIR}"
fi
touch "${OUT_DIR}"

echo ""
echo "SUCCESS! Built zero-terminal macOS app bundle with custom icon at:"
echo "  ${OUT_DIR}"
open "${ROOT_DIR}/dist" || true
