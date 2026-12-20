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
cp target/release/arena-bridge-rust "$DEST/arena-bridge"
chmod +x "$DEST/arena-bridge"
cat > "$DEST/start-rust-bridge" <<'EOF'
#!/usr/bin/env bash
# One-command start: bridge with the default config, foreground.
exec arena-bridge --config "${ARENA_BRIDGE_CONFIG:-$HOME/.arena-bridge-v2/config.json}" "$@"
EOF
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
