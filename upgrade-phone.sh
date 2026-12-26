#!/bin/bash
# Arena Bridge — upgrade THIS device (Android/Termux) to v3.3.0-rust.1
#
# Recommended on the phone (the install dir may be a synced copy, not a
# git checkout — a fresh clone anywhere works):
#   git clone https://github.com/sanhlaaung006-prog/arena-bridge-rust.git ~/bridge-32
#   cd ~/bridge-32 && bash upgrade-phone.sh
#
# What it does:
#   1. builds v3.3.0 in this checkout (retries without LTO on low-memory phones)
#   2. backs up the currently installed binary
#      (~/.arena-bridge-rust/target/release/arena-bridge-rust.bak-<timestamp>)
#   3. self-tests the new binary on spare port 8799 (version check)
#   4. installs the new binary + fresh start-bridge.sh into
#      ~/.arena-bridge-rust (config and tokens in ~/.arena-bridge-v2 are
#      untouched), restarts bridge + tunnel
#   5. verifies /health version + tool count (102+), else ROLLS BACK
#   6. installs the example skills (existing ones are kept) and prints
#      the new public URL (tunnel restarts change the URL)
#
# The admin token is read from ~/.arena-bridge-v2/token.txt on-device
# only and is never printed or sent anywhere.
set -u
cd "$(cd "$(dirname "$0")" && pwd)" || exit 1

EXPECTED="3.3.0-rust.1"
CFG="${ARENA_BRIDGE_CONFIG:-$HOME/.arena-bridge-v2/config.json}"
V2="$(dirname "$CFG")"
INSTALL_DIR="${BRIDGE_INSTALL_DIR:-$HOME/.arena-bridge-rust}"
BIN="target/release/arena-bridge-rust"
CANON="$INSTALL_DIR/target/release/arena-bridge-rust"
export PATH="$HOME/.cargo/bin:$PATH"

step() { echo; echo "==> $*"; }
fail() { echo "ERROR: $*" >&2; exit 1; }

command -v cargo >/dev/null 2>&1 || fail "cargo not found — run: pkg install rust"
command -v python3 >/dev/null 2>&1 || fail "python3 not found — run: pkg install python"
[ -f "$CFG" ] || fail "config not found: $CFG"
[ -f "$V2/token.txt" ] || fail "token.txt not found in $V2 (bridge state dir)"

step "Updating source (if this is a git checkout)"
if [ -d .git ]; then
  if ! git pull --ff-only 2>/dev/null; then
    echo "    (plain pull failed — stashing local changes, then pulling)"
    git -c user.name=bridge-upgrade -c user.email=bridge@localhost \
        stash push -m "pre-upgrade auto-stash" >/dev/null 2>&1 || true
    git pull --ff-only || echo "    (pull still failing — continuing with local source; version check next)"
  fi
else
  echo "    (not a git checkout — using the source as-is; version check next)"
fi

VER="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
echo "    source version: $VER"
[ "$VER" = "3.3.0" ] || fail "source is not v3.3.0 (found '$VER') — clone the repo fresh (see header) and retry"

step "Building v3.3.0 (can take a few minutes on a phone)"
if ! cargo build --release; then
  echo "    normal build failed — retrying without LTO (low-memory mode)"
  CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_OPT_LEVEL=2 cargo build --release \
    || fail "build failed — phone bridge unchanged (nothing restarted or replaced yet)"
fi
[ -x "$BIN" ] || fail "binary missing after build: $BIN"

step "Self-test on spare port 8799"
TESTCFG="$V2/upgrade-test-config.json"
python3 -c 'import json,sys; c=json.load(open(sys.argv[1])); c["port"]=8799; c["write_pidfile"]=False; json.dump(c, open(sys.argv[2],"w"))' "$CFG" "$TESTCFG" \
  || fail "could not prepare test config"
setsid nohup "./$BIN" --config "$TESTCFG" > "$V2/upgrade-test.log" 2>&1 &
TESTPID=$!
sleep 2
TESTHEALTH="$(curl -s -m 5 http://127.0.0.1:8799/health || true)"
kill "$TESTPID" 2>/dev/null || true
sleep 1
rm -f "$TESTCFG"
echo "    test health: $TESTHEALTH"
echo "$TESTHEALTH" | grep -q "\"version\":\"$EXPECTED\"" \
  || fail "self-test failed (expected version $EXPECTED) — phone bridge unchanged"

step "Backing up + installing into $INSTALL_DIR"
mkdir -p "$INSTALL_DIR/target/release"
BAK=""
if [ -x "$CANON" ]; then
  BAK="$CANON.bak-$(date +%Y%m%d-%H%M%S)"
  cp "$CANON" "$BAK" && echo "    backup of old binary: $BAK"
