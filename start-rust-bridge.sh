#!/bin/bash
# Arena Bridge — start-rust-bridge: the one-command start.
#
#   start-rust-bridge            start bridge (background) + tunnel
#   start-rust-bridge --fg       run the bridge in the foreground (Ctrl+C stops)
#   start-rust-bridge --restart  kill any running bridge, then start fresh
#   start-rust-bridge --stop     stop bridge + tunnel
#   start-rust-bridge --status   diagnose only (report, change nothing)
#   start-rust-bridge --guide    print the short paste-to-agent block
#                                (URL + tokens; also printed on every start)
#
# Guardrails (never leaves duplicates):
#   * healthy bridge on the port  -> kept as-is; stray bridge processes
#                                    (other ports / extra pids) are killed
#   * stale/unhealthy bridge      -> stopped before a fresh start
#   * port held by a foreign process -> abort with a debug report
#   * concurrent runs             -> refused via a lock dir
# Healing (fix what's safe, abort if not):
#   * missing binary     -> cargo build in the checkout (no-LTO retry)
#   * source newer than binary -> rebuild (warns and continues on failure)
#   * missing config     -> created from config.example.json (first start
#                           generates token.txt, mode 0600)
#   * stale pidfiles, dead/duplicate tunnels -> repaired/restarted
#   * on Termux the command installs itself to $PREFIX/bin so that
#     `start-rust-bridge` works from anywhere
#
# Env overrides: ARENA_BRIDGE_CONFIG, ARENA_BRIDGE_BIN.
set -u

CFG="${ARENA_BRIDGE_CONFIG:-$HOME/.arena-bridge-v2/config.json}"
V2="$(dirname "$CFG")"
BIN="${ARENA_BRIDGE_BIN:-}"
SRC_DIR=""
SCRIPT_DIR="$(cd "$(dirname "$0")" 2>/dev/null && pwd || echo .)"
SELF="$SCRIPT_DIR/$(basename "$0")"
LOG="$V2/rust-live.log"
TLOG="$V2/tunnel-rust.log"
# shared, health-verified tunnel + guide logic (optional on old installs)
for _cb in "$SCRIPT_DIR/bridge-common.sh" "$HOME/.arena-bridge-rust/bridge-common.sh"; do
  [ -f "$_cb" ] && { . "$_cb"; break; }
done
LOCK="$V2/.start-rust-bridge.lock"
PORT=8788

MODE="start"
for a in "$@"; do
  case "$a" in
    --fg) MODE="fg" ;;
    --stop) MODE="stop" ;;
    --status) MODE="status" ;;
    --restart) MODE="restart" ;;
    --guide) MODE="guide" ;;
    *) echo "unknown option: $a (try --fg / --stop / --status / --restart / --guide)" >&2; exit 2 ;;
  esac
done

mkdir -p "$V2" 2>/dev/null || true

say()  { echo "$*"; }
heal() { echo "heal: $*"; }
abort() {
  echo "ABORT: $*" >&2
  echo "Bridge NOT started. Fix the cause above and re-run: start-rust-bridge" >&2
  exit 1
}

parse_port() {
  PORT=8788
  if [ -f "$CFG" ] && command -v python3 >/dev/null 2>&1; then
    local p
    p="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("port",8788))' "$CFG" 2>/dev/null || true)"
    case "$p" in ''|*[!0-9]*) ;; *) PORT="$p" ;; esac
  fi
}

resolve_binary() {
  if [ -n "$BIN" ]; then
    SRC_DIR="$(dirname "$(dirname "$(dirname "$BIN")")")"
    return 0
  fi
  local d
  for d in "$SCRIPT_DIR" "$HOME/bridge-33" "$HOME/.arena-bridge-rust"; do
    if [ -e "$d/target/release/arena-bridge-rust" ]; then
      BIN="$d/target/release/arena-bridge-rust"; SRC_DIR="$d"; return 0
    fi
  done
  if [ -e "$SCRIPT_DIR/arena-bridge" ]; then
    BIN="$SCRIPT_DIR/arena-bridge"; return 0
  fi
  if command -v arena-bridge >/dev/null 2>&1; then
    BIN="$(command -v arena-bridge)"; return 0
  fi
  BIN="$SCRIPT_DIR/target/release/arena-bridge-rust"; SRC_DIR="$SCRIPT_DIR"
}

