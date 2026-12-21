#!/bin/bash
# Arena Bridge — print the copy-paste guide block for your agent.
# Kept for compatibility: the block now lives in start-bridge.sh --guide.
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
if [ -f "$SCRIPT_DIR/start-bridge.sh" ]; then
    exec bash "$SCRIPT_DIR/start-bridge.sh" --guide
fi
echo "start-bridge.sh not found next to show-guide.sh — re-run install-phone.sh" >&2
exit 1
