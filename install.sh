#!/usr/bin/env bash
set -euo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
BIN_TARGET="$BIN_DIR/usbcd-linux"
DESKTOP_DIR="$DATA_DIR/applications"
DESKTOP_TARGET="$DESKTOP_DIR/usbcd-linux.desktop"
ICON_DIR="$DATA_DIR/icons/hicolor/256x256/apps"
ICON_TARGET="$ICON_DIR/usbcd-linux.png"
LOGO_SRC="$DIR/installer/USBCD-logo.png"

refresh_caches() {
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$DESKTOP_DIR" >/dev/null 2>&1 || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t "$DATA_DIR/icons/hicolor" >/dev/null 2>&1 || true
    fi
}

case "${1:-}" in
    -h|--help)
        cat <<'EOF'
Usage: ./install.sh [--uninstall]

Installs usbcd-linux (~/.local/bin/usbcd-linux), its application icon, and a
desktop menu entry (~/.local/share/applications/usbcd-linux.desktop) that
launches the GTK4 GUI + system tray.
EOF
        exit 0
        ;;
    --uninstall)
        rm -f "$BIN_TARGET" "$DESKTOP_TARGET" "$ICON_TARGET"
        refresh_caches
        echo "Removed:"
        echo "  $BIN_TARGET"
        echo "  $DESKTOP_TARGET"
        echo "  $ICON_TARGET"
        exit 0
        ;;
    "")
        ;;
    *)
        echo "Unknown option: $1 (run ./install.sh --help)" >&2
        exit 1
        ;;
esac

echo "Building USBCD Linux Host (release)..."
cargo build --release --manifest-path "$DIR/host-linux/Cargo.toml"

install -Dm755 "$DIR/host-linux/target/release/usbcd-linux" "$BIN_TARGET"

ICON_NAME="video-display"
if [[ -f "$LOGO_SRC" ]]; then
    install -Dm644 "$LOGO_SRC" "$ICON_TARGET"
    ICON_NAME="usbcd-linux"
fi

mkdir -p "$DESKTOP_DIR"
cat > "$DESKTOP_TARGET" <<EOF
[Desktop Entry]
Type=Application
Name=USBCD Linux
GenericName=Android USB-C Second Monitor
Comment=Turn an Android tablet into a low-latency 120 Hz second monitor over USB-C
Exec=$BIN_TARGET --gui
Icon=$ICON_NAME
Terminal=false
Categories=Utility;System;HardwareSettings;
Keywords=tablet;monitor;display;usb;android;stylus;
StartupWMClass=de.samuel.usbcd.linux
X-KDE-Wayland-Interfaces=zkde_screencast_unstable_v1
EOF

refresh_caches

echo
echo "Installed USBCD Linux:"
echo "  Binary:   $BIN_TARGET"
echo "  Launcher: $DESKTOP_TARGET"
if [[ "$ICON_NAME" == "usbcd-linux" ]]; then
    echo "  Icon:     $ICON_TARGET"
fi
if [[ ":$PATH:" != *":$BIN_DIR:"* ]]; then
    echo
    echo "Note: $BIN_DIR is not in your PATH. Add it to launch 'usbcd-linux' from terminal."
fi
echo "You can now launch 'USBCD Linux' from your Application Menu (or run '$BIN_TARGET --gui')."
