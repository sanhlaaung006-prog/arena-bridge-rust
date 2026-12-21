#!/bin/bash
# bridge-common.sh — shared logic for Arena Bridge start scripts.
# Source this file; it defines:
#   bridge_local_ok            is the bridge answering on 127.0.0.1:8788?
#   tunnel_url_healthy URL     does URL actually serve /health right now?
#   current_tunnel_urls        candidate public URLs (saved + from tunnel log)
#   ensure_tunnel              verify-or-restart the tunnel, save verified URL
#   print_guide_block          the full copy-paste connection block
#
# Philosophy: never trust a pid or an old log line — trust a live probe.
set -u

PORT="${PORT:-${ARENA_BRIDGE_PORT:-8788}}"
CFG="${CFG:-${ARENA_BRIDGE_CONFIG:-$HOME/.arena-bridge-v2/config.json}}"
V2="${V2:-$(dirname "$CFG")}"
TLOG="${TLOG:-$V2/tunnel-rust.log}"

bridge_local_ok() {
    curl -s -m 3 "http://127.0.0.1:$PORT/health" 2>/dev/null | grep -q '"ok":true'
}

# A URL is healthy only if it answers /health through the public internet.
tunnel_url_healthy() {
    local url="${1:-}"
    [ -n "$url" ] || return 1
    curl -s -m 10 "$url/health" 2>/dev/null | grep -q '"ok":true'
}

# All known candidate URLs, newest first, unique.
current_tunnel_urls() {
    {
        grep -oE 'https://[a-z0-9-]+\.trycloudflare\.com' "$TLOG" 2>/dev/null | tail -n 3 | tac
        cat "$V2/public-url.txt" 2>/dev/null
    } | awk 'NF && !seen[$0]++' | grep -vE '^https://(api|www|status|developers)\.'
}

find_tunnel_pids() {
    python3 - "$PORT" <<'PYEOF'
import os, sys
port = sys.argv[1].encode()
for pid in sorted(os.listdir("/proc")):
    if not pid.isdigit():
        continue
    try:
        if open(f"/proc/{pid}/comm").read().strip() != "cloudflared":
            continue
        if port in open(f"/proc/{pid}/cmdline", "rb").read():
            print(pid)
    except Exception:
        pass
PYEOF
}

kill_tunnel_pids() {
    local p
    for p in $(find_tunnel_pids); do
        kill "$p" 2>/dev/null || true
    done
    sleep 1
}

# Verify the tunnel for real. Keep a healthy one (never break a working URL);
# restart a dead one and wait for the new URL to actually serve.
# Prints "VERIFIED <url>" or "RESTARTED <url>" or "DOWN".
ensure_tunnel() {
    local url="" p
    # 1) do we already have a tunnel that really works?
    while IFS= read -r url; do
        if tunnel_url_healthy "$url"; then
            echo "$url" > "$V2/public-url.txt"
            echo "VERIFIED $url"
            return 0
        fi
    done <<EOF
$(current_tunnel_urls)
EOF
    # 2) something is listening but nothing serves — stale tunnel: replace it
    if [ -n "$(find_tunnel_pids)" ]; then
        echo "heal: tunnel process alive but URL dead — restarting cloudflared" >&2
        kill_tunnel_pids
    else
        echo "heal: tunnel down — starting cloudflared" >&2
    fi
    if ! command -v cloudflared >/dev/null 2>&1; then
        echo "DOWN"
        return 1
    fi
    setsid nohup cloudflared tunnel --url "http://127.0.0.1:$PORT" > "$TLOG" 2>&1 &
    # 3) wait for the fresh URL to register and serve (up to 40s)
    local i fresh=""
    for i in $(seq 1 20); do
        sleep 2
        fresh="$(grep -oE 'https://[a-z0-9-]+\.trycloudflare\.com' "$TLOG" 2>/dev/null | tail -n 1)"
        if [ -n "$fresh" ] && tunnel_url_healthy "$fresh"; then
            echo "$fresh" > "$V2/public-url.txt"
            echo "RESTARTED $fresh"
            return 0
        fi
    done
    [ -n "$fresh" ] && echo "$fresh" > "$V2/public-url.txt"
    echo "DOWN"
    return 1
}

# The full copy-paste block. Always fresh: re-reads URL + tokens.
print_guide_block() {
    local token rotoken url ver health
    token="$(cat "$V2/token.txt" 2>/dev/null || true)"
    rotoken="$(cat "$V2/token_readonly.txt" 2>/dev/null || true)"
    url="$(cat "$V2/public-url.txt" 2>/dev/null || true)"
    if [ -n "$url" ] && ! tunnel_url_healthy "$url"; then
        echo "WARNING: saved URL is not answering right now — the block below may be stale." >&2
        echo "         Re-run: bash start-bridge.sh   (it heals the tunnel and prints a fresh block)" >&2
    fi
    health="$(curl -s -m 5 "http://127.0.0.1:$PORT/health" 2>/dev/null || true)"
    ver="$(printf '%s' "$health" | sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')"
    ver="${ver:-3.3.0-rust.1}"
    token="${token:-<token.txt not found — use the admin token from your config.json>}"
    [ -n "$url" ] || url="http://127.0.0.1:$PORT"

    cat <<EOF
================================================================
ARENA BRIDGE $ver — YOUR DEVICE IS READY
================================================================
>>> COPY EVERYTHING BETWEEN THE DASHED LINES TO YOUR AGENT >>>

----- BEGIN ARENA BRIDGE CONNECTION -----
Connect to my Arena Bridge running on my device:
  Bridge URL:      $url
  Admin token:     $token
EOF
    if [ -n "$rotoken" ]; then
        echo "  Read-only token: $rotoken"
    fi
    cat <<EOF
Local-only address (same device): http://127.0.0.1:$PORT
First actions for the agent: GET /prompt (manual), GET /tools (list),
then POST /call {"tool":"doctor","args":{}} to verify control.
----- END ARENA BRIDGE CONNECTION -----

Keep it safe: the admin token is a password for this device.
Paste it only into your own agent's chat.
EOF
}