bridge_pids() {
  # Match by executable name (comm) + cmdline: covers both the checkout
  # binary (arena-bridge-rust) and the installed one (arena-bridge), and
  # never matches cargo/rustc or this script. comm is truncated to 15
  # chars on Linux ("arena-bridge-ru") — the prefix match covers that.
  local d cmd comm
  if [ -d /proc ]; then
    for d in /proc/[0-9]*; do
      [ -r "$d/comm" ] && [ -r "$d/cmdline" ] || continue
      comm="$(cat "$d/comm" 2>/dev/null)"
      case "$comm" in arena-bridge*) ;; *) continue ;; esac
      cmd="$(tr '\0' ' ' < "$d/cmdline" 2>/dev/null)"
      case "$cmd" in
        *arena-bridge*) [ "${d#/proc/}" != "$$" ] && echo "${d#/proc/}" ;;
      esac
    done
  elif command -v pgrep >/dev/null 2>&1; then
    pgrep -f 'arena-bridge(-rust)?[[:space:]]' 2>/dev/null | grep -vx "$$" || true
  fi
}

tunnel_pids() {
  local d cmd
  if [ -d /proc ]; then
    for d in /proc/[0-9]*; do
      [ -r "$d/comm" ] || continue
      [ "$(cat "$d/comm" 2>/dev/null)" = "cloudflared" ] || continue
      cmd="$(tr '\0' ' ' < "$d/cmdline" 2>/dev/null)"
      case "$cmd" in *tunnel*":$PORT"*) echo "${d#/proc/}" ;; esac
    done
  elif command -v pgrep >/dev/null 2>&1; then
    pgrep -f "cloudflared tunnel" 2>/dev/null || true
  fi
}

health_json() { curl -s -m 3 "http://127.0.0.1:$PORT/health" 2>/dev/null || true; }
is_healthy() { echo "$1" | grep -q '"ok":true'; }
num_field() { echo "$1" | grep -o "\"$2\":[0-9]*" | head -1 | cut -d: -f2; }
str_field() { echo "$1" | sed -n "s/.*\"$2\":\"\\([^\"]*\\)\".*/\\1/p" | head -1; }
port_busy() { curl -s -m 2 -o /dev/null "http://127.0.0.1:$PORT/" 2>/dev/null; }

kill_pids() {
  [ "$#" -gt 0 ] || return 0
  local p alive i
  kill "$@" 2>/dev/null || true
  i=0
  while [ "$i" -lt 5 ]; do
    alive=""
    for p in "$@"; do [ -d "/proc/$p" ] && alive="$alive $p"; done
    [ -z "$alive" ] && return 0
    sleep 1; i=$((i + 1))
  done
  kill -9 "$@" 2>/dev/null || true
  sleep 1
}

supervisor_note() {
  local f="$HOME/.arena-bridge-supervisor/supervisor.pid" sp=""
  [ -f "$f" ] && sp="$(cat "$f" 2>/dev/null || true)"
  if [ -n "$sp" ] && [ -d "/proc/$sp" ]; then
    say "note: supervisor running (pid $sp) — it may restart the bridge after --stop"
  fi
}

report() {
  local h="$1" bp tp
  mapfile -t _bp < <(bridge_pids | sort -un)
  mapfile -t _tp < <(tunnel_pids | sort -un)
  bp="${_bp[*]:-none}"; tp="${_tp[*]:-none}"
  say "== Arena Bridge status =="
  say "binary : $BIN"
  if [ -x "$BIN" ]; then
    say "         ok, built $(date -r "$BIN" '+%Y-%m-%d %H:%M' 2>/dev/null || echo '?')"
  else
    say "         MISSING or not executable"
  fi
  if [ -f "$CFG" ]; then say "config : $CFG (port $PORT)"; else say "config : $CFG  MISSING"; fi
  say "bridge pids: $bp"
  if is_healthy "$h"; then
    say "port $PORT: HEALTHY version=$(str_field "$h" version) tools=$(num_field "$h" tools_count) pid=$(num_field "$h" bridge_pid)"
  elif port_busy; then
    say "port $PORT: BUSY — something answers, but it is not a healthy bridge"
  else
    say "port $PORT: free"
  fi
  say "tunnel pids: $tp"
  [ -f "$V2/public-url.txt" ] && say "public URL: $(cat "$V2/public-url.txt" 2>/dev/null)"
  supervisor_note
}

