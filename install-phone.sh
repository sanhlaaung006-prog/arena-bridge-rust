#!/bin/bash
# Arena Bridge — phone installer (Android/Termux). One paste installs all:
#
#   curl -fsSL https://raw.githubusercontent.com/sanhlaaung006-prog/arena-bridge-rust/main/install-phone.sh | bash
#
# (or from a repo checkout:  bash install-phone.sh)
#
# It installs dependencies (Termux pkg), downloads the source, builds,
# creates the config + admin/read-only tokens, backs up any previous
# binary, installs into ~/.arena-bridge-rust, starts bridge + tunnel,
# verifies version + tool count (rolling back on failure), installs the
# example skills, and finally prints ONE guide block (public URL +
# admin token + agent instructions) for you to copy-paste to your
# agent — the agent then does all configuration in plain words.
#
# Re-running it updates an existing install in place: your config,
# tokens and skills are preserved. Nothing asks for input.
set -u

REPO_URL="https://github.com/sanhlaaung006-prog/arena-bridge-rust.git"
REPO_TARBALL="https://github.com/sanhlaaung006-prog/arena-bridge-rust/archive/refs/heads/main.tar.gz"
EXPECTED="3.3.0-rust.1"
CFG="${ARENA_BRIDGE_CONFIG:-$HOME/.arena-bridge-v2/config.json}"
V2="$(dirname "$CFG")"
INSTALL_DIR="${BRIDGE_INSTALL_DIR:-$HOME/.arena-bridge-rust}"
CANON="$INSTALL_DIR/target/release/arena-bridge-rust"
export PATH="$HOME/.cargo/bin:$PATH"

step() { echo; echo "==> $*"; }
fail() { echo "ERROR: $*" >&2; exit 1; }

# ---------------------------------------------------------------- source
step "Getting Arena Bridge source"
SRC=""
if [ -f Cargo.toml ] && grep -q 'arena-bridge-rust' Cargo.toml 2>/dev/null; then
  SRC="$PWD"
  echo "    using this checkout: $SRC"
  if [ -d .git ]; then git pull --ff-only </dev/null >/dev/null 2>&1 || true; fi
else
  WORK="$HOME/arena-bridge"
  if [ -d "$WORK/.git" ]; then
    echo "    updating existing clone: $WORK"
    (cd "$WORK" && git pull --ff-only </dev/null >/dev/null 2>&1) || true
    SRC="$WORK"
  elif command -v git >/dev/null 2>&1; then
    echo "    cloning into $WORK ..."
    rm -rf "$WORK" 2>/dev/null || true
    git clone -q "$REPO_URL" "$WORK" </dev/null || SRC=""
    [ -n "${SRC:-}" ] || SRC="$WORK"
    if [ ! -f "$WORK/Cargo.toml" ]; then SRC=""; fi
  fi
  if [ -z "$SRC" ]; then
    echo "    git clone unavailable — downloading tarball instead"
    rm -rf "$HOME/arena-bridge-rust-main" 2>/dev/null || true
    curl -fsSL "$REPO_TARBALL" </dev/null | tar xz -C "$HOME" || fail "could not download the source (check your connection)"
    SRC="$HOME/arena-bridge-rust-main"
  fi
  cd "$SRC" || fail "cannot cd into $SRC"
fi
[ -f "$SRC/Cargo.toml" ] || fail "source not found in $SRC"
VER="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
echo "    source version: $VER"
[ "$VER" = "3.3.0" ] || fail "source is not v3.3.0 (found '$VER') — aborting, nothing changed"

# ------------------------------------------------------------ dependencies
step "Checking tools (git, rust/cargo, curl, python3, cloudflared)"
if command -v pkg >/dev/null 2>&1; then
  echo "    Termux detected — installing packages (only missing ones change)"
  pkg install -y git rust cloudflared curl python </dev/null >/dev/null 2>&1 \
    || pkg install -y git rust cloudflared curl python
  export PATH="$HOME/.cargo/bin:$PATH"
fi
command -v cargo >/dev/null 2>&1 || fail "cargo not found — on Termux run: pkg install rust"
command -v python3 >/dev/null 2>&1 || fail "python3 not found — on Termux run: pkg install python"
command -v curl >/dev/null 2>&1 || fail "curl not found — on Termux run: pkg install curl"
command -v cloudflared >/dev/null 2>&1 || echo "    NOTE: cloudflared missing — bridge will run local-only (no public URL)"