fi
SAME_DIR=0
case "$PWD" in "$INSTALL_DIR") SAME_DIR=1 ;; esac
if [ "$SAME_DIR" -eq 0 ]; then
  # Never cp straight over $CANON: the running bridge makes that fail with
  # "Text file busy". Stage beside it, then rename over it (the running
  # process keeps executing the old inode until the restart below).
  cp "$BIN" "$CANON.new" || fail "staging the new binary failed — bridge unchanged"
  chmod +x "$CANON.new"
  mv -f "$CANON.new" "$CANON" || fail "installing the new binary failed — bridge unchanged"
  echo "    installed: $CANON"
else
  echo "    (running from the install dir — binary already in place)"
fi
cp start-bridge.sh "$INSTALL_DIR/start-bridge.sh" 2>/dev/null && echo "    refreshed: $INSTALL_DIR/start-bridge.sh" || true
cp upgrade-phone.sh "$INSTALL_DIR/upgrade-phone.sh" 2>/dev/null || true

rollback() {
  echo "ROLLBACK: restoring previous binary and restarting it..."
  if [ -n "$BAK" ] && [ -f "$BAK" ]; then
    cp "$BAK" "$CANON.new" && mv -f "$CANON.new" "$CANON" \
      || echo "    (rollback restore failed — previous binary still in place)"
  fi
  if [ -f "$V2/bridge.pid" ]; then kill "$(cat "$V2/bridge.pid")" 2>/dev/null || true; fi
  if [ -f "$V2/tunnel.pid" ]; then kill "$(cat "$V2/tunnel.pid")" 2>/dev/null || true; fi
  sleep 2
  bash "$INSTALL_DIR/start-bridge.sh"
}

step "Restarting bridge + tunnel (public URL will change)"
if [ -f "$V2/bridge.pid" ]; then kill "$(cat "$V2/bridge.pid")" 2>/dev/null || true; fi
if [ -f "$V2/tunnel.pid" ]; then kill "$(cat "$V2/tunnel.pid")" 2>/dev/null || true; fi
sleep 2
if curl -s -m 3 http://127.0.0.1:8788/health 2>/dev/null | grep -q '"ok":true'; then
  echo "    old bridge still responding — stopping it by name"
  command -v pkill >/dev/null 2>&1 && pkill -f 'target/release/arena-bridge-rust' || true
  sleep 2
fi
bash "$INSTALL_DIR/start-bridge.sh"

step "Verifying upgraded bridge"
HEALTH="$(curl -s -m 10 http://127.0.0.1:8788/health || true)"
echo "    health: $HEALTH"
if ! echo "$HEALTH" | grep -q "\"version\":\"$EXPECTED\""; then
  rollback
  fail "verification failed after restart — rolled back to previous binary"
fi

TOK="$(cat "$V2/token.txt")"
COUNT="$(TOK="$TOK" python3 - <<'PY'
import json, os, urllib.request
req = urllib.request.Request("http://127.0.0.1:8788/tools",
    headers={"Authorization": "Bearer " + os.environ["TOK"]})
print(len(json.load(urllib.request.urlopen(req, timeout=15))["tools"]))
PY
)"
echo "    tools visible: $COUNT (expect 102 built-ins + any plugins)"
case "$COUNT" in
  ''|*[!0-9]*) rollback; fail "could not count tools after upgrade — rolled back" ;;
esac
if [ "$COUNT" -lt 102 ]; then
  rollback
  fail "only $COUNT tools visible (expected >= 102) — rolled back"
fi

step "Installing example skills (existing ones are kept)"
mkdir -p "$V2/skills"
for d in examples/skills/*/; do
  name="$(basename "$d")"
  if [ ! -e "$V2/skills/$name" ]; then
    cp -r "$d" "$V2/skills/" && echo "    installed skill: $name"
  fi
done

URL="$(cat "$V2/public-url.txt" 2>/dev/null || true)"
echo
echo "================================================================"
echo "UPGRADE OK — Arena Bridge $EXPECTED is running"
echo "Local:  http://127.0.0.1:8788/health"
if [ -n "$URL" ]; then
  echo "Public: $URL"
else
  echo "Public: (no tunnel URL found — run: bash $INSTALL_DIR/start-bridge.sh)"
fi
echo "Tools:  $COUNT"
echo "================================================================"
echo "Send the Public URL above to your agent."
if [ -n "$BAK" ]; then echo "Previous binary backup: $BAK"; fi
if [ "$SAME_DIR" -eq 0 ]; then echo "This clone folder can be deleted later (binary lives in $INSTALL_DIR)."; fi
