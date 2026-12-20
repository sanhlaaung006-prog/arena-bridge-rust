#!/usr/bin/env bash
# Build Arena Bridge and install two commands on PATH:
#   arena-bridge       the bridge binary itself
#   start-rust-bridge  one-command start with the default config
#                      (same name as the long-running phone setup)
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release
case "${PREFIX:-}" in
  *com.termux*) DEST="$PREFIX/bin" ;;
  *) DEST="${ARENA_BRIDGE_INSTALL_DIR:-$HOME/.local/bin}" ;;
esac
mkdir -p "$DEST"
# Stage + rename (never cp over a running binary — "Text file busy").
cp target/release/arena-bridge-rust "$DEST/.arena-bridge.new"
mv -f "$DEST/.arena-bridge.new" "$DEST/arena-bridge"
chmod +x "$DEST/arena-bridge"
cp start-rust-bridge.sh "$DEST/start-rust-bridge"
chmod +x "$DEST/start-rust-bridge"
echo "Installed:"
echo "  $DEST/arena-bridge"
echo "  $DEST/start-rust-bridge"
case ":$PATH:" in
  *":$DEST:"*) ;;
  *) echo "NOTE: add $DEST to your PATH first, e.g.:"; echo "  export PATH=\"$DEST:\$PATH\"" ;;
esac
echo "Run it with:  start-rust-bridge"
echo "Remote tunnel (optional):  cloudflared tunnel --url http://127.0.0.1:8788"
