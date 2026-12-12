#!/usr/bin/env bash
set -e

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN="$DIR/host-linux/target/release/usbcd-linux"

echo "Building USBCD Linux Host (GUI)..."
cd "$DIR/host-linux"
cargo build --release
cd "$DIR"

echo "Starting USBCD Linux GUI..."
exec "$BIN" --gui "$@"