# ------------------------------------------------------------------ config
step "Configuration in $V2 (created once, then always preserved)"
mkdir -p "$V2" "$INSTALL_DIR/target/release"
if [ ! -f "$CFG" ]; then
  python3 - "$SRC/config.example.json" "$CFG" "$HOME" <<'PY'
import json, os, sys
cfg = json.load(open(sys.argv[1]))
cfg["allowed_write_roots"] = [sys.argv[3], "/storage/emulated/0"]
with open(sys.argv[2], "w") as f:
    json.dump(cfg, f, indent=2)
os.chmod(sys.argv[2], 0o600)
PY
  echo "    created default config (token will be generated on first start)"
else
  echo "    config already exists — keeping your settings and tokens"
fi

# -------------------------------------------------------------------- build
step "Building (a few minutes the first time on a phone)"
if ! cargo build --release </dev/null; then
  echo "    normal build failed — retrying without LTO (low-memory mode)"
  CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_OPT_LEVEL=2 cargo build --release </dev/null \
    || fail "build failed twice — nothing was installed or restarted"
fi
BIN="target/release/arena-bridge-rust"
[ -x "$BIN" ] || fail "binary missing after build: $BIN"
echo "    built OK"

# ------------------------------------------------------------- install bits
install_bin() { # $1=src  -- write temp + atomic mv (cp over a RUNNING binary fails: "Text file busy")
  local src="$1" tmp="$CANON.new.$$"
  cp "$src" "$tmp" || return 1
  chmod +x "$tmp" || return 1
  mv -f "$tmp" "$CANON" || { rm -f "$tmp"; return 1; }
  return 0
}
stop_running_bridge() { # stop bridge+tunnel so the binary is no longer busy
  [ -f "$V2/bridge.pid" ] && kill "$(cat "$V2/bridge.pid")" 2>/dev/null || true
  [ -f "$V2/tunnel.pid" ] && kill "$(cat "$V2/tunnel.pid")" 2>/dev/null || true
  command -v pkill >/dev/null 2>&1 && pkill -f 'target/release/arena-bridge-rust' 2>/dev/null || true
  sleep 1
  return 0
}
step "Stopping any running bridge (needed to replace the binary)"
stop_running_bridge
step "Installing into $INSTALL_DIR"
BAK=""
if [ -x "$CANON" ]; then
  BAK="$CANON.bak-$(date +%Y%m%d-%H%M%S)"
  cp "$CANON" "$BAK" && echo "    backup of previous binary: $BAK"
fi
SAME_DIR=0
case "$SRC" in "$INSTALL_DIR") SAME_DIR=1 ;; esac
if [ "$SAME_DIR" -eq 0 ]; then
  install_bin "$BIN" && echo "    installed binary" || echo "    ERROR: could not replace binary (still busy?)" >&2
fi
MISSING=""
for f in bridge-common.sh start-bridge.sh show-guide.sh start-rust-bridge.sh install-phone.sh upgrade-phone.sh; do
  if [ -f "$f" ]; then
    if ! cp "$f" "$INSTALL_DIR/$f" 2>/dev/null; then
      echo "    ERROR: could not copy $f to $INSTALL_DIR" >&2; MISSING="$MISSING $f"
    else
      chmod +x "$INSTALL_DIR/$f" 2>/dev/null || true
    fi
  else
    echo "    ERROR: $f missing from the repo checkout — clone is incomplete" >&2; MISSING="$MISSING $f"
  fi
done
if [ -n "$MISSING" ]; then
  echo "    INSTALL PROBLEM — missing scripts:$MISSING" >&2
  echo "    The guide block needs ALL of them. Re-clone and re-run install-phone.sh." >&2
fi
mkdir -p "$INSTALL_DIR/examples"
cp -r examples/. "$INSTALL_DIR/examples/" 2>/dev/null || true
echo "    installed start/guide scripts + examples"

# read-only token (created once; bridge picks it up on restart below)
if [ ! -f "$V2/token_readonly.txt" ]; then
  "$CANON" --config "$CFG" --make-readonly-token </dev/null >/dev/null 2>&1 \
    && echo "    read-only token created (in token_readonly.txt, 0600)" \
    || echo "    (read-only token creation skipped)"
fi

