#!/bin/bash
# Arena Bridge — print the copy-paste guide block for your agent.
#
#   bash show-guide.sh
#
# Reads the public URL, admin token and read-only token from the state
# dir (~/.arena-bridge-v2 by default), prints ONE block to copy-paste
# into your agent's chat, and saves the same block to
# ~/.arena-bridge-v2/AGENT-GUIDE.txt (mode 0600) for next time.
#
# The block contains your admin token — it is a password for this
# phone. Paste it only into your own agent's chat.
set -u
CFG="${ARENA_BRIDGE_CONFIG:-$HOME/.arena-bridge-v2/config.json}"
V2="$(dirname "$CFG")"
TOKEN="$(cat "$V2/token.txt" 2>/dev/null || true)"
ROTOKEN="$(cat "$V2/token_readonly.txt" 2>/dev/null || true)"
URL="$(cat "$V2/public-url.txt" 2>/dev/null || true)"
[ -n "$URL" ] || URL="http://127.0.0.1:8788"
HEALTH="$(curl -s -m 5 http://127.0.0.1:8788/health 2>/dev/null || true)"
VER="$(printf '%s' "$HEALTH" | sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')"
[ -n "$VER" ] || VER="3.3.0-rust.1"
[ -n "$TOKEN" ] || TOKEN="<token.txt not found — use the admin token you set in config.json>"

GUIDE_FILE="$V2/AGENT-GUIDE.txt"
{
cat <<EOF
================================================================
ARENA BRIDGE $VER — YOUR PHONE BRIDGE IS RUNNING
================================================================
What this is: Arena Bridge lets your AI agent work on THIS phone
(files, shell commands, git, media making, web fetching, skills,
phone hardware via ADB) through the private address below.
102 tools are ready. Full manual: GET /prompt on the bridge.

>>> COPY FROM HERE — paste the whole block to your agent >>>
----- BEGIN ARENA BRIDGE CONNECTION -----
Connect to my Arena Bridge running on my phone:
  Bridge URL:      $URL
  Admin token:     $TOKEN
EOF
if [ -n "$ROTOKEN" ]; then
  echo "  Read-only token: $ROTOKEN"
else
  echo "  Read-only token: (not created — create one with the"
  echo "    --make-readonly-token CLI if you want a safer key)"
fi
cat <<EOF
Local-only address (same phone): http://127.0.0.1:8788

In Python:
    import urllib.request, json
    URL = "$URL"
    TOK = "$TOKEN"
    def call(tool, args=None):
        data = json.dumps({"tool": tool, "args": args or {}}).encode()
        req = urllib.request.Request(URL + "/call", data=data,
            headers={"Authorization": "Bearer " + TOK,
                     "Content-Type": "application/json"}, method="POST")
        return json.load(urllib.request.urlopen(req, timeout=60))
    print(call("doctor"))   # 1) check everything works

Then, in order:
  1. Fetch GET /prompt — your full briefing for this bridge.
  2. Run doctor and config_get; show me a short plain-words summary.
  3. I will tell you my preferences in plain words (which folders
     you may write, which skills/connectors to enable, limits).
     Apply them with config_set on this phone and confirm each
     change back to me. Ask me first before enabling anything
     that posts publicly or runs sub-agent commands.
----- END ARENA BRIDGE CONNECTION -----
<<< COPY TO HERE <<<

Keep it safe: the admin token above is a password for this phone.
Paste the block only into your own agent's chat — never in public,
never in a group chat, never in a shared screenshot.

Settings live on this phone in Termux at: $CFG
Re-print this guide anytime:  bash ~/.arena-bridge-rust/show-guide.sh
================================================================
EOF
} > "$GUIDE_FILE" 2>/dev/null || GUIDE_FILE=""
if [ -n "$GUIDE_FILE" ]; then
  chmod 600 "$GUIDE_FILE" 2>/dev/null || true
  cat "$GUIDE_FILE"
  echo "(The same block was saved to $GUIDE_FILE — run show-guide.sh again anytime.)"
else
  echo "ERROR: could not write the guide file — is the bridge installed? (config dir: $V2)" >&2
  exit 1
fi
