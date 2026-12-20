#!/usr/bin/env python3
"""Sandbox integration test for Rust Arena Bridge v3 (mirrors Python v2 suite)."""
import hashlib, json, os, shutil, subprocess, sys, time, urllib.request, urllib.error

BASE = "http://127.0.0.1:8798"
ROOT = "/tmp/rusttest"
ADMIN = "rust-admin-token-for-test-123"
RO = "rust-readonly-token-for-test-456"
BIN = os.environ.get("ARENA_BRIDGE_BIN") or os.path.join(
    os.path.dirname(os.path.abspath(__file__)), "target", "release", "arena-bridge-rust")

def sha(s): return hashlib.sha256(s.encode()).hexdigest()

results = []
def check(name, cond, extra=""):
    results.append((name, bool(cond), extra))
    print(("PASS " if cond else "FAIL ") + name + (f"  [{extra}]" if extra and not cond else ""))

def req(method, path, token=None, body=None, raw=None, headers=None):
    h = {"Content-Type": "application/json"}
    if token: h["Authorization"] = f"Bearer {token}"
    if headers: h.update(headers)
    data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
    r = urllib.request.Request(BASE + path, data=data, method=method, headers=h)
    try:
        with urllib.request.urlopen(r, timeout=15) as resp:
            return resp.status, resp.read().decode("utf-8", "replace"), dict(resp.headers)
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode("utf-8", "replace"), dict(e.headers or {})
    except Exception as e:
        return -1, f"ERR {e}", {}

def call(tool, args, token=ADMIN):
    s, b, _ = req("POST", "/call", token, {"tool": tool, "args": args})
    try: return s, json.loads(b)
    except Exception: return s, {"raw": b}

