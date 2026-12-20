#!/usr/bin/env bash
# Arena Bridge — one-command foreground run from a fresh clone.
#
#   ./run.sh                  build if needed, create config if needed, run
#   ./run.sh --port 9999      extra args pass through to the bridge
#
# Config: ${ARENA_BRIDGE_CONFIG:-$HOME/.arena-bridge-v2/config.json}
# First start generates an admin token at <config dir>/token.txt (0600).
set -euo pipefail
cd "$(dirname "$0")"
BIN="./target/release/arena-bridge-rust"
if [ ! -x "$BIN" ] || [ src/main.rs -nt "$BIN" ] || [ Cargo.toml -nt "$BIN" ]; then
  echo "Building Arena Bridge (first build takes ~1 minute)..."
  cargo build --release
fi
CFG_DIR="${ARENA_BRIDGE_HOME:-$HOME/.arena-bridge-v2}"
CFG="${ARENA_BRIDGE_CONFIG:-$CFG_DIR/config.json}"
mkdir -p "$(dirname "$CFG")"
if [ ! -f "$CFG" ]; then
  cp config.example.json "$CFG"
  if command -v python3 >/dev/null 2>&1; then
    python3 - "$CFG" "$HOME" <<'PYEOF'
import json, sys
path, home = sys.argv[1], sys.argv[2]
cfg = json.load(open(path))
cfg["allowed_write_roots"] = [home]
with open(path, "w") as f:
    json.dump(cfg, f, indent=2)
PYEOF
  fi
  echo "Created config: $CFG"
  echo "First start will generate your admin token at: $(dirname "$CFG")/token.txt"
fi
echo "Arena Bridge running (Ctrl+C to stop)..."
exec "$BIN" --config "$CFG" "$@"
