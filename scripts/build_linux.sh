#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
cd "${ROOT_DIR}"

cargo build --release --no-default-features --features "gui,player-linux-mpris,player-vlc,player-jellyfin,player-listenbrainz"

mkdir -p "${ROOT_DIR}/dist"
BIN_ABS="${ROOT_DIR}/dist/ember-rpc"
ICON_ABS="${ROOT_DIR}/dist/ember-rpc.png"
cp "${ROOT_DIR}/target/release/ember-rpc" "${BIN_ABS}"
chmod +x "${BIN_ABS}"
if [ -f "${ROOT_DIR}/assets/icon.png" ]; then
    cp "${ROOT_DIR}/assets/icon.png" "${ICON_ABS}"
fi

DESKTOP_FILE="${ROOT_DIR}/dist/ember-rpc.desktop"
cat > "${DESKTOP_FILE}" << EOF
[Desktop Entry]
Type=Application
Name=Ember
Comment=Discord Phoenix Rich Presence for local music players
Exec="${BIN_ABS}"
Icon=${ICON_ABS}
Terminal=false
Categories=AudioVideo;Audio;Utility;
StartupNotify=true
EOF

chmod +x "${DESKTOP_FILE}"
echo "Built Linux binary: ${BIN_ABS}"
echo "Created zero-terminal launcher with custom icon: ${DESKTOP_FILE}"
echo "To add to your app menu: cp \"${DESKTOP_FILE}\" ~/.local/share/applications/"
