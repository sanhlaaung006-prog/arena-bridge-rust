#!/bin/bash
# Arena Bridge — upgrade THIS device (Android/Termux) to v3.2.0-rust.1
#
# Run from the repo checkout on the phone:
#   cd ~/.arena-bridge-rust && bash upgrade-phone.sh
#
# What it does:
#   1. backs up the current binary (arena-bridge-rust.bak-<timestamp>)
#   2. builds the new version (retries without LTO on low-memory phones)
#   3. self-tests the new binary on spare port 8799 (version check)
#   4. restarts bridge + tunnel via start-bridge.sh
#   5. verifies /health version + tool count (96+), else ROLLS BACK
#   6. installs the example skills (existing ones are kept) and prints
#      the new public URL (tunnel restarts change the URL)
#
# The admin token is read from ~/.arena-bridge-v2/token.txt on-device
# only and is never printed or sent anywhere. Config is preserved.
set -u
cd "$(cd "$(dirname "$0")" && pwd)" || exit 1

EXPECTED="3.2.0-rust.1"
CFG="${ARENA_BRIDGE_CONFIG:-$HOME/.arena-bridge-v2/config.json}"
V2="$(dirname "$CFG")"
BIN="target/release/arena-bridge-rust"
export PATH="$HOME/.cargo/bin:$PATH"

step() { echo; echo "==> $*"; }
fail() { echo "ERROR: $*" >&2; exit 1; }

command -v cargo >/dev/null 2>&1 || fail "cargo not found — run: pkg install rust"
command -v python3 >/dev/null 2>&1 || fail "python3 not found — run: pkg install python"
[ -f "$CFG" ] || fail "config not found: $CFG"
[ -f "$V2/token.txt" ] || fail "token.txt not found in $V2 (bridge state dir)"

step "Updating source"
if ! git pull --ff-only 2>/dev/null; then
  echo "    (plain pull failed — stashing local changes, then pulling)"
  git -c user.name=bridge-upgrade -c user.email=bridge@localhost \
      stash push -m "pre-upgrade auto-stash" >/dev/null 2>&1 || true
  git pull --ff-only || echo "    (pull still failing — continuing with local source; version check next)"
fi

VER="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
echo "    source version: $VER"
[ "$VER" = "3.2.0" ] || fail "this checkout is not v3.2.0 (found '$VER') — check 'git status' / pull, then retry"

step "Backing up current binary"
BAK=""
if [ -x "$BIN" ]; then
  BAK="$BIN.bak-$(date +%Y%m%d-%H%M%S)"
  cp "$BIN" "$BAK" && echo "    backup: $BAK"
fi

step "Building v3.2.0 (can take a few minutes on a phone)"
if ! cargo build --release; then
  echo "    normal build failed — retrying without LTO (low-memory mode)"
  CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_OPT_LEVEL=2 cargo build --release \
    || fail "build failed twice — phone bridge unchanged (nothing restarted yet)"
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

rollback() {
  echo "ROLLBACK: restoring previous binary and restarting it..."
  [ -n "$BAK" ] && [ -f "$BAK" ] && cp "$BAK" "$BIN"
  if [ -f "$V2/bridge.pid" ]; then kill "$(cat "$V2/bridge.pid")" 2>/dev/null || true; fi
  if [ -f "$V2/tunnel.pid" ]; then kill "$(cat "$V2/tunnel.pid")" 2>/dev/null || true; fi
  sleep 2
  bash start-bridge.sh
}

step "Restarting bridge + tunnel (public URL will change)"
if [ -f "$V2/bridge.pid" ]; then kill "$(cat "$V2/bridge.pid")" 2>/dev/null || true; fi
if [ -f "$V2/tunnel.pid" ]; then kill "$(cat "$V2/tunnel.pid")" 2>/dev/null || true; fi
sleep 2
if curl -s -m 3 http://127.0.0.1:8788/health 2>/dev/null | grep -q '"ok":true'; then
  echo "    old bridge still responding — stopping it by name"
  command -v pkill >/dev/null 2>&1 && pkill -f 'arena-bridge-rust' || true
  sleep 2
fi
bash start-bridge.sh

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
echo "    tools visible: $COUNT (expect 96 built-ins + any plugins)"
case "$COUNT" in
  ''|*[!0-9]*) rollback; fail "could not count tools after upgrade — rolled back" ;;
esac
if [ "$COUNT" -lt 96 ]; then
  rollback
  fail "only $COUNT tools visible (expected >= 96) — rolled back"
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
  echo "Public: (no tunnel URL found — run: bash start-bridge.sh)"
fi
echo "Tools:  $COUNT"
echo "================================================================"
echo "Send the Public URL above to your agent."
if [ -n "$BAK" ]; then echo "Previous binary backup: $BAK"; fi
