# Arena Bridge (Rust)

[![CI](https://github.com/sanhlaaung006-prog/arena-bridge-rust/actions/workflows/ci.yml/badge.svg)](https://github.com/sanhlaaung006-prog/arena-bridge-rust/actions/workflows/ci.yml)

A tiny, fast, single-binary **HTTP + MCP bridge** (Rust, `tiny_http` only)
that lets an AI agent safely operate the host it runs on — files, shell,
background processes, git, settings, plugins, skills, connectors, and ADB
where the host provides it.

Current version: **3.2.0-rust.1** — 96 built-in tools, skills system,
web/OSINT/media/social connectors, and MCP catalogue profiles for
catalog-limited clients.

Built Android/Termux-first: it runs happily on a phone using ~4 MB of RAM.
Plain Linux and macOS work too. No runtime dependencies — one binary, ~1–2 MB.

## Highlights

- **96 built-in tools** (`GET /tools` is the source of truth) plus **plugins**
- **Native agent capabilities** built into the bridge itself: `glob_files`,
  `git_status`/`git_diff`/`git_log`, `apply_patch` (check-then-apply),
  `todo_write`/`todo_read`, numbered `read_file`, background processes
- **Skills**: operator-installed instruction packs (`SKILL.md`) an agent
  loads on demand — [`docs/SKILLS.md`](docs/SKILLS.md)
- **Connectors**: web fetch, DNS/WHOIS/SSL lookups, ffmpeg media tools,
  Telegram/Mastodon posting (off until configured, confirm-gated), and an
  allowlisted sub-agent runner — [`docs/CONNECTORS.md`](docs/CONNECTORS.md)
- **Plugins**: drop a JSON manifest + command into the plugins dir and it
  becomes a live tool — [`docs/PLUGINS.md`](docs/PLUGINS.md)
- **MCP server** for any MCP-capable host (`POST /mcp`), with
  `?profile=core` / `?groups=…` catalogue selection so clients that cap
  how many tools the model may see still get a useful set —
  [`docs/MCP.md`](docs/MCP.md)
- **Settings API**: `GET/POST /config` + `config_get`/`config_set` tools,
  always redacted — [`docs/CONFIGURATION.md`](docs/CONFIGURATION.md)
- **Agent prompt endpoint**: `GET /prompt` returns a complete briefing an
  agent can work from — mirrored in [`docs/AGENT_PROMPT.md`](docs/AGENT_PROMPT.md)
- **Diagnostics**: `doctor`, `tool_which`, `sysinfo`, `process_list`,
  `port_list`, `disk_usage`, `file_stat`, `file_tail`, `hash_file`
- **Safety built in**: token scopes (admin / read-only), credential-path
  and system-path denial, write-root confinement, `su`/`sudo`/sysfs-write
  blocking, reversible trash instead of deletion, redacted audit log,
  rate limiting, RPC body/output caps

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
To bring your own token instead:

```bash
./target/release/arena-bridge-rust --hash-token 'choose-a-long-random-token'
# paste the hash into config.json as token_sha256
# …or skip the file entirely for one run:
BRIDGE_TOKEN='choose-a-long-random-token' ./target/release/arena-bridge-rust
# read-only token (only "read"-scope tools):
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

## REST API at a glance

| Endpoint | Auth | Purpose |
|---|---|---|
| `GET /health` | none | version, pid, uptime, audit count |
| `GET /tools` | token | full tool catalogue (`?profile=core`, `?groups=a,b` filter it) |
| `GET /prompt` | token | canonical agent briefing (plain text) |
| `GET /config` / `POST /config` | token / admin | live settings, redacted; POST applies on restart |
| `POST /call` | token | `{"tool": "...", "args": {...}}` → tool result (scopes enforced) |
| `POST /mcp` | token | MCP JSON-RPC (`initialize`, `tools/list`, `tools/call`) |
| `GET/PUT /files?path=…` | token / admin | raw file download / upload |

## Tool catalogue (96 built-ins)

`GET /tools` is always the source of truth. Grouped summary:

| Group | Count | Examples |
|---|---|---|
| files-diagnostics | 28 | `read_file`, `write_file`, `edit_file`, `search_files`, `file_put`/`file_get`, `sysinfo`, `doctor`, `process_list`, `port_list`, `adb_*`, `wake_lock` |
| exec | 6 | `bash`, `start_process`, `read_process_output`, `write_process`, `kill_process`, `list_processes` |
| code | 5 | `glob_files`, `git_status`, `git_diff`, `git_log`, `apply_patch` |
| agent | 9 | `config_get`/`config_set`, `todo_write`/`todo_read`, `skills_list`/`skill_read`, `plugins_list`/`plugin_reload`, `catalog_search` |
| connectors | 11 | `web_fetch`, `open_url`, `dns_lookup`, `whois_lookup`, `ssl_cert_info`, `video_probe`, `video_thumbnail`, `media_convert`, `telegram_send`, `mastodon_post`, `agent_run` |
| desktop-stubs | 37 | `chrome_*`, `mac_*` — honestly report unavailable when no desktop driver is present |

Folder/file tools are path-guarded (credential and system paths denied,
writes confined to `allowed_write_roots` when set); `delete_path` moves
files to a reversible trash instead of unlinking them.

### Catalogue profiles (for tool-capping clients)

Some MCP clients cap how many tools the model may see (by count or by
characters) and silently truncate a long catalogue by position. The bridge
therefore supports named selections — the full catalogue stays the default:

```bash
curl -s -H "Authorization: Bearer $TOKEN" 'http://127.0.0.1:8788/tools?profile=core'
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' \
  'http://127.0.0.1:8788/mcp?profile=core&groups=connectors'
```

- `profile=core` — a 38-tool everyday set (files, shell, processes, git,
  todos, skills, web/media basics, config, `catalog_search`)
- `groups=code,exec,connectors` — any comma list of `code`, `exec`,
  `agent`, `connectors`, `desktop-stubs`, `files-diagnostics`
- `catalog_search` tool — discover the rest by name/description from
  inside a capped session; calls to tools outside the selection still work

## MCP — for any MCP-capable agent host

The bridge is an MCP Streamable-HTTP server at `POST /mcp`: `tools/list`
exposes tools with input schemas, and `initialize` returns the
agent-prompt `instructions`. Point any MCP host (Arena-style agents,
coding assistants, custom SDK agents) at it with an HTTP server entry and
the `Authorization: Bearer …` header. Generic config, token guidance, and
the profile selection are documented in [`docs/MCP.md`](docs/MCP.md).

## Skills in 30 seconds

```bash
mkdir -p ~/.arena-bridge-v2/skills
cp -r examples/skills/* ~/.arena-bridge-v2/skills/
```

Then `skills_list` shows the packs and `skill_read` loads one
(`git-workflow`, `web-research`, `video-editing`,
`social-and-osint-safety` ship as examples). Full format and safety notes:
[`docs/SKILLS.md`](docs/SKILLS.md).

## Connectors in 30 seconds

Built-in connectors are ordinary tools with ordinary scopes; each reports
an honest `not configured` / `501` when its CLI or config is missing
instead of failing obscurely. Social posting is off until you add tokens
to the config (mode `0600`) and every post needs `"confirm": true`.
`agent_run` is deny-by-default behind the `agent_commands` allowlist.
Any other CLI can be wrapped as a plugin connector (a knowingly
unofficial `yt-dlp` example ships in `examples/connectors/`).
Full table and rules of the road: [`docs/CONNECTORS.md`](docs/CONNECTORS.md).

## Plugins in 30 seconds

```bash
mkdir -p ~/.arena-bridge-v2/plugins
cp examples/plugins/echo.json examples/plugins/echo.py ~/.arena-bridge-v2/plugins/
```

Call `plugin_reload`, then `echo_test` appears in `GET /tools` and over
MCP. Full contract (manifest fields, stdin/env IO, scopes, security) in
[`docs/PLUGINS.md`](docs/PLUGINS.md).

## Agent prompt

`GET /prompt` returns the canonical agent briefing: discovery order, auth
and scopes, calling patterns, long-running-process rules, safety hard
limits, error meanings, and copy-paste examples (curl + Python + MCP).
Point your agent at it, or paste [`docs/AGENT_PROMPT.md`](docs/AGENT_PROMPT.md)
into its system prompt.

## Android / Termux — the simple way

One paste in Termux does everything: installs the packages, downloads
and builds the bridge, creates the config and both tokens, installs
into `~/.arena-bridge-rust`, starts bridge + tunnel, verifies it, and
prints one **guide block** (public URL + admin token + agent
instructions) for you to copy-paste into your agent:

```bash
curl -fsSL https://raw.githubusercontent.com/sanhlaaung006-prog/arena-bridge-rust/main/install-phone.sh | bash
```

Then paste the whole block to your agent. It connects, reads
`GET /prompt`, checks `doctor`/`config_get`, and from then on you just
describe what you want in plain words ("let it write only in
Downloads", "turn on the git-workflow skill", "show me your settings")
and it configures this phone itself with the bridge's config tools.
Re-print the guide anytime with
`bash ~/.arena-bridge-rust/show-guide.sh`. The block contains your
admin token — paste it only into your own agent's chat, never publicly.

The manual equivalent (what the one-liner does for you):

```bash
pkg install git rust cloudflared curl python
git clone https://github.com/sanhlaaung006-prog/arena-bridge-rust.git ~/arena-bridge
cd ~/arena-bridge && bash install-phone.sh   # build, install, configure, start, guide
bash ~/.arena-bridge-rust/start-bridge.sh    # later starts (idempotent)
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

### Upgrading an existing install

From a checkout, on any host:

```bash
git pull --ff-only
cargo build --release
# restart the bridge (and tunnel) with your usual method
```

On the phone, re-run the installer one-liner from the Android
section above — it updates in place (build, self-test, backup +
install into `~/.arena-bridge-rust`, restart, verify version + tool
count, automatic rollback on failure; config, tokens and skills are
preserved) and prints a fresh guide block. From an existing clone,
`bash upgrade-phone.sh` does the same without the download step.

The upgrade script reads the admin token from
`~/.arena-bridge-v2/token.txt` on the device itself — the token is sent
nowhere. Restarting the tunnel changes the public URL; the new one is
printed at the end and saved to `~/.arena-bridge-v2/public-url.txt`.
Config and tokens are preserved; the previous binary is kept next to the
new one as `arena-bridge-rust.bak-<timestamp>` for manual rollback.

Low-memory phones: if the release build (LTO) runs out of memory, build
without it:

```bash
CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_OPT_LEVEL=2 cargo build --release
```

(`upgrade-phone.sh` retries this way automatically if the normal build fails.)

## Configuration

Copy `config.example.json` to your config path (default
`~/.arena-bridge-v2/config.json`, or pass `--config <path>`). Query live
settings with `GET /config` or the `config_get` tool; update with
`POST /config` / `config_set` (changes apply on restart; plugins reload
live). Token values and hashes are never returned — connector secrets
surface only as `telegram_configured` / `mastodon_configured` booleans.
Every key is documented in [`docs/CONFIGURATION.md`](docs/CONFIGURATION.md).

## Security model (short version)

- Tokens are hashed (SHA-256) in config; raw tokens live only in `0600`
  files and are redacted from API responses and the audit log.
- Scopes: admin token = everything; read-only token = `read`-scope tools
  only (enforced server-side, including over MCP).
- Writes confined to `allowed_write_roots` (when set); credential paths
  (`~/.ssh`, `~/.aws`, `.env`, …) and system prefixes are denied for reads
  and writes; `delete_path` moves to a reversible trash.
- `su`/`sudo`/`reboot`/sysfs-write patterns are blocked in `adb_shell`;
  the bridge never escalates privileges itself.
- Social connectors post only with config-provided credentials *and*
  per-call `"confirm": true`; `agent_run` executes only allowlisted
  programs; `web_fetch` caps download size and refuses URL userinfo.
- Plugins and skills are operator-installed code/text — install only what
  you trust (an `exec` plugin ≈ `bash`). The bridge never downloads or
  auto-installs either.

## Performance (measured on a mid-range Android phone)

| | Node bridge | Python bridge | This (Rust) |
|---|---|---|---|
| Bridge RSS | ~31 MB | ~31 MB | **~4 MB** |
| Local health RTT | 26–49 ms | 7–8 ms | **2.5–5.6 ms** |
| Runtime | Node.js | Python | **single binary** |

## Development

```bash
cargo build --release
python3 test_sandbox.py   # 75-check integration suite (boots its own instance)
```

CI builds and runs the same suite on every push/PR.

## Troubleshooting

- **Public URL stopped working** — quick tunnels die on tunnel restart:
  read the current one from `~/.arena-bridge-v2/public-url.txt`, or re-run
  `bash start-bridge.sh`.
- **Supervisor will not start** ("already running" pointing at itself) —
  delete the stale pidfile first: `rm -f ~/.arena-bridge-supervisor/supervisor.pid`,
  then start it again (a `start_process` session from the bridge itself is
  the proven way; plain backgrounding from a bridge `bash` call gets reaped).
- **MCP client shows only some tools** — connect with
  `/mcp?profile=core` (or `?groups=…`) and let the agent use
  `catalog_search` for the rest.
- **Connector says not configured** — that's by design: add its config keys
  (see `docs/CONFIGURATION.md`), install its CLI (e.g. `ffmpeg`, `curl`,
  `openssl`), then check `doctor`.
- **Build killed on the phone** — use the low-memory build above.

## Repository layout

```
src/main.rs                     the whole bridge (tools, HTTP, MCP, plugins engine)
config.example.json             annotated starter config
run.sh / install.sh             one-command runners
start-bridge.sh                 idempotent bridge + tunnel (+ supervisor) starter
install-phone.sh                one-paste Termux installer (deps → build → configure → start → guide)
show-guide.sh                   prints the copy-paste agent guide block (URL + tokens + instructions)
upgrade-phone.sh                on-device Android upgrade with backup/rollback
test_sandbox.py                 75-check integration suite
docs/                           CONFIGURATION / MCP / PLUGINS / SKILLS / CONNECTORS / AGENT_PROMPT
examples/plugins/               echo plugin example
examples/connectors/            yt-dlp unofficial-connector plugin example
examples/skills/                4 example SKILL.md packs
examples/supervisor/            optional Android watchdog (bridge + tunnel + ADB)
.github/workflows/ci.yml        build + integration tests
```

## License

MIT — see [LICENSE](LICENSE).
