# Arena Bridge (Rust)

[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-sanhlaaung006-prog-arena-bridge-rust-89ff7f65/badge.svg)](https://www.tensorblock.co/mcp/servers/github-sanhlaaung006-prog-arena-bridge-rust-89ff7f65)

[![CI](https://github.com/sanhlaaung006-prog/arena-bridge-rust/actions/workflows/ci.yml/badge.svg)](https://github.com/sanhlaaung006-prog/arena-bridge-rust/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)
[![Release](https://img.shields.io/github/v/release/sanhlaaung006-prog/arena-bridge-rust)](https://github.com/sanhlaaung006-prog/arena-bridge-rust/releases)

**In one sentence:** Arena Bridge is a small program you run on your own phone or computer so an AI agent can safely work on *your* device — its files, commands, code, media, and more.

Think of it like this: the agent (the robot) is in another room. The bridge is a door between the robot and your device. The door has a lock (a secret token), rules about what the robot may touch, and a notebook that records everything it does.

Current version: **3.3.0-rust.1** · 102 built-in tools · one small file · runs on a phone using about 4 MB of memory.

## The 30-second version

1. **Install it** — phone: one command below. Computer: `./run.sh`.
2. It prints a **guide block**: a copy-paste code block containing your private web address, your token (its password), and simple instructions for the agent.
3. **Paste that block into your agent's chat.** The agent connects itself.
4. Now just talk normally: *"show me what's in Downloads"*, *"only let it write in my school folder"*, *"make a thumbnail from this video"*. The agent does the work — and asks first about anything risky.

That's the whole idea. Everything below is details, there when you need them.

## What can the agent do?

- 📁 **Files** — read, write, edit, search, upload/download, check sizes and hashes
- 💻 **Commands** — run shell commands; start long jobs in the background and report their output
- 🧑‍💻 **Coding** — find files, `git status/diff/log`, apply patches, keep a to-do list
- 🎬 **Media** — video information, thumbnails, and conversions (ffmpeg)
- 🌐 **Web & lookups** — fetch pages, DNS / WHOIS / certificate info, open links on your device
- 📱 **Phone** — ADB devices and shell, wake lock, notifications (where Android provides it)
- 🧩 **Skills** — instruction packs *you* install that the agent follows for a task ([docs/SKILLS.md](docs/SKILLS.md))
- 🔌 **Plugins & connectors** — your own extra tools; Telegram/Mastodon posting if *you* set it up; an approved helper-agent runner. All off until you turn them on ([docs/CONNECTORS.md](docs/CONNECTORS.md), [docs/PLUGINS.md](docs/PLUGINS.md))
- 🩺 **Health checks** — `doctor`, processes, ports, disk space: see exactly what the device is doing

Plus: settings the agent can change for you in plain words, and a complete manual the agent can read itself at `GET /prompt`. The full tool list is always at `GET /tools` (102 built-ins + your plugins).

## Try asking your agent

Once connected, you don't learn commands — you just ask. Real examples:

- *"What's using my storage? Show me the 10 biggest folders."*
- *"Summarize yesterday's downloads, then move the installers to trash."*
- *"In my code folder: what changed today? Show me the diff."*
- *"Make a thumbnail from this video at 0:30, and shrink a copy to 720p."*
- *"Follow the git-workflow skill and commit this fix — show me the diff first."*
- *"Run doctor, then set yourself up the way I like: write only in ~/Documents, ask me before running commands."*

The agent answers with results from *your* device. That's the whole point.

## Install on a phone (Termux) — the easy way

Paste this one line in Termux:

```bash
curl -fsSL https://raw.githubusercontent.com/sanhlaaung006-prog/arena-bridge-rust/main/install-phone.sh | bash
```

What happens, step by step:

1. Installs the needed apps (`git`, Rust, cloudflared, curl, Python).
2. Downloads and builds the bridge (first time takes a few minutes).
3. Creates your config and **both tokens** (admin + read-only) for you.
4. Starts the bridge and a private tunnel — you get a web address like `https://something.trycloudflare.com`.
5. Checks itself (102 tools? version?) and prints the **guide block**.

Then paste the guide block to your agent (step 3 of the 30-second version) and talk normally from there.

> ⚠️ The guide block contains your admin token — a password for your phone. Paste it **only** into your own agent's chat. Never post it in public, a group chat, or a shared screenshot.

Everyday use is ONE command — it starts everything, **verifies the tunnel with a real probe** (never trusts an old pid or address), restarts it automatically if it died, and always ends by printing the full copy-paste block:

```bash
bash ~/.arena-bridge-rust/start-bridge.sh            # start + verify/heal + print the block
bash ~/.arena-bridge-rust/start-bridge.sh --guide    # just print the block again
bash ~/.arena-bridge-rust/start-bridge.sh --force-heal   # force a fresh web address
```

So connecting takes: **run one command → paste the block it prints to your agent → done.** If the web address ever dies, the next run detects it (live health check), restarts the tunnel, and prints a fresh block.

Agent-assisted setup: an already-connected agent can re-connect with zero pasting — run the start command with `GUIDE_CALLBACK_URL=<your agent's inbox URL>` and the block is POSTed straight to it.

Phone tips: set Termux battery to **Unrestricted** and lock it in Recents (especially on Xiaomi), or Android may kill it in the background. The current verified address is always saved in `~/.arena-bridge-v2/public-url.txt` (and `AGENT-GUIDE.txt` holds the full block, mode 0600).

<details>
<summary>Manual install (exactly what the one-liner does)</summary>

```bash
pkg install git rust cloudflared curl python
git clone https://github.com/sanhlaaung006-prog/arena-bridge-rust.git ~/arena-bridge
cd ~/arena-bridge && bash install-phone.sh   # build, configure, install, start, guide
```

</details>

## Install on a computer (Linux / macOS)

```bash
git clone https://github.com/sanhlaaung006-prog/arena-bridge-rust.git
cd arena-bridge-rust
./run.sh
```

`run.sh` builds the bridge, creates the config and token on first run, and serves in the foreground (Ctrl+C stops it).

Prefer commands on your PATH?

```bash
./install.sh            # installs `arena-bridge` and `start-rust-bridge`
start-rust-bridge       # start it like a service
```

**Tokens, simply:** on first run the bridge creates an admin token at `~/.arena-bridge-v2/token.txt` (a private file, mode 0600) and stores only its hash in the config. Quick check:

```bash
curl -s http://127.0.0.1:8788/health
TOKEN=$(cat ~/.arena-bridge-v2/token.txt)
curl -s -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8788/tools | head -c 300
```

Bring your own token instead: `./target/release/arena-bridge-rust --hash-token 'a-long-random-token'` prints the hash for your config (or set `BRIDGE_TOKEN` for a single run). Add a safer read-only token with `--make-readonly-token`.

For remote access, keep the bridge bound to `127.0.0.1` (default) and front it with a tunnel you control: `cloudflared tunnel --url http://127.0.0.1:8788`.

## Talking to it (the short tour)

| Address | What it does |
|---|---|
| `GET /health` | Is it alive? (version + counts only, no password needed) |
| `GET /tools` | Every tool it offers, right now |
| `GET /prompt` | The full manual, written for agents |
| `POST /call` | Run one tool: body `{"tool":"sysinfo","args":{}}` |
| `POST /mcp` | The same tools, speaking MCP for agent hosts ([docs/MCP.md](docs/MCP.md)) |
| `GET/POST /config` | Settings — secrets are never shown back |
| `GET/PUT /files?path=…` | Download / upload a raw file |

Everything except `/health` needs the header `Authorization: Bearer <token>`. The token goes in the header only — never in a web address, never in a log.

**Some agent apps can only show the AI a limited number of tools** and quietly cut off the rest. If yours does that, connect with `?profile=core` (38 everyday tools) or `?groups=code,exec,connectors`, and let the agent discover the rest with its `catalog_search` tool. Groups: files-diagnostics 28 · exec 6 · code 5 · agent 9 · connectors 11 · desktop-stubs 37.

## Your settings, in plain words

Your config lives on your device at `~/.arena-bridge-v2/config.json` (every key explained in [docs/CONFIGURATION.md](docs/CONFIGURATION.md)). You rarely need to open it: after the agent connects, just say what you want — *"only write inside ~/Documents"*, *"turn off the bash tool"*, *"enable posting, but ask me first"* — and the agent applies it with the bridge's own config tools and reports back. Changes take effect on restart, and the bridge always says so honestly instead of pretending.

## Safety rules (the short version)

- **Your token is a password.** It's hashed in the config, kept in private (0600) files, and hidden from API answers and logs.
- **Two keys:** admin (can do everything) and read-only (can look, can't touch). The bridge enforces this itself, including over MCP.
- **Writes stay in their lane:** folders you allow only. Secret places (`.ssh`, `.aws`, `.env`, …) and system folders are off-limits for reading *and* writing.
- **Nothing is truly deleted:** `delete_path` moves files to a reversible trash.
- **No root tricks:** dangerous patterns (`su`, `sudo`, `reboot`, writing system files) are blocked where they matter; the bridge never escalates itself.
- **Posting is off by default:** Telegram/Mastodon need your tokens in the config *and* a per-message confirm. The helper-agent runner (`agent_run`) can only run programs you allowlist by name.
- **Plugins and skills are yours to install** — only install what you trust (an `exec` plugin is as powerful as the shell).
- Requests are rate-limited, oversized inputs/outputs are capped, and an audit notebook records calls with secrets redacted.

## Updating

- **Phone:** re-run the one-liner at the top. It updates in place — backs up the old version, tests the new one on a spare port, restarts, verifies, and rolls back automatically if anything fails. Config, tokens and skills are preserved.
- **Computer:** `git pull && cargo build --release`, then restart.

## If something looks wrong

| Problem | Fix |
|---|---|
| Web address stopped working | Tunnels die on restart — just run `bash ~/.arena-bridge-rust/start-bridge.sh`: it health-checks the old address, restarts the tunnel if dead, and prints a fresh paste block |
| Agent only sees some tools | Connect with `/mcp?profile=core`; the agent finds the rest via `catalog_search` |
| A connector says "not configured" | By design — add its keys ([docs/CONFIGURATION.md](docs/CONFIGURATION.md)), install its app (ffmpeg/curl/openssl), then run `doctor` |
| Build gets killed on the phone | Low-memory build: `CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_OPT_LEVEL=2 cargo build --release` |
| Watchdog won't start | Delete the stale pidfile first: `rm -f ~/.arena-bridge-supervisor/supervisor.pid` |
| Bridge dies in the background (Xiaomi) | Termux battery → **Unrestricted**, and lock Termux in Recents |

## For programmers

```bash
cargo build --release
python3 test_sandbox.py   # 75 integration checks; CI runs the same suite on every push
```

Documentation: [Configuration](docs/CONFIGURATION.md) · [MCP](docs/MCP.md) · [Plugins](docs/PLUGINS.md) · [Skills](docs/SKILLS.md) · [Connectors](docs/CONNECTORS.md) · [Agent prompt](docs/AGENT_PROMPT.md)

Optional Android watchdog: `examples/supervisor/` — holds a wakelock, health-checks every 60 s, reconnects ADB, restarts bridge/tunnel after repeated failures (thermal/RAM guards). `start-bridge.sh` starts it automatically when present.

Measured on a mid-range Android phone: ~4 MB RAM (our old Node/Python bridges used ~31 MB), local health replies in ~3 ms.

Repository layout:

```
src/main.rs          the whole bridge (tools, HTTP, MCP, plugins engine)
config.example.json  starter config
run.sh / install.sh  computer runners
bridge-common.sh     shared logic: live tunnel health probe, auto-heal, guide block
start-bridge.sh      phone starter: bridge + verified tunnel (+ supervisor) + block
install-phone.sh     one-paste Termux installer
show-guide.sh        prints the copy-paste agent guide block
upgrade-phone.sh     in-place phone upgrade with backup/rollback
test_sandbox.py      integration suite
docs/ · examples/    guides · plugins, connectors, skills, supervisor
```

## Spread the word ❤️

This project grows only if people hear about it. If it helps you:

- **Star it** on GitHub — it genuinely helps other people find it.
- **Share the link** with one person who would use it.
- Grab a ready-made post (X, Reddit, forums, articles) from [docs/PROMO.md](docs/PROMO.md), tweak the words, and make it yours.

The best moment to share is right after the magic trick: run the one-liner, paste the guide block to your agent, and watch it connect to your phone in seconds. That surprise is worth a screenshot.

## License

MIT — see [LICENSE](LICENSE). If Arena Bridge helps you, a star on GitHub is appreciated. ⭐