# example skills (kept if already present)
mkdir -p "$V2/skills"
for d in "$SRC"/examples/skills/*/; do
  name="$(basename "$d")"
  if [ ! -e "$V2/skills/$name" ]; then
    cp -r "$d" "$V2/skills/" 2>/dev/null && echo "    skill installed: $name" || true
  fi
done

rollback() {
  echo "ROLLBACK: restoring the previous binary and restarting it..."
  if [ -n "$BAK" ] && [ -f "$BAK" ]; then install_bin "$BAK" || true; fi
  if [ -f "$V2/bridge.pid" ]; then kill "$(cat "$V2/bridge.pid")" 2>/dev/null || true; fi
  if [ -f "$V2/tunnel.pid" ]; then kill "$(cat "$V2/tunnel.pid")" 2>/dev/null || true; fi
  sleep 2
  bash "$INSTALL_DIR/start-bridge.sh"
}

# --------------------------------------------------------------- self-test
step "Self-test on spare port 8799"
TESTCFG="$V2/upgrade-test-config.json"
python3 -c 'import json,sys; c=json.load(open(sys.argv[1])); c["port"]=8799; c["write_pidfile"]=False; json.dump(c, open(sys.argv[2],"w"))' "$CFG" "$TESTCFG" \
  || fail "could not prepare test config"
setsid nohup "$CANON" --config "$TESTCFG" > "$V2/upgrade-test.log" 2>&1 &
TESTPID=$!
sleep 2
TESTHEALTH="$(curl -s -m 5 http://127.0.0.1:8799/health || true)"
kill "$TESTPID" 2>/dev/null || true
sleep 1
rm -f "$TESTCFG"
echo "    test health: $TESTHEALTH"
if ! printf '%s' "$TESTHEALTH" | grep -q "\"version\":\"$EXPECTED\""; then
  if [ -n "$BAK" ]; then install_bin "$BAK" || true; fi
  fail "self-test failed (expected version $EXPECTED) — previous install restored/kept"
fi

# ------------------------------------------------------------------- start
step "Starting bridge + tunnel"
stop_running_bridge
sleep 1
if curl -s -m 3 http://127.0.0.1:8788/health 2>/dev/null | grep -q '"ok":true'; then
  echo "    old bridge still responding — stopping it by name"
  command -v pkill >/dev/null 2>&1 && pkill -f 'target/release/arena-bridge-rust' || true
  sleep 2
fi
bash "$INSTALL_DIR/start-bridge.sh"

step "Verifying"
HEALTH="$(curl -s -m 10 http://127.0.0.1:8788/health || true)"
echo "    health: $HEALTH"
if ! printf '%s' "$HEALTH" | grep -q "\"version\":\"$EXPECTED\""; then
  if [ -n "$BAK" ]; then rollback; else echo "    (no previous binary to roll back to)"; fi
  fail "verification failed after start — see $V2/rust-live.log"
fi
if [ -f "$V2/token.txt" ]; then
  TOK="$(cat "$V2/token.txt")"
  COUNT="$(TOK="$TOK" python3 - <<'PY'
import json, os, urllib.request
req = urllib.request.Request("http://127.0.0.1:8788/tools",
    headers={"Authorization": "Bearer " + os.environ["TOK"]})
print(len(json.load(urllib.request.urlopen(req, timeout=15))["tools"]))
PY
)"
  echo "    tools visible: $COUNT"
  case "$COUNT" in
    ''|*[!0-9]*) echo "    (could not count tools — continuing; guide will still be printed)" ;;
    *)
      if [ "$COUNT" -lt 96 ]; then
        if [ -n "$BAK" ]; then rollback; fi
        fail "only $COUNT tools visible (expected >= 102)"
      fi
      ;;
  esac
else
  echo "    NOTE: token.txt not found (you may use a custom token) — tool count skipped"
fi

# ------------------------------------------------------------------- guide
echo
echo "################################################################"
echo "#  DONE! Copy the guide block below and paste it to your agent #"
echo "################################################################"
bash "$INSTALL_DIR/show-guide.sh"
echo
echo "Then just tell your agent, in plain words, what you want it to"
echo "set up (folders, skills, posting, limits) — it will configure"
echo "this phone itself. Re-print the guide anytime with:"
echo "    bash ~/.arena-bridge-rust/show-guide.sh"
if [ -n "$BAK" ]; then echo "Previous binary backup: $BAK"; fi
