#!/usr/bin/env python3
"""
Arena Bridge Supervisor for Termux - efficient, reliable, self-improving.

What it does (loop mode, --apply):
  1. Finds the local bridge port (config whitelist port, then probing
     /health on common ports) and checks bridge + tunnel PIDs.
  2. Takes resource snapshots: load, memory, disk, CPU freqs, thermals
     (best-effort; Android locks governor/thermal sysfs to system).
  3. Applies AT MOST ONE allow-listed improvement per cycle, measures
     health RTT before/after, logs it, and circuit-breaks any action
     that fails twice. Thermal/memory guards pause all actions.
  4. Restarts bridge/tunnel ONLY if healthy checks keep failing AND
     restart commands are explicitly configured in supervisor.json.
     Default config has empty restart commands = never restarts blindly.

Allow-listed actions (all reversible / benign, no root, no freq writes):
  wake_lock     - termux-wake-lock (keeps Termux CPU alive; plug in!)
  adb_reconnect - adb connect <adb_target> if that device is offline
  log_rotate    - rotate THIS supervisor's own log (>5 MB, keeps 3)

Safety: dry-run is the default. --apply is required for any action.
Stop a loop with: touch STOP   (file next to this script)  or Ctrl-C.
This script NEVER: writes cpufreq/governor, uses su/root, reads or
prints config secrets, deletes user files, or rotates bridge-owned logs.
"""
import argparse, glob, json, os, re, shutil, signal, subprocess, sys, time
import urllib.request, urllib.error

HERE = os.path.dirname(os.path.abspath(__file__))
HOME = os.path.expanduser("~")
def _default_bridge_dir():
    v2 = os.path.join(HOME, ".arena-bridge-v2")
    return v2 if os.path.exists(os.path.join(v2, "config.json")) else os.path.join(HOME, ".arena-bridge")
BRIDGE_DIR = os.environ.get("ARENA_BRIDGE_DIR") or _default_bridge_dir()
CFG_PATH = os.path.join(HERE, "supervisor.json")
STATE_PATH = os.path.join(HERE, "state.json")
LOG_PATH = os.path.join(HERE, "supervisor.log")
IMPROVE_LOG = os.path.join(HERE, "improvement-log.jsonl")
LOCK_PATH = os.path.join(HERE, "supervisor.pid")
STOP_PATH = os.path.join(HERE, "STOP")

DEFAULT_CFG = {
    "adb_target": "",
    "restart_bridge_cmd": [],
    "restart_tunnel_cmd": [],
    "health_fail_threshold": 3,
    "thermal_pause_c": 45.0,
    "min_mem_available_pct": 10,
    "loop_interval_sec": 60,
}

def load_json(path, default=None):
    try:
        with open(path, encoding="utf-8") as f: return json.load(f)
    except Exception:
        return default

def save_json(path, obj):
    with open(path, "w", encoding="utf-8") as f:
        json.dump(obj, f, indent=1, ensure_ascii=False)

def log_line(msg):
    line = f"{time.strftime('%Y-%m-%d %H:%M:%S')} {msg}\n"
    try:
        with open(LOG_PATH, "a", encoding="utf-8") as f: f.write(line)
    except Exception:
        pass

def http_health(port, timeout=2.0):
    t0 = time.perf_counter()
    try:
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=timeout) as r:
            body = r.read().decode("utf-8", "ignore")
        d = json.loads(body)
        return (time.perf_counter() - t0) * 1000.0, d
    except Exception:
        return None, None

def is_bridge_health(d):
    return isinstance(d, dict) and d.get("ok") is True and ("version" in d or "device" in d)

def find_bridge_port(cfg):
    # whitelist ONLY port-ish keys from bridge config; never log config content
    cands = []
    bcfg = load_json(os.path.join(BRIDGE_DIR, "config.json"), {}) or {}
    if isinstance(bcfg, dict):
        for k in ("port", "listen_port", "server_port", "host_port"):
            v = bcfg.get(k)
            if isinstance(v, int) and 0 < v < 65536: cands.append(v)
    for p in [8787, 8080, 8000, 3000, 5000, 8788, 9090, 7000, 9222]:
        if p not in cands: cands.append(p)
    for p in cands:
        _, d = http_health(p, timeout=0.8)
        if is_bridge_health(d): return p, d
    return None, None

