# Connectors

Connectors are integrations with outside services/CLIs, exposed as ordinary
tools with ordinary scopes. Two kinds:

1. **Built-in connectors** (this page) — web, OSINT basics, media, social,
   sub-agent runners. They detect missing CLIs/config and report honest
   `not configured` / `501` results instead of failing obscurely.
2. **Plugin connectors** — your own scripts via the plugin system
   ([PLUGINS.md](PLUGINS.md)); anything with a CLI can become a connector
   (see the included yt-dlp example under `examples/connectors/`).

All built-in connectors belong to the `connectors` catalogue group, so a
catalogue-limited MCP client can select them explicitly with
`?groups=connectors` (see [MCP.md](MCP.md)). The `doctor` tool reports
each connector's state (`telegram_connector`, `mastodon_connector`,
`agent_commands`, …) — "not configured" is a healthy state, not an error.

## Built-in connectors

| Tool | What it does | Needs | Scope |
|---|---|---|---|
| `web_fetch` | GET a URL (curl preferred, native HTTP fallback), status/headers/body capped; `headers_only` mode | `curl` for https | read |
| `open_url` | Open a URL in the host browser/opener | `xdg-open`/`open`/`termux-open-url` | exec |
| `dns_lookup` | Resolve a hostname | — (stdlib) | read |
| `whois_lookup` | WHOIS domain/IP (port 43, one referral hop) | network egress :43 | read |
| `ssl_cert_info` | TLS cert summary | `openssl` | read |
| `video_probe` | ffprobe JSON (format/streams) | `ffmpeg` package | read |
| `video_thumbnail` | Extract a frame to an image file | `ffmpeg` | exec |
| `media_convert` | ffmpeg conversion (`extra_args` passthrough, no shell) | `ffmpeg` | exec |
| `telegram_send` | Send a Telegram bot message | `telegram_bot_token` + `telegram_chat_id` in config, `curl` | exec |
| `mastodon_post` | Post to a Mastodon instance | `mastodon_instance` + `mastodon_access_token` in config, `curl` | exec |
| `agent_run` | Run an allowlisted agent CLI (`claude -p`, `codex exec`, or custom `argv` with `{prompt}`) | program in `agent_commands` config | exec |

## Configuration & safety

- Social connectors are **off until configured** in the bridge config file
  (mode `0600`; token values are redacted from `config_get`/audit — only
  `telegram_configured` / `mastodon_configured` booleans surface).
  Posting additionally requires `"confirm": true` per call — an agent
  must never post speculatively.
- `agent_run` is **deny-by-default**: `agent_commands` must list the exact
  programs allowed (e.g. `["claude", "codex"]`); anything else is a 403.
  Two built-in argv templates exist (`claude -p {prompt}`,
  `codex exec {prompt}`); other programs need a custom `argv` containing
  `{prompt}`. Output is capped like `bash`; timeouts clamp to
  `bash_max_timeout_sec`.
- `web_fetch` refuses URL userinfo and only follows http/https; downloads
  are size-capped (`max_bytes`) so a hostile URL can't fill memory/disk.
  Without `curl`, https returns 501 (the native fallback is HTTP-only) —
  install `curl` or use `bash` explicitly.
- Media tools write only inside `allowed_write_roots` (when set) and keep
  originals untouched unless you convert over them deliberately.
- `whois_lookup` needs outbound port 43; on networks that block it the
  honest error says so — fall back to `web_fetch` on a WHOIS web page.

## Unofficial / plugin connectors

Any CLI can be wrapped as a plugin manifest — that's the intended path for
unofficial integrations (media downloaders, `gh`-style APIs, scrapers you
wrote). Included example: `examples/connectors/yt-dlp.{json,py}`
(info + download via the `yt-dlp` binary when installed). The full plugin
contract is in [PLUGINS.md](PLUGINS.md).

## Rules of the road

- Respect platform terms, robots/rate limits, and copyright: fetch and
  download only what you have the right to use; prefer official APIs.
- OSINT tools are for **public** information about systems/domains.
  No doxxing, credential hunting, or targeting private individuals —
  see the `social-and-osint-safety` example skill.
- A connector returning `not configured` or `501` is working as designed:
  install/configure it, or fall back to `bash`/plugins explicitly.
