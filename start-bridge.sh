#!/bin/bash
# Arena Bridge v3 (Rust) — one-command start. Idempotent: safe to run anytime.
# Starts bridge + tunnel only if not already running, fixes tunnel.pid, prints public URL.
set -u
BIN="$HOME/.arena-bridge-rust/target/release/arena-bridge-rust"
CFG="$HOME/.arena-bridge-v2/config.json"
V2="$HOME/.arena-bridge-v2"
TLOG="$V2/tunnel-rust.log"

find_tunnel_pid() {
python3 - <<'PYEOF'
import os
found = ""
for pid in os.listdir("/proc"):
    if not pid.isdigit():
        continue
    try:
        if open("/proc/" + pid + "/comm").read().strip() != "cloudflared":
            continue
        if b"8788" in open("/proc/" + pid + "/cmdline", "rb").read():
            found = pid
    except Exception:
        pass
print(found)
PYEOF
}

if curl -s -m 3 http://127.0.0.1:8788/health 2>/dev/null | grep -q '"ok":true'; then
    echo "Bridge: already running."
else
    setsid nohup "$BIN" --config "$CFG" > "$HOME/.arena-bridge-rust/rust-live.log" 2>&1 &
    sleep 2
    echo "Bridge: started."
fi

TPID=$(find_tunnel_pid)
if [ -n "$TPID" ]; then
    echo "Tunnel: already running (pid $TPID)."
else
    setsid nohup cloudflared tunnel --url http://127.0.0.1:8788 > "$TLOG" 2>&1 &
    sleep 7
    TPID=$(find_tunnel_pid)
    echo "Tunnel: started (pid $TPID)."
fi
SUP_DIR="$HOME/.arena-bridge-supervisor"
SUP_PID="$(cat "$SUP_DIR/supervisor.pid" 2>/dev/null || true)"
if [ -n "$SUP_PID" ] && [ -f "/proc/$SUP_PID/comm" ]; then
    echo "Supervisor: already running (pid $SUP_PID)."
elif [ -f "$SUP_DIR/supervisor.py" ]; then
    rm -f "$SUP_DIR/supervisor.pid"
    setsid nohup python3 "$SUP_DIR/supervisor.py" --loop 60 --apply >> "$SUP_DIR/supervisor-live.log" 2>&1 &
    echo "Supervisor: started."
else
    echo "Supervisor: not installed (optional — see examples/supervisor/)."
fi
[ -n "$TPID" ] && echo "$TPID" > "$V2/tunnel.pid"

URL=$(grep -oE 'https://[a-z0-9-]+\.trycloudflare\.com' "$TLOG" 2>/dev/null | head -n 1)
echo "Local health: $(curl -s -m 5 http://127.0.0.1:8788/health)"
echo "Public URL:   $URL"
[ -n "$URL" ] && echo "$URL" > "$V2/public-url.txt"