heal_binary() {
  if [ ! -x "$BIN" ]; then
    say "heal: binary missing at $BIN"
    if [ -z "$SRC_DIR" ] || [ ! -f "$SRC_DIR/Cargo.toml" ]; then
      echo "  no checkout with Cargo.toml found to build from"
      return 1
    fi
    command -v cargo >/dev/null 2>&1 || { echo "  cargo not found — run: pkg install rust"; return 1; }
    echo "  building in $SRC_DIR (can take a few minutes)..."
    if ! (cd "$SRC_DIR" && cargo build --release); then
      echo "  normal build failed — retrying without LTO..."
      (cd "$SRC_DIR" && CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_OPT_LEVEL=2 cargo build --release) || return 1
    fi
  fi
  [ -x "$BIN" ] || chmod +x "$BIN" 2>/dev/null || true
  if [ -n "$SRC_DIR" ] && [ -f "$SRC_DIR/src/main.rs" ] && command -v cargo >/dev/null 2>&1 \
     && { [ "$SRC_DIR/src/main.rs" -nt "$BIN" ] || [ "$SRC_DIR/Cargo.toml" -nt "$BIN" ]; }; then
    echo "heal: source is newer than the binary — rebuilding..."
    (cd "$SRC_DIR" && cargo build --release) || echo "WARN: rebuild failed — starting the existing binary"
  fi
  [ -x "$BIN" ]
}

heal_config() {
  [ -f "$CFG" ] && return 0
  local ex="" d
  for d in "$SRC_DIR" "$SCRIPT_DIR" "$HOME/bridge-33" "$HOME/.arena-bridge-rust"; do
    if [ -n "$d" ] && [ -f "$d/config.example.json" ]; then ex="$d/config.example.json"; break; fi
  done
  [ -n "$ex" ] || return 1
  mkdir -p "$V2"
  cp "$ex" "$CFG" || return 1
  heal "created config $CFG from config.example.json (first start generates token.txt)"
  if command -v python3 >/dev/null 2>&1; then
    python3 - "$CFG" "$HOME" <<'PYEOF' || true
import json, sys
path, home = sys.argv[1], sys.argv[2]
cfg = json.load(open(path))
cfg["allowed_write_roots"] = [home]
json.dump(cfg, open(path, "w"), indent=2)
PYEOF
  fi
}

current_url() {
  if [ -f "$V2/public-url.txt" ]; then cat "$V2/public-url.txt" 2>/dev/null; return; fi
  grep -oE 'https://[a-z0-9-]+\.trycloudflare\.com' "$TLOG" 2>/dev/null | tail -1
}

heal_tunnel() {
  local tpids=() keep="" p i url=""
  mapfile -t tpids < <(tunnel_pids | sort -un)
  if ! command -v cloudflared >/dev/null 2>&1; then
    [ "${#tpids[@]}" -eq 0 ] && say "tunnel: cloudflared not installed — local-only mode"
    return 0
  fi
  if [ "${#tpids[@]}" -eq 0 ]; then
    heal "tunnel down — starting cloudflared"
    setsid nohup cloudflared tunnel --url "http://127.0.0.1:$PORT" > "$TLOG" 2>&1 &
    i=0
    while [ "$i" -lt 15 ]; do
      grep -q 'trycloudflare\.com' "$TLOG" 2>/dev/null && break
      sleep 1; i=$((i + 1))
    done
    mapfile -t tpids < <(tunnel_pids | sort -un)
  fi
  if [ "${#tpids[@]}" -gt 1 ]; then
    keep=""
    if [ -f "$V2/tunnel.pid" ]; then
      local want; want="$(cat "$V2/tunnel.pid" 2>/dev/null || true)"
      for p in "${tpids[@]}"; do [ "$p" = "$want" ] && keep="$p"; done
    fi
    [ -z "$keep" ] && keep="${tpids[0]}"
    local drop=()
    for p in "${tpids[@]}"; do [ "$p" != "$keep" ] && drop+=("$p"); done
    heal "duplicate tunnels found — killing extras (${drop[*]}), keeping $keep"
    kill_pids "${drop[@]}"
    tpids=("$keep")
  fi
  if [ "${#tpids[@]}" -eq 1 ]; then
    echo "${tpids[0]}" > "$V2/tunnel.pid" 2>/dev/null || true
    url="$(current_url)"
    if [ -n "$url" ] && type tunnel_url_healthy >/dev/null 2>&1 && tunnel_url_healthy "$url"; then
      echo "$url" > "$V2/public-url.txt" 2>/dev/null || true
      say "tunnel: running AND verified $url"
    elif type ensure_tunnel >/dev/null 2>&1; then
      say "tunnel: pid alive but URL is NOT serving — restarting cloudflared"
      kill_pids "${tpids[@]}"
      local st=""; st="$(ensure_tunnel)"
      case "$st" in
        VERIFIED*|RESTARTED*) say "tunnel: verified ${st#* }" ;;
        *) say "tunnel: no public URL yet — run again in a minute (or install cloudflared)" ;;
      esac
    else
      [ -n "$url" ] && { echo "$url" > "$V2/public-url.txt" 2>/dev/null || true; say "tunnel: running (pid ${tpids[0]}) $url (UNVERIFIED — bridge-common.sh missing)"; }
    fi
  fi
}