def median_rtt(port, n=3):
    vals = []
    for _ in range(n):
        rtt, d = http_health(port, timeout=2.0)
        if rtt is not None and is_bridge_health(d): vals.append(rtt)
    if not vals: return None
    vals.sort(); return vals[len(vals) // 2]

def pid_info(pidfile):
    try:
        pid = int(open(pidfile, encoding="utf-8").read().strip())
    except Exception:
        return None, None
    comm = None
    try: comm = open(f"/proc/{pid}/comm", encoding="utf-8").read().strip()
    except Exception: pass
    return (pid if comm else None), comm

def meminfo():
    out = {}
    try:
        for ln in open("/proc/meminfo", encoding="utf-8"):
            parts = ln.split()
            if len(parts) >= 2: out[parts[0].rstrip(":")] = int(parts[1])
    except Exception: pass
    tot = out.get("MemTotal", 0); avail = out.get("MemAvailable", 0)
    return {"total_mb": tot // 1024, "available_mb": avail // 1024,
            "available_pct": round(100.0 * avail / tot, 1) if tot else None}

def cpu_info():
    cpus = []
    for i in range(8):
        base = f"/sys/devices/system/cpu/cpu{i}/cpufreq"
        cur = mx = None
        try: cur = int(open(base + "/scaling_cur_freq").read().strip()) // 1000
        except Exception: pass
        try: mx = int(open(base + "/cpuinfo_max_freq").read().strip()) // 1000
        except Exception: pass
        if cur is not None or mx is not None: cpus.append({"cpu": i, "cur_mhz": cur, "max_mhz": mx})
    gov = None
    try: gov = open("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor").read().strip()
    except Exception: gov = "locked (permission denied)"
    return {"governor": gov, "cpus": cpus}

def thermal_info():
    vals = []
    for z in sorted(glob.glob("/sys/class/thermal/thermal_zone*/temp")):
        try:
            v = int(open(z).read().strip())
            vals.append(v / 1000.0 if v > 1000 else float(v))
        except Exception: pass
    if vals: return max(vals), "sysfs"
    # best-effort via adb dumpsys (read-only; often locked too - handled)
    if shutil.which("adb"):
        try:
            r = subprocess.run(["adb", "shell", "dumpsys", "thermalservice"],
                               stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                               text=True, timeout=8)
            found = [float(x) for x in re.findall(r"value=([0-9]+(?:\.[0-9]+)?)", r.stdout or "")]
            found = [v for v in found if 0 < v < 150]
            if found: return max(found), "adb-dumpsys"
        except Exception: pass
    return None, "unavailable (Android locked)"

def adb_devices():
    if not shutil.which("adb"): return None
    try:
        r = subprocess.run(["adb", "devices"], stdout=subprocess.PIPE,
                           stderr=subprocess.DEVNULL, text=True, timeout=8)
        devs = []
        for ln in (r.stdout or "").splitlines()[1:]:
            p = ln.split()
            if len(p) >= 2 and p[0]: devs.append({"id": p[0], "state": p[1]})
        return devs
    except Exception:
        return None

def run_cmd(argv, timeout=20):
    try:
        r = subprocess.run(argv, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                           text=True, timeout=timeout)
        return r.returncode == 0, (r.stdout or "")[-400:]
    except Exception as e:
        return False, str(e)

def action_needed(name, snap, cfg, state):
    if name == "wake_lock":
        return bool(shutil.which("termux-wake-lock")) and not state.get("wake_lock_applied")
    if name == "adb_reconnect":
        t = cfg.get("adb_target")
        if not t: return False
        devs = snap.get("adb_devices") or []
        return not any(d["id"] == t and d["state"] == "device" for d in devs)
    if name == "log_rotate":
        try: return os.path.getsize(LOG_PATH) > 5 * 1024 * 1024
        except Exception: return False
    return False

def apply_action(name, cfg):
    if name == "wake_lock":
        return run_cmd(["termux-wake-lock"], timeout=15)
    if name == "adb_reconnect":
        ok, out = run_cmd(["adb", "connect", cfg["adb_target"]], timeout=20)
        return ok, out
    if name == "log_rotate":
        try:
            for i in (2, 1):
                src, dst = f"{LOG_PATH}.{i}", f"{LOG_PATH}.{i+1}"
                if os.path.exists(src): os.replace(src, dst)
            if os.path.exists(LOG_PATH): os.replace(LOG_PATH, LOG_PATH + ".1")
            return True, "rotated own supervisor.log"
        except Exception as e:
            return False, str(e)
    return False, "unknown action"

def snapshot(cfg):
    port, health = find_bridge_port(cfg)
    bpid, bcomm = pid_info(os.path.join(BRIDGE_DIR, "bridge.pid"))
    tpid, tcomm = pid_info(os.path.join(BRIDGE_DIR, "tunnel.pid"))
    audit_size = None
    try: audit_size = os.path.getsize(os.path.join(BRIDGE_DIR, "audit.log"))
    except Exception: pass
    temp_c, temp_src = thermal_info()
    try:
        _load = open("/proc/loadavg", encoding="utf-8").read().split()[:3]
    except Exception:
        _load = None
    return {
        "ts": time.strftime("%Y-%m-%d %H:%M:%S"),
        "bridge_port": port,
        "bridge_healthy": is_bridge_health(health),
        "bridge_health": ({k: health.get(k) for k in ("ok", "version", "tunnel_alive", "uptime_sec", "audit_count")}
                          if isinstance(health, dict) else None),
        "bridge_pid": bpid, "bridge_comm": bcomm,
        "tunnel_pid": tpid, "tunnel_comm": tcomm,
        "rtt_ms": median_rtt(port) if port else None,
        "loadavg": _load,
        "memory": meminfo(),
        "cpu": cpu_info(),
        "thermal_max_c": temp_c, "thermal_source": temp_src,
        "disk_home": shutil.disk_usage(HOME).free // (1024 * 1024),
        "bridge_audit_log_mb": (round(audit_size / 1048576, 1) if audit_size is not None else None),
        "adb_devices": adb_devices(),
    }

def cycle(cfg, state, apply_mode, streak):
    snap = snapshot(cfg)
    healthy = bool(snap["bridge_healthy"] and snap["bridge_pid"])
    new_streak = 0 if healthy else streak + 1
    guards = []
    tc = snap.get("thermal_max_c")
    if tc is not None and tc >= float(cfg.get("thermal_pause_c", 45)): guards.append("thermal_pause")
    mempct = (snap.get("memory") or {}).get("available_pct")
    if mempct is not None and mempct < float(cfg.get("min_mem_available_pct", 10)): guards.append("low_memory_pause")
    result = {"snapshot": snap, "healthy": healthy, "fail_streak": new_streak,
              "guards": guards, "dry_run": not apply_mode, "action": None}
    # restart path (only with explicit commands + repeated failure)
    if (not healthy and new_streak >= int(cfg.get("health_fail_threshold", 3))
            and (cfg.get("restart_bridge_cmd") or cfg.get("restart_tunnel_cmd"))):
        if apply_mode and not guards:
            detail = []
            for key in ("restart_bridge_cmd", "restart_tunnel_cmd"):
                cmd = cfg.get(key) or []
                if cmd: detail.append((key,) + run_cmd([str(x) for x in cmd], timeout=30))
            result["action"] = {"name": "restart_configured", "detail": str(detail)[:500]}
            log_line(f"RESTART attempted: {detail}")
        else:
            result["action"] = {"name": "restart_configured", "detail": "needed (dry-run or guarded)"}
        return result, new_streak
    if not healthy:
        return result, new_streak
    # improvement actions: at most one per cycle, priority order, circuit-broken
    fails = state.setdefault("action_failures", {})
    last_at = state.setdefault("action_last_at", {})
    now = time.time()
    for name in ("wake_lock", "adb_reconnect", "log_rotate"):
        if fails.get(name, 0) >= 2: continue                      # circuit breaker
        if now - float(last_at.get(name, 0)) < 3600: continue    # 1h cooldown
        if not action_needed(name, snap, cfg, state): continue
        if not apply_mode:
            result["action"] = {"name": name, "detail": "needed (dry-run, not applied)"}
            return result, new_streak
        if guards:
            result["action"] = {"name": name, "detail": f"needed but paused by {guards}"}
            return result, new_streak
        before = snap.get("rtt_ms")
        ok, detail = apply_action(name, cfg)
        last_at[name] = now
        if ok:
            if name == "wake_lock": state["wake_lock_applied"] = True
            fails[name] = 0
        else:
            fails[name] = fails.get(name, 0) + 1
        after = median_rtt(snap["bridge_port"]) if snap.get("bridge_port") else None
        rec = {"ts": snap["ts"], "action": name, "ok": ok, "detail": detail[:300],
               "rtt_before_ms": before, "rtt_after_ms": after}
        try:
            with open(IMPROVE_LOG, "a", encoding="utf-8") as f: f.write(json.dumps(rec) + "\n")
        except Exception: pass
        log_line(f"ACTION {name} ok={ok} rtt {before}->{after} {detail[:160]}")
        result["action"] = rec
        return result, new_streak
    return result, new_streak

def acquire_lock():
    if os.path.exists(LOCK_PATH):
        try:
            pid = int(open(LOCK_PATH).read().strip())
            if os.path.exists(f"/proc/{pid}"):
                print(json.dumps({"error": f"supervisor already running pid={pid}"})); sys.exit(2)
        except SystemExit: raise
        except Exception: pass
    with open(LOCK_PATH, "w") as f: f.write(str(os.getpid()))

def release_lock():
    try:
        if int(open(LOCK_PATH).read().strip()) == os.getpid(): os.remove(LOCK_PATH)
    except Exception: pass

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--once", action="store_true", help="one cycle then exit (default)")
    ap.add_argument("--loop", type=int, default=0, help="seconds between cycles (0=once)")
    ap.add_argument("--apply", action="store_true", help="actually apply actions (default: dry-run)")
    a = ap.parse_args()
    os.makedirs(HERE, exist_ok=True)
    if not os.path.exists(CFG_PATH):
        save_json(CFG_PATH, DEFAULT_CFG)
    cfg = dict(DEFAULT_CFG); cfg.update(load_json(CFG_PATH, {}) or {})
    state = load_json(STATE_PATH, {}) or {}
    acquire_lock()
    streak = 0
    def stop_handler(sig, frm): raise KeyboardInterrupt
    signal.signal(signal.SIGINT, stop_handler)
    try:
        while True:
            result, streak = cycle(cfg, state, a.apply, streak)
            out = {"healthy": result["healthy"], "fail_streak": result["fail_streak"],
                   "dry_run": result["dry_run"], "guards": result["guards"],
                   "action": result["action"], "snapshot": result["snapshot"]}
            print(json.dumps(out, ensure_ascii=False), flush=True)
            log_line(f"cycle healthy={result['healthy']} streak={result['fail_streak']} "
                     f"port={result['snapshot'].get('bridge_port')} rtt={result['snapshot'].get('rtt_ms')} "
                     f"action={(result.get('action') or {}).get('name')}")
            if a.apply: save_json(STATE_PATH, state)
            if not a.loop or a.once: break
            slept = 0
            while slept < a.loop:
                if os.path.exists(STOP_PATH): break
                time.sleep(min(5, a.loop - slept)); slept += 5
            if os.path.exists(STOP_PATH):
                print(json.dumps({"stopped": "STOP file present"}), flush=True); break
    except KeyboardInterrupt:
        print(json.dumps({"stopped": "Ctrl-C"}), flush=True)
    finally:
        release_lock()

if __name__ == "__main__":
    main()
