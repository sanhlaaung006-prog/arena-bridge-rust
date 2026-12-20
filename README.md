# Arena Bridge (Rust)

[![CI](https://github.com/sanhlaaung006-prog/arena-bridge-rust/actions/workflows/ci.yml/badge.svg)](https://github.com/sanhlaaung006-prog/arena-bridge-rust/actions/workflows/ci.yml)

A tiny, fast, single-binary **HTTP + MCP bridge** that lets an AI agent safely
operate the host it runs on: files, shell, background processes, settings,
plugins, and ADB where the host provides it.

Built Android/Termux-first (it runs happily on a phone with ~4 MB of RAM
usage), but it's plain Rust + `tiny_http` — Linux and macOS work too.
No runtime dependencies: one static-ish binary, ~1–2 MB.

## Features

- **82 built-in tools plus plugins** (`GET /tools` is the source of truth) plus **plugins**
- **Plugins**: drop a JSON manifest + command into the plugins dir and it
  becomes a live tool — [`docs/PLUGINS.md`](docs/PLUGINS.md)
- **Agent prompt endpoint**: `GET /prompt` returns a complete briefing an
  agent can work from — mirrored in [`docs/AGENT_PROMPT.md`](docs/AGENT_PROMPT.md)
- **Settings API**: `GET/POST /config` and `config_get`/`config_set` tools,
  always redacted — [`docs/CONFIGURATION.md`](docs/CONFIGURATION.md)
- **Diagnostics**: `doctor`, `tool_which`, `sysinfo`, `process_list`,
  `port_list`, `disk_usage`, `file_stat`, `file_tail`, `hash_file`
- **Background processes** with cursor-based output polling
  (`start_process` → `read_process_output`)
- **Safety built in**: token scopes (admin / read-only), credential-path and
  system-path denial, write-root confinement, `su`/`sudo`/sysfs-write
  blocking, reversible trash instead of deletion, redacted audit log,
  rate limiting, RPC body/output caps
- **MCP**: `POST /mcp` JSON-RPC (`initialize`, `tools/list`, `tools/call`)

## Quick start

```bash
git clone https://github.com/sanhlaaung006-prog/arena-bridge-rust.git
cd arena-bridge-rust
./run.sh          # builds if needed, creates config + token on first run, serves (Ctrl+C stops)
```

…or install commands on your PATH and start it like a service:

```bash
./install.sh            # builds + installs `arena-bridge` and `start-rust-bridge`
start-rust-bridge       # one-command start, default config, foreground
```

Manual equivalent (what the scripts do for you):

```bash
cargo build --release
mkdir -p ~/.arena-bridge-v2
cp config.example.json ~/.arena-bridge-v2/config.json   # edit allowed_write_roots / port
./target/release/arena-bridge-rust --config ~/.arena-bridge-v2/config.json
```

On first run with an empty `token_sha256`, the bridge generates an admin
token and writes it to `token.txt` next to the config (mode `0600`).
Prefer your own token?

```bash
./target/release/arena-bridge-rust --hash-token 'choose-a-long-random-token'
# paste the hash into config.json as token_sha256
# …or skip the file entirely:
BRIDGE_TOKEN='choose-a-long-random-token' ./target/release/arena-bridge-rust
# read-only token (only "read" tools):
./target/release/arena-bridge-rust --config ~/.arena-bridge-v2/config.json --make-readonly-token
# → raw token lands in token_readonly.txt (0600)
```

Smoke test:

```bash
curl -s http://127.0.0.1:8788/health
TOKEN=$(cat ~/.arena-bridge-v2/token.txt)
curl -s -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8788/tools | head -c 600
curl -s -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8788/prompt
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"tool":"sysinfo","args":{}}' http://127.0.0.1:8788/call
```

### Remote access

Bind to `127.0.0.1` (default) and front it with a tunnel you control — the
bridge was designed for this:

```bash
cloudflared tunnel --url http://127.0.0.1:8788
```

`GET /health` is unauthenticated (version/pid/counts only); **everything
else requires `Authorization: Bearer <token>`**. Treat the token like a
password: header only, never in URLs, logs, or chat.

## Agent prompt

`GET /prompt` returns the canonical agent briefing: discovery order, auth
and scopes, calling patterns, long-running-process rules, safety hard
limits, error meanings, and copy-paste examples (curl + Python + MCP).
Point your agent at it, or paste [`docs/AGENT_PROMPT.md`](docs/AGENT_PROMPT.md)
into its system prompt.

## Plugins in 30 seconds

```bash
mkdir -p ~/.arena-bridge-v2/plugins
cp examples/plugins/echo.json examples/plugins/echo.py ~/.arena-bridge-v2/plugins/
```

Call `plugin_reload`, then `echo_test` appears in `GET /tools` and over MCP.
Full contract (manifest fields, stdin/env IO, scopes, security) in
[`docs/PLUGINS.md`](docs/PLUGINS.md).

## Android / Termux

```bash
pkg install rust cloudflared   # build tools + tunnel
git clone <this-repo> ~/.arena-bridge-rust
cd ~/.arena-bridge-rust && cargo build --release
bash start-bridge.sh          # bridge + tunnel (+ supervisor if installed)
```

`start-bridge.sh` is idempotent: it starts only what's down, fixes
`tunnel.pid`, writes the public URL to `~/.arena-bridge-v2/public-url.txt`,
and prints it. Expect the Cloudflare quick-tunnel URL to change whenever
the tunnel restarts.

Optional **supervisor** ([`examples/supervisor/`](examples/supervisor/)):
a small Python watchdog that holds a Termux wakelock, health-checks every
60 s, reconnects ADB, and restarts bridge/tunnel after repeated failures
(with thermal/RAM guards). `start-bridge.sh` auto-starts it when present
in `~/.arena-bridge-supervisor/`.

On MIUI/Xiaomi: set Termux battery to **Unrestricted** and lock it in
Recents, or Android will kill the bridge in the background.

## MCP — for any MCP-capable agent host

The bridge is an MCP Streamable-HTTP server at `POST /mcp`: `tools/list`
exposes every built-in tool plus plugins, and `initialize` returns the
agent-prompt `instructions`. Point any MCP host (Arena-style agents,
coding assistants, custom SDK agents) at it with an HTTP server entry and
the `Authorization: Bearer …` header — full guide, generic JSON config,
and read-only-token recommendations:
[`docs/MCP.md`](docs/MCP.md).

Native agent capabilities built into the bridge itself (no host-specific
client needed): `glob_files`, `git_status`/`git_diff`/`git_log`,
`apply_patch` (check-then-apply unified diffs), `todo_write`/`todo_read`
(persisted task lists), numbered `read_file` output, background processes.

Manual MCP check:

```bash
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}' \
  http://127.0.0.1:8788/mcp
```

## Development

```bash
cargo build --release
python3 test_sandbox.py   # 54-check integration suite (boots its own instance)
```

CI builds and runs the same suite on every push/PR.

## Performance (measured on a mid-range Android phone)

| | Node bridge | Python bridge | This (Rust) |
|---|---|---|---|
| Bridge RSS | ~31 MB | ~31 MB | **~4 MB** |
| Local health RTT | 26–49 ms | 7–8 ms | **2.5–5.6 ms** |
| Runtime | Node.js | Python | **single binary** |

## Security model (short version)

- Tokens are hashed (SHA-256) in config; raw tokens live only in `0600`
  files. Audit entries redact token-like fields.
- Scopes: admin token = everything; read-only token = `read`-scope tools only.
- Writes confined to `allowed_write_roots` (when set); credential paths and
  system prefixes are denied for reads and writes; `delete_path` moves to a
  reversible trash.
- `su`/`sudo`/`reboot`/sysfs-write patterns are blocked in `adb_shell`;
  the bridge never escalates privileges itself.
- Plugins are operator-installed code — install only what you trust
  (an `exec` plugin ≈ `bash`). See [`docs/PLUGINS.md`](docs/PLUGINS.md).

## License

MIT — see [LICENSE](LICENSE).