self_install() {
  local dest=""
  if [ -n "${PREFIX:-}" ] && [ -d "$PREFIX/bin" ] && [ -w "$PREFIX/bin" ]; then
    dest="$PREFIX/bin"
  fi
  [ -n "$dest" ] || return 0
  [ "$SELF" = "$dest/start-rust-bridge" ] && return 0
  cmp -s "$SELF" "$dest/start-rust-bridge" 2>/dev/null && return 0
  if cp "$SELF" "$dest/.start-rust-bridge.new" 2>/dev/null \
     && mv -f "$dest/.start-rust-bridge.new" "$dest/start-rust-bridge" 2>/dev/null; then
    chmod +x "$dest/start-rust-bridge" 2>/dev/null || true
    heal "installed command: start-rust-bridge (now usable from anywhere)"
  fi
}

acquire_lock() {
  if ! mkdir "$LOCK" 2>/dev/null; then
    abort "another start/stop is already running (lock: $LOCK). If it is stuck: rm -rf $LOCK"
  fi
  trap 'rm -rf "$LOCK" 2>/dev/null || true' EXIT INT TERM
}

success_lines() {
  local h="$1"
  say "OK: Arena Bridge $(str_field "$h" version) running — pid $(num_field "$h" bridge_pid), $(num_field "$h" tools_count) tools"
  say "Local:  http://127.0.0.1:$PORT/health"
  local url; url="$(current_url)"
  if [ -n "$url" ]; then say "Public: $url"; else say "Public: (no tunnel URL)"; fi
}

short_guide() {
  # Short paste-to-agent block: printed on every successful start so the
  # agent can be prompted immediately, and saved (0600) next to the long
  # guide from show-guide.sh. $1 = health JSON (may be empty pre-start).
  local h="${1:-}" url tok rotok ver out f
  url="$(current_url)"
  [ -n "$url" ] || url="http://127.0.0.1:$PORT"
  tok="$(cat "$V2/token.txt" 2>/dev/null || true)"
  [ -n "$tok" ] || tok="<no token.txt found — see show-guide.sh>"
  rotok="$(cat "$V2/token_readonly.txt" 2>/dev/null || true)"
  ver="Arena Bridge"
  if [ -n "$h" ]; then
    local v; v="$(str_field "$h" version)"
    [ -n "$v" ] && ver="Arena Bridge $v"
  fi
  out="$(
cat <<EOF
>>> SHORT AGENT GUIDE — paste to your agent (tokens inside: keep private) >>>
$ver — control THIS phone over HTTP. 102 tools (files, shell, git, media, web, ADB, skills).
URL:            $url
Local address:  http://127.0.0.1:$PORT
Admin token:    $tok
Readonly token: ${rotok:-(none created)}
Agent steps: 1) GET /health (no auth)  2) GET /prompt (full manual — read it first)
  3) POST /call {"tool":"doctor","args":{}} — header: Authorization: Bearer <admin token>
Discover tools: GET /tools (or ?profile=core for a small set), or the catalog_search tool.
Safety: token ONLY in the Authorization header, never in URL/logs; delete_path goes to
trash; no su/root/reboot; ask me before public posts or sub-agent runs.
<<< END SHORT GUIDE <<<
EOF
  )"
  printf '%s\n' "$out"
  if [ "$MODE" = "guide" ] && ! is_healthy "$h"; then
    echo "note: bridge is NOT answering on port $PORT right now — run: start-rust-bridge"
  fi
  f="$V2/AGENT-GUIDE-SHORT.txt"
  if (umask 077; printf '%s\n' "$out" > "$f") 2>/dev/null; then
    echo "(short guide also saved to $f — long version: bash show-guide.sh)"
  fi
}