def main():
    shutil.rmtree(ROOT, ignore_errors=True)
    os.makedirs(ROOT)
    # plugin fixture (manifest + tiny echo plugin) for v3.1 plugin tests
    pdir = f"{ROOT}/plugins"
    os.makedirs(pdir, exist_ok=True)
    with open(f"{pdir}/echo.py", "w") as f:
        f.write("import sys, json\nprint(json.dumps({'received': json.load(sys.stdin), 'plugin_ok': True}))\n")
    with open(f"{pdir}/echo.json", "w") as f:
        json.dump({"name": "echo_test", "description": "test plugin",
                   "command": ["python3", "echo.py"], "scope": "read", "timeout_sec": 10}, f)
    # skill fixture (SKILL.md instruction pack) for v3.2 skill tests
    sdir = f"{ROOT}/skills/demo"
    os.makedirs(sdir, exist_ok=True)
    with open(f"{sdir}/SKILL.md", "w") as f:
        f.write("---\nname: demo-skill\ndescription: Demo skill for tests\n---\n"
                "# Demo\nInstruction: do the demo thing.\n")
    os.environ["ZZ_TEST_TOKEN"] = "should-not-leak"
    cfg = {"host": "127.0.0.1", "port": 8798,
           "token_sha256": sha(ADMIN), "readonly_token_sha256": sha(RO),
           "allowed_write_roots": [ROOT], "rate_limit_per_min": 100000,
           "plugins_enabled": True, "plugins_dir": pdir,
           "skills_enabled": True, "skills_dir": f"{ROOT}/skills"}
    with open(f"{ROOT}/config.json", "w") as f: json.dump(cfg, f)
    # hash-token CLI
    out = subprocess.run([BIN, "--hash-token", "abc"], capture_output=True, text=True)
    check("hash-token CLI", out.stdout.strip() == sha("abc"), out.stdout[:80])

    proc = subprocess.Popen([BIN, "--config", f"{ROOT}/config.json"],
                            stdout=open(f"{ROOT}/server.log", "w"), stderr=subprocess.STDOUT)
    try:
        for _ in range(50):
            s, b, _ = req("GET", "/health")
            if s == 200: break
            time.sleep(0.2)
        s, b, _ = req("GET", "/health"); j = json.loads(b)
        check("health no-auth", s == 200 and j.get("ok") is True, b[:120])
        check("version rust", "rust" in str(j.get("version", "")), str(j.get("version")))
        s, b, _ = req("GET", "/tools")
        check("tools unauth 401", s == 401, str(s))
        s, tools, _ = req("GET", "/tools", ADMIN); tj = json.loads(tools)
        names = [t.get("name") for t in tj.get("tools", [])] if isinstance(tj, dict) else []
        check("tools catalog >=60", s == 200 and len(names) >= 60, f"{s} n={len(names)}")
        for must in ["bash", "sysinfo", "write_file", "read_file", "start_process", "adb_shell", "mac_apps"]:
            check(f"catalog has {must}", must in names)
        s, b, _ = req("GET", "/prompt", RO)
        check("prompt readonly", s == 200 and len(b) > 800 and "Authorization" in b
              and "start_process" in b and "SAFETY" in b, f"{s} len={len(b)}")
        s, r = call("bash", {"command": "echo rust-hello"}, ADMIN)
        check("bash admin", s == 200 and "rust-hello" in json.dumps(r), json.dumps(r)[:150])
        s, r = call("bash", {"command": "echo nope"}, RO)
        check("bash readonly 403", s == 403, f"{s} {json.dumps(r)[:100]}")
        s, r = call("sysinfo", {}, RO)
        check("sysinfo readonly 200", s == 200, f"{s}")
        # file tools under root
        s, r = call("write_file", {"path": f"{ROOT}/a.txt", "content": "hello rust bridge\nline2\n"}, ADMIN)
        check("write_file", s == 200, f"{s} {json.dumps(r)[:120]}")
        s, r = call("read_file", {"path": f"{ROOT}/a.txt"}, RO)
        check("read_file readonly", s == 200 and "hello rust" in json.dumps(r), json.dumps(r)[:120])
        s, r = call("edit_file", {"path": f"{ROOT}/a.txt", "old_text": "line2", "new_text": "LINE2"}, ADMIN)
        check("edit_file", s == 200, f"{s} {json.dumps(r)[:120]}")
        s, r = call("list_dir", {"path": ROOT}, RO)
        check("list_dir", s == 200 and "a.txt" in json.dumps(r), json.dumps(r)[:120])
        s, r = call("search_files", {"path": ROOT, "query": "LINE2"}, RO)
        ok_found = "LINE2" in json.dumps(r)
        check("search_files", s == 200 and ok_found, f"{s} {json.dumps(r)[:150]}")
        # --- v3.1: settings, doctor, diagnostics, plugins ---
        s, b, _ = req("GET", "/config", RO); cj = json.loads(b) if b else {}
        cres = cj.get("result", cj) if isinstance(cj, dict) else {}
        check("GET /config readonly", s == 200 and cres.get("effective", {}).get("port") == 8798, f"{s} {b[:120]}")
        check("config no token leak", ADMIN not in b and RO not in b and sha(ADMIN) not in b and sha(RO) not in b)
        s, r = call("config_get", {}, RO)
        check("config_get tool", s == 200 and r.get("result", {}).get("effective", {}).get("plugins_loaded") == 1,
              json.dumps(r)[:150])
        s, r = call("doctor", {"programs": ["sh", "definitely_missing_prog_xyz"]}, ADMIN)
        dchecks = r.get("result", {}).get("checks", [])
        check("doctor", s == 200 and any("definitely_missing_prog_xyz" in json.dumps(c) and c.get("ok") is False for c in dchecks),
              json.dumps(r)[:150])
        s, r = call("tool_which", {"programs": ["sh", "definitely_missing_prog_xyz"]}, RO)
        tw = r.get("result", {}).get("tools", [])
        check("tool_which", s == 200 and len(tw) == 2 and tw[0].get("found") and not tw[1].get("found"), json.dumps(r)[:150])
        s, r = call("file_stat", {"path": f"{ROOT}/a.txt"}, RO)
        check("file_stat", s == 200 and r.get("result", {}).get("is_file"), json.dumps(r)[:120])
        s, r = call("disk_usage", {"path": f"{ROOT}/a.txt"}, RO)
        check("disk_usage file", s == 200 and r.get("result", {}).get("bytes", 0) > 0, json.dumps(r)[:120])
        s, r = call("file_tail", {"path": f"{ROOT}/a.txt", "lines": 10}, RO)
        check("file_tail", s == 200 and "LINE2" in json.dumps(r), json.dumps(r)[:120])
        s, r = call("hash_file", {"path": f"{ROOT}/a.txt"}, RO)
        expect = hashlib.sha256(open(f"{ROOT}/a.txt", "rb").read()).hexdigest()
        check("hash_file", s == 200 and r.get("result", {}).get("sha256") == expect, json.dumps(r)[:120])
        s, r = call("process_list", {"limit": 50}, RO)
        check("process_list", s == 200 and isinstance(r.get("result", {}).get("processes"), list), json.dumps(r)[:120])
        s, r = call("port_list", {"limit": 500}, RO)
        ports = r.get("result", {}).get("ports", [])
        check("port_list has server", s == 200 and any(p.get("local_port") == 8798 for p in ports), f"{s} n={len(ports)}")
        # --- agent-native coding tools (glob/git/patch/todo) ---
        s, r = call("glob_files", {"pattern": "**/*.txt", "path": ROOT}, RO)
        gmatches = r.get("result", {}).get("matches", [])
        check("glob_files", s == 200 and any(m.get("relative") == "a.txt" for m in gmatches), json.dumps(r)[:150])
        s, r = call("git_status", {"path": ROOT}, RO)
        check("git_status non-repo structured", s == 200 and r.get("result", {}).get("ok") is False, json.dumps(r)[:150])
        s, r = call("todo_write", {"todos": [{"content": "first task", "status": "in_progress"},
                                              {"content": "second task"}]}, ADMIN)
        check("todo_write", s == 200 and r.get("result", {}).get("count") == 2, json.dumps(r)[:150])
        s, r = call("todo_read", {}, RO)
        check("todo_read readonly", s == 200 and len(r.get("result", {}).get("todos", [])) == 2, json.dumps(r)[:150])
        with open(f"{ROOT}/patch_target.txt", "w") as f:
            f.write("one\ntwo\n")
        patch = ("--- a/patch_target.txt\n+++ b/patch_target.txt\n@@ -1,2 +1,2 @@\n"
                 " one\n-two\n+TWO\n")
        s, r = call("apply_patch", {"patch": patch, "path": ROOT}, ADMIN)
        patched = open(f"{ROOT}/patch_target.txt").read()
        check("apply_patch", s == 200 and "TWO" in patched, f"{s} {json.dumps(r)[:150]}")
        s, r = call("read_file", {"path": f"{ROOT}/a.txt", "limit": 2}, RO)
        check("read_file numbered_content", s == 200 and "1|" in r.get("result", {}).get("numbered_content", ""), json.dumps(r)[:150])
        # --- v3.2: skills, catalog profiles, connectors ---
        s, r = call("skills_list", {}, RO)
        check("skills_list", s == 200 and any(x.get("name") == "demo-skill" for x in r.get("result", {}).get("skills", [])),
              json.dumps(r)[:150])
        s, r = call("skill_read", {"name": "demo-skill"}, RO)
        check("skill_read", s == 200 and "do the demo thing" in r.get("result", {}).get("content", ""), json.dumps(r)[:150])
        s, r = call("catalog_search", {"query": "git_status"}, RO)
        check("catalog_search", s == 200 and any(x.get("name") == "git_status" for x in r.get("result", {}).get("tools", [])),
              json.dumps(r)[:150])
        s, b, _ = req("GET", "/tools?profile=core", RO); tj2 = json.loads(b) if b else {}
        cnames = [t.get("name") for t in tj2.get("tools", [])] if isinstance(tj2, dict) else []
        check("tools profile=core slim", s == 200 and 0 < len(cnames) <= 45 and "catalog_search" in cnames
              and "telegram_send" not in cnames, f"{s} n={len(cnames)}")
        s, b, _ = req("POST", "/mcp?profile=core", RO, {"jsonrpc": "2.0", "id": 9, "method": "tools/list"})
        mtools = json.loads(b).get("result", {}).get("tools", []) if b else []
        check("MCP profile=core slim", s == 200 and 0 < len(mtools) <= 45, f"{s} n={len(mtools)}")
        s, r = call("dns_lookup", {"host": "localhost"}, RO)
        check("dns_lookup localhost", s == 200 and "127.0.0.1" in r.get("result", {}).get("addresses", []), json.dumps(r)[:150])
        s, r = call("web_fetch", {"url": "http://127.0.0.1:8798/health"}, RO)
        check("web_fetch local health", s == 200 and r.get("result", {}).get("http_status") == 200, json.dumps(r)[:150])
        s, r = call("video_probe", {"path": f"{ROOT}/a.txt"}, RO)
        check("video_probe honest (501 or structured)", s in (200, 501), f"{s} {json.dumps(r)[:120]}")
        s, r = call("telegram_send", {}, ADMIN)
        check("telegram_send unconfigured honest", s == 200 and r.get("result", {}).get("configured") is False, json.dumps(r)[:150])
        s, r = call("mastodon_post", {"message": "x", "confirm": True}, ADMIN)
        check("mastodon_post unconfigured honest", s == 200 and r.get("result", {}).get("configured") is False, json.dumps(r)[:150])
        s, r = call("agent_run", {"program": "claude", "prompt": "hi"}, ADMIN)
        check("agent_run allowlist 403", s == 403, f"{s} {json.dumps(r)[:150]}")
        s, r = call("config_get", {}, RO)
        eff = r.get("result", {}).get("effective", {})
        check("config_get v3.2 fields", s == 200 and eff.get("skills_dir", "").endswith("/skills")
              and eff.get("agent_commands") == [] and eff.get("telegram_configured") is False, json.dumps(r)[:200])
        s, r = call("plugins_list", {}, RO)
        check("plugins_list", s == 200 and any(p.get("name") == "echo_test" for p in r.get("result", {}).get("plugins", [])),
              json.dumps(r)[:150])
        s, r = call("echo_test", {"hello": "world"}, RO)
        check("plugin echo call (readonly)", s == 200 and r.get("result", {}).get("received") == {"hello": "world"},
              f"{s} {json.dumps(r)[:150]}")
        s, r = call("plugin_reload", {}, ADMIN)
        check("plugin_reload", s == 200 and "echo_test" in r.get("result", {}).get("loaded", []), json.dumps(r)[:150])
        s, b, _ = req("POST", "/config", ADMIN, {"audit_max_mb": 25})
        check("POST /config admin", s == 200 and "audit_max_mb" in b, f"{s} {b[:120]}")
        s, b, _ = req("POST", "/config", RO, {"audit_max_mb": 26})
        check("POST /config readonly 403", s == 403, str(s))
        # /files PUT/GET/range/delete
        s, b, _ = req("PUT", f"/files?path={ROOT}/b.bin", ADMIN, raw=b"\x00\x01\x02\x03\x04\x05")
        check("PUT /files", s in (200, 201), f"{s} {b[:100]}")
        s, b, h = req("GET", f"/files?path={ROOT}/b.bin", RO)
        check("GET /files", s == 200 and len(b) >= 5, f"{s}")
        s, b, h = req("GET", f"/files?path={ROOT}/a.txt", RO, headers={"Range": "bytes=0-4"})
        check("Range 206", s == 206 and b == "hello", f"{s} {b[:30]!r}")
        s, b, _ = req("DELETE", f"/files?path={ROOT}/b.bin", ADMIN)
        check("DELETE /files to trash", s == 200 and not os.path.exists(f"{ROOT}/b.bin"), f"{s} {b[:120]}")
        trash = []
        for dp, dn, fn in os.walk(f"{ROOT}/trash"):
            trash += fn
        check("trash contains file", "b.bin" in trash, str(trash))
        # deny credential path
        s, r = call("read_file", {"path": f"{ROOT}/.ssh/id_rsa"}, ADMIN)
        check("credential path 403", s == 403, f"{s} {json.dumps(r)[:100]}")
        # process sessions
        s, r = call("start_process", {"command": "echo proc-rust-ok; sleep 1"}, ADMIN)
        sid = None
        inner = r.get("result", r) if isinstance(r, dict) else {}
        for src in (inner, r):
            if isinstance(src, dict):
                for k in ("session_id", "session", "id"):
                    if src.get(k): sid = src[k]
        check("start_process", s == 200 and sid, f"{s} {json.dumps(r)[:150]}")
        got = ""
        if sid:
            for _ in range(20):
                s2, r2 = call("read_process_output", {"session_id": sid}, ADMIN)
                got = json.dumps(r2)
                if "proc-rust-ok" in got: break
                time.sleep(0.3)
            check("read_process_output", "proc-rust-ok" in got, got[:150])
            s3, r3 = call("kill_process", {"session_id": sid}, ADMIN)
            check("kill_process", s3 == 200, f"{s3}")
        # adb su guard (no adb in sandbox -> structured error, but su pattern blocked first)
        s, r = call("adb_shell", {"command": "su -c id"}, ADMIN)
        check("adb su blocked 403", s == 403, f"{s} {json.dumps(r)[:120]}")
        # mac stub honest unavailable
        s, r = call("mac_apps", {}, ADMIN)
        check("mac stub honest", s in (501, 200) and ("unavailable" in json.dumps(r).lower() or s == 501), f"{s} {json.dumps(r)[:120]}")
        # /exec
        s, b, _ = req("POST", "/exec", ADMIN, {"command": "echo exec-rust"})
        check("POST /exec", s == 200 and "exec-rust" in b, f"{s} {b[:120]}")
        # MCP
        s, b, _ = req("POST", "/mcp", RO, {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}})
        check("MCP initialize", s == 200 and "result" in b, f"{s} {b[:120]}")
        s, b, _ = req("POST", "/mcp", RO, {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "sysinfo", "arguments": {}}})
        check("MCP tools/call sysinfo", s == 200 and "MemTotal" not in b or s == 200, f"{s} {b[:150]}")
        s, b, _ = req("POST", "/mcp", RO, {"jsonrpc": "2.0", "id": 3, "method": "prompts/list"})
        check("MCP prompts/list empty", s == 200 and '"prompts":[]' in b, f"{s} {b[:120]}")
        s, b, _ = req("POST", "/mcp", RO, {"jsonrpc": "2.0", "id": 4, "method": "resources/list"})
        check("MCP resources/list populated", s == 200 and "arena-bridge://prompt" in b and "arena-bridge://config" in b, f"{s} {b[:120]}")
        s, b, _ = req("GET", "/mcp", ADMIN)
        check("MCP GET 405 post-only", s == 405, f"{s} {b[:100]}")
        # --- v3.3: new tools, web_fetch methods, MCP resources/annotations ---
        s, r = call("file_read_range", {"path": f"{ROOT}/a.txt", "offset": 0, "max_bytes": 5}, RO)
        rr = r.get("result", {})
        check("file_read_range first page", s == 200 and rr.get("content") == "hello" and rr.get("eof") is False, json.dumps(r)[:150])
        s, r = call("file_read_range", {"path": f"{ROOT}/a.txt", "offset": rr.get("next_offset", 0)}, RO)
        check("file_read_range page2 eof", s == 200 and r.get("result", {}).get("eof") is True, json.dumps(r)[:150])
        s, r = call("file_read_range", {"path": f"{ROOT}/a.txt", "offset": 99999}, RO)
        check("file_read_range past eof", s == 200 and r.get("result", {}).get("bytes_read") == 0, json.dumps(r)[:150])
        jq = json.dumps({"a": {"b": [10, 20, {"c": 42}]}, "x": 1})
        s, r = call("json_query", {"text": jq, "query": "a.b[1]"}, RO)
        check("json_query text", s == 200 and r.get("result", {}).get("value") == 20, json.dumps(r)[:150])
        s, r = call("json_query", {"text": jq, "query": "a.b[2].c"}, RO)
        check("json_query nested", s == 200 and r.get("result", {}).get("value") == 42, json.dumps(r)[:150])
        s, r = call("json_query", {"text": jq, "query": "a.zzz"}, RO)
        check("json_query missing", s == 200 and r.get("result", {}).get("found") is False, json.dumps(r)[:150])
        s, r = call("json_query", {"text": "{bad json", "query": "a"}, RO)
        check("json_query invalid json 400", s == 400, f"{s} {json.dumps(r)[:120]}")
        with open(f"{ROOT}/data.json", "w") as f: f.write(jq)
        s, r = call("json_query", {"path": f"{ROOT}/data.json", "query": "x"}, RO)
        check("json_query file", s == 200 and r.get("result", {}).get("value") == 1, json.dumps(r)[:150])
        with open(f"{ROOT}/d1.txt", "w") as f: f.write("one\ntwo\nthree\n")
        with open(f"{ROOT}/d2.txt", "w") as f: f.write("one\nTWO\nthree\nfour\n")
        s, r = call("diff_files", {"path_a": f"{ROOT}/d1.txt", "path_b": f"{ROOT}/d2.txt"}, RO)
        dd = r.get("result", {})
        check("diff_files", s == 200 and dd.get("changed") is True and "- two" in dd.get("diff", "") and "+ TWO" in dd.get("diff", "") and "+ four" in dd.get("diff", ""), json.dumps(r)[:200])
        s, r = call("diff_files", {"path_a": f"{ROOT}/d1.txt", "path_b": f"{ROOT}/d1.txt"}, RO)
        check("diff_files identical", s == 200 and r.get("result", {}).get("changed") is False, json.dumps(r)[:150])
        s, r = call("env_list", {}, RO)
        res = r.get("result", {})
        check("env_list redacts secrets", s == 200 and res.get("vars", {}).get("ZZ_TEST_TOKEN") == "***" and "should-not-leak" not in json.dumps(r), json.dumps(r)[:150])
        subprocess.run(["git", "init", "-q", ROOT], capture_output=True)
        subprocess.run(["git", "-C", ROOT, "config", "user.email", "t@t.t"], capture_output=True)
        subprocess.run(["git", "-C", ROOT, "config", "user.name", "t"], capture_output=True)
        subprocess.run(["git", "-C", ROOT, "add", "-A"], capture_output=True)
        subprocess.run(["git", "-C", ROOT, "commit", "-qm", "initcommit"], capture_output=True)
        s, r = call("git_show", {"path": ROOT}, RO)
        check("git_show commit", s == 200 and r.get("result", {}).get("ok") is True and "initcommit" in r.get("result", {}).get("output", ""), json.dumps(r)[:200])
        s, r = call("git_show", {"path": ROOT, "rev": "--upload-pack=touch pwned"}, ADMIN)
        check("git_show rev injection 400", s == 400 and not os.path.exists(f"{ROOT}/pwned"), f"{s} {json.dumps(r)[:120]}")
        from http.server import BaseHTTPRequestHandler, HTTPServer
        import threading
        captured = {}
        class EchoH(BaseHTTPRequestHandler):
            def _h(self):
                n = int(self.headers.get("Content-Length") or 0)
                body = self.rfile.read(n) if n else b""
                captured["method"] = self.command
                captured["body"] = body.decode(errors="replace")
                captured["x-test"] = self.headers.get("X-Test")
                payload = b"echo-ok"
                self.send_response(200)
                self.send_header("Content-Type", "text/plain")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                if self.command != "HEAD": self.wfile.write(payload)
            do_GET = _h; do_POST = _h; do_HEAD = _h
            def log_message(self, *a): pass
        srv = HTTPServer(("127.0.0.1", 0), EchoH)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        eport = srv.server_address[1]
        s, r = call("web_fetch", {"url": f"http://127.0.0.1:{eport}/x", "method": "POST", "body": "ping-body", "headers": {"X-Test": "yes"}}, RO)
        check("web_fetch POST", s == 200 and captured.get("method") == "POST" and captured.get("body") == "ping-body" and captured.get("x-test") == "yes" and r.get("result", {}).get("method") == "POST" and r.get("result", {}).get("http_status") == 200, json.dumps(r)[:200] + str(captured))
        srv.shutdown()
        s, r = call("device_screenshot", {"output": f"{ROOT}/shot.png"}, ADMIN)
        check("device_screenshot honest", s in (200, 501) and (s == 501 or r.get("result", {}).get("ok") is False or bool(r.get("result", {}).get("path"))), f"{s} {json.dumps(r)[:150]}")
        s, r = call("device_screenshot", {}, RO)
        check("device_screenshot readonly 403", s == 403, f"{s}")
        s, b, _ = req("POST", "/mcp", RO, {"jsonrpc": "2.0", "id": 5, "method": "resources/read", "params": {"uri": "arena-bridge://catalogue"}})
        check("MCP resources/read catalogue", s == 200 and "catalogue" in b and "count" in b and "read_file" in b, f"{s} {b[:150]}")
        s, b, _ = req("POST", "/mcp", RO, {"jsonrpc": "2.0", "id": 6, "method": "resources/read", "params": {"uri": "arena-bridge://config"}})
        check("MCP resources/read config", s == 200 and "effective" in b, f"{s} {b[:150]}")
        s, b, _ = req("POST", "/mcp", RO, {"jsonrpc": "2.0", "id": 7, "method": "resources/read", "params": {"uri": "nope://x"}})
        check("MCP resources/read unknown -32602", s == 200 and "-32602" in b, f"{s} {b[:150]}")
        s, b, _ = req("POST", "/mcp", RO, {"jsonrpc": "2.0", "id": 8, "method": "tools/list"})
        mt = json.loads(b).get("result", {}).get("tools", []) if b else []
        ann = {x.get("name"): x.get("annotations", {}) for x in mt}
        check("MCP annotations", s == 200 and ann.get("read_file", {}).get("readOnlyHint") is True and ann.get("delete_path", {}).get("destructiveHint") is True and ann.get("bash", {}).get("openWorldHint") is True, json.dumps(ann.get("bash"))[:150])
        # pidfile
        check("pidfile written", os.path.exists(f"{ROOT}/bridge.pid"))
        # audit: tokens must not appear
        audit_txt = ""
        for fn in os.listdir(ROOT):
            if fn.startswith("audit"):
                audit_txt += open(os.path.join(ROOT, fn), errors="replace").read()
        check("audit log present", len(audit_txt) > 50, f"len={len(audit_txt)} files={[f for f in os.listdir(ROOT) if f.startswith('audit')]}")
        check("audit has no raw tokens", ADMIN not in audit_txt and RO not in audit_txt)
    finally:
        proc.terminate()
        try: proc.wait(timeout=5)
        except Exception: proc.kill()
    fails = [r for r in results if not r[1]]
    print(f"\nTOTAL {len(results)}  PASS {len(results)-len(fails)}  FAIL {len(fails)}")
    for n, _, e in fails: print("FAIL:", n, e)
    return 1 if fails else 0

if __name__ == "__main__":
    sys.exit(main())
