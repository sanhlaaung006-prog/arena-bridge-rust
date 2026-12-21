#!/bin/bash
# Arena Bridge — ONE command that does everything:
#
#   bash start-bridge.sh            start (if needed), verify/heal the tunnel,
#                                   print the copy-paste agent block
#   bash start-bridge.sh --guide    just print the block again
#   bash start-bridge.sh --force-heal   kill a stale tunnel and get a fresh URL
#
# Idempotent: safe to run any time. Never trusts pids or old logs — it PROBES
# the public URL before believing the tunnel works.
#
# Agent-assisted setup: if GUIDE_CALLBACK_URL is set, the connection block is
# also POSTed to that URL (so an already-connected agent can re-connect by
# itself after a tunnel change — no pasting needed).
set -u
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"

# shared logic lives in bridge-common.sh — next to this script, or in the repo
for candidate in "$SCRIPT_DIR/bridge-common.sh" "$HOME/.arena-bridge-rust/bridge-common.sh"; do
    [ -f "$candidate" ] && { . "$candidate"; break; }
done
if ! type ensure_tunnel >/dev/null 2>&1; then
    echo "ERROR: bridge-common.sh not found next to start-bridge.sh — re-run install-phone.sh" >&2
    exit 1
fi

MODE="start"
case "${1:-}" in
    --guide) MODE="guide" ;;
    --force-heal) MODE="heal" ;;
    "") ;;
    *) echo "usage: bash start-bridge.sh [--guide|--force-heal]" >&2; exit 2 ;;
esac

# ---- find the bridge binary ----
BIN=""
for candidate in \
    "$SCRIPT_DIR/target/release/arena-bridge-rust" \
    "$HOME/.arena-bridge-rust/target/release/arena-bridge-rust" \
    "$HOME/bridge-33/target/release/arena-bridge-rust"; do
    [ -x "$candidate" ] && { BIN="$candidate"; break; }
done
[ -n "$BIN" ] || BIN="$(command -v arena-bridge 2>/dev/null || true)"
if [ -z "$BIN" ]; then
    echo "Bridge binary not found — build it first: (cd repo && cargo build --release)" >&2
    [ "$MODE" = "guide" ] || exit 1
fi

if [ "$MODE" = "guide" ]; then
    print_guide_block
    exit 0
fi

# ---- 1) bridge process ----
if bridge_local_ok; then
    echo "Bridge: already running."
else
    setsid nohup "$BIN" --config "$CFG" > "$V2/rust-live.log" 2>&1 &
    for _ in 1 2 3 4 5; do
        sleep 1
        bridge_local_ok && break
    done
    if bridge_local_ok; then
        echo "Bridge: started."
    else
        echo "Bridge: FAILED to start — see $V2/rust-live.log" >&2
    fi
fi

# ---- 2) tunnel: verify for real; heal only if broken ----
if [ "$MODE" = "heal" ]; then
    echo "heal: forced tunnel restart requested" >&2
    kill_tunnel_pids
fi
TUNNEL_STATE="$(ensure_tunnel)"
case "$TUNNEL_STATE" in
    VERIFIED*)   echo "Tunnel: running and verified — ${TUNNEL_STATE#VERIFIED }" ;;
    RESTARTED*)  echo "Tunnel: was dead — restarted. New URL: ${TUNNEL_STATE#RESTARTED }" ;;
    *)           echo "Tunnel: no public URL (cloudflared missing or still connecting) — local-only mode." ;;
esac

# ---- 3) supervisor (optional) ----
SUP_DIR="$HOME/.arena-bridge-supervisor"
SUP_PID="$(cat "$SUP_DIR/supervisor.pid" 2>/dev/null || true)"
if [ -n "$SUP_PID" ] && [ -f "/proc/$SUP_PID/comm" ]; then
    echo "Supervisor: already running (pid $SUP_PID)."
elif [ -f "$SUP_DIR/supervisor.py" ]; then
    rm -f "$SUP_DIR/supervisor.pid"
    setsid nohup python3 "$SUP_DIR/supervisor.py" --loop 60 --apply >> "$SUP_DIR/supervisor-live.log" 2>&1 &
    echo "Supervisor: started."
fi

echo "Local health: $(curl -s -m 5 "http://127.0.0.1:$PORT/health" 2>/dev/null)"
echo

# ---- 4) the block: ALWAYS print it — this is the whole point ----
print_guide_block | tee "$V2/AGENT-GUIDE.txt" >/dev/null
print_guide_block

# ---- 5) optional: hand the block to an already-connected agent ----
if [ -n "${GUIDE_CALLBACK_URL:-}" ]; then
    curl -s -m 15 -X POST -H 'Content-Type: text/plain' \
        --data-binary @"$V2/AGENT-GUIDE.txt" "$GUIDE_CALLBACK_URL" >/dev/null 2>&1 \
        && echo "Guide block sent to agent callback." \
        || echo "Guide block callback failed (block printed above anyway)." >&2
fi