# ---------------- main ----------------
parse_port
resolve_binary

if [ "$MODE" = "status" ]; then
  report "$(health_json)"
  is_healthy "$(health_json)" && exit 0 || exit 1
fi

if [ "$MODE" = "guide" ]; then
  short_guide "$(health_json)"
  exit 0
fi

acquire_lock

if [ "$MODE" = "stop" ]; then
  mapfile -t bp < <(bridge_pids | sort -un)
  mapfile -t tp < <(tunnel_pids | sort -un)
  if [ "${#bp[@]}" -gt 0 ]; then kill_pids "${bp[@]}"; heal "stopped bridge pid(s): ${bp[*]}"; else say "bridge: not running"; fi
  if [ "${#tp[@]}" -gt 0 ]; then kill_pids "${tp[@]}"; heal "stopped tunnel pid(s): ${tp[*]}"; fi
  rm -f "$V2/bridge.pid" "$V2/tunnel.pid" 2>/dev/null || true
  supervisor_note
  exit 0
fi

H="$(health_json)"

# Already healthy: keep it, kill strays, make sure the tunnel is up.
if [ "$MODE" != "restart" ] && is_healthy "$H"; then
  keep="$(num_field "$H" bridge_pid)"
  strays=()
  if [ -n "$keep" ]; then
    mapfile -t bp < <(bridge_pids | sort -un)
    for p in "${bp[@]}"; do [ "$p" != "$keep" ] && strays+=("$p"); done
  else
    echo "WARN: could not parse bridge_pid from /health — leaving other processes alone"
  fi
  if [ "${#strays[@]}" -gt 0 ]; then
    heal "duplicate/stray bridge process(es) ${strays[*]} — killing (keeping healthy pid $keep)"
    kill_pids "${strays[@]}"
  fi
  heal_tunnel
  self_install
  say "already running:"
  success_lines "$H"
  short_guide "$H"
  exit 0
fi

# (Re)start path: stop any existing bridge-shaped processes first.
mapfile -t bp < <(bridge_pids | sort -un)
if [ "${#bp[@]}" -gt 0 ]; then
  heal "stopping existing bridge process(es): ${bp[*]}"
  kill_pids "${bp[@]}"
fi
if [ -f "$V2/bridge.pid" ]; then
  old="$(cat "$V2/bridge.pid" 2>/dev/null || true)"
  case "$old" in ''|*[!0-9]*) rm -f "$V2/bridge.pid" ;; *) [ -d "/proc/$old" ] || { rm -f "$V2/bridge.pid"; heal "removed stale bridge.pid (pid $old gone)"; } ;; esac
fi
i=0
while port_busy && [ "$i" -lt 10 ]; do sleep 1; i=$((i + 1)); done
if port_busy; then
  report "$(health_json)"
  owner=""
  command -v ss >/dev/null 2>&1 && owner="$(ss -tlnp 2>/dev/null | grep ":$PORT " | head -1 || true)"
  abort "port $PORT is busy but no healthy bridge answers /health. ${owner:+Owner: $owner }Free the port or change \"port\" in $CFG, then re-run."
fi

heal_binary || { report ""; abort "bridge binary unavailable and could not be built (see heal output above)."; }
heal_config || { report ""; abort "config missing at $CFG and no config.example.json found to create one. Run ./install-phone.sh once."; }
parse_port

if [ "$MODE" = "fg" ]; then
  heal_tunnel
  self_install
  rm -rf "$LOCK" 2>/dev/null || true
  trap - EXIT INT TERM
  short_guide ""
  say "Arena Bridge running in foreground (Ctrl+C stops) — $BIN"
  exec "$BIN" --config "$CFG"
fi

setsid nohup "$BIN" --config "$CFG" >> "$LOG" 2>&1 &
NEWPID=$!
H=""; i=0
while [ "$i" -lt 30 ]; do
  is_healthy "$H" && break
  sleep 0.5; H="$(health_json)"; i=$((i + 1))
done
if ! is_healthy "$H"; then
  kill_pids "$NEWPID"
  say "--- last lines of $LOG ---"
  tail -n 15 "$LOG" 2>/dev/null
  report "$H"
  abort "bridge process started (pid $NEWPID) but never became healthy within 15s."
fi

heal_tunnel
self_install
success_lines "$H"
short_guide "$H"
exit 0
