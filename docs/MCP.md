# MCP — connecting any agent host to the bridge

The bridge **is** an MCP server. This is a generic bridge feature — it is
not tied to any single agent product. Arena-style agents talk to the bridge
over `POST /call`; MCP-capable hosts talk over `POST /mcp`. Both paths run
the same tool dispatcher with the same scopes and safety rules.

## Protocol surface

`POST /mcp` speaks JSON-RPC 2.0 over Streamable HTTP (POST-only;
`GET /mcp` returns 405 — there is no SSE stream):

| Method | Bridge behaviour |
|---|---|
| `initialize` | protocolVersion, serverInfo, and `instructions` = the full agent prompt (`GET /prompt`) |
| `ping` | `{}` |
| `tools/list` | tools with input schemas — the selection depends on the profile/groups requested (see below); default is the full catalogue (102 built-ins in v3.3 plus plugins) |
| `tools/call` | runs the tool (scopes enforced); result as MCP text content. Tools outside the advertised selection can still be called |
| `resources/list` + `resources/read` | three resources: `arena-bridge://prompt`, `arena-bridge://config` (redacted), `arena-bridge://catalogue` |
| `prompts/list`, `resources/templates/list` | empty lists |
| `logging/setLevel` | accepted |
| `notifications/*` | accepted, HTTP 202 |

Every `tools/list` entry also carries MCP `annotations` derived from the tool's scope —
`readOnlyHint` + `idempotentHint` for read tools, `destructiveHint` for `delete_path`,
`openWorldHint` for tools that reach the outside world (bash, adb, web_fetch, social sends).
Clients can use these to auto-approve safe calls and prompt on risky ones.

## Catalogue profiles (`profile` / `groups`)

Some MCP clients cap how many tools (or how many characters of tool text)
the model may see, and truncate a long catalogue by position — the tail
of the catalogue then never reaches the model even though calling it
would work. To fit such clients, shape the catalogue instead of
truncating it. Three equivalent ways to ask (URL wins over params):

```bash
POST /mcp?profile=core
POST /mcp?groups=code,exec,connectors
POST /mcp   {"jsonrpc":"2.0","id":1,"method":"tools/list",
             "params":{"profile":"core","groups":"connectors"}}
```

(The same selection works on `GET /tools?profile=core&groups=…`.)

- **`profile=core`** — a 38-tool everyday set that fits comfortably under
  typical client caps: files, shell, background processes, diagnostics,
  git/patch, todos, skills, `web_fetch`/`dns_lookup`, basic media,
  `config_get`, `plugins_list`, and `catalog_search`.
- **`groups=…`** — comma-separated group names. Built-in group sizes:
  `files-diagnostics` (30), `exec` (6), `code` (7), `agent` (10),
  `connectors` (12), `desktop-stubs` (37 — the `chrome_*`/`mac_*` stubs).
- **`catalog_search` tool** — included in `core`; lists groups with
  counts and finds tools by name/description, so a profile-limited model
  can discover the tools outside its selection and call them anyway.

Selection only shapes `tools/list`. It never blocks a call: any tool in
the full catalogue remains callable over MCP (and `/call`) regardless of
the profile the client connected with.

## Connect a host

1. Start the bridge (`./run.sh`, `start-rust-bridge`, or your tunnel) and
   note its base URL + a token.
2. In the host's MCP configuration, add an **HTTP** server entry pointing
   at `http://HOST:8788/mcp` with header `Authorization: Bearer <token>`.
   For a tool-capping client, append `?profile=core` to the URL. Generic
   JSON shape (field names vary slightly per host):

```json
{
  "mcpServers": {
    "arena-bridge": {
      "type": "http",
      "url": "http://127.0.0.1:8788/mcp?profile=core",
      "headers": { "Authorization": "Bearer YOUR_TOKEN" }
    }
  }
}
```

3. The host calls `initialize` → `tools/list`; the selected tools appear
   with their schemas, and the `instructions` field gives the host agent
   the full usage/safety briefing.

Hosts that only speak stdio MCP need a stdio↔HTTP MCP proxy in front of
the bridge; the bridge itself is HTTP-only by design (one binary).

## Tokens for agent hosts

- **Localhost bridge on your own machine:** admin token is fine.
- **Bridge on a phone / remote host via tunnel:** hand the host the
  **read-only token** unless it truly must write/exec unsupervised.
  Scopes are enforced server-side — read-only hosts can call `read`-scope
  tools (files, search, glob, git status/diff/log, diagnostics, skills,
  catalogue) and every write/exec call returns 403.
- Never commit a config file containing a real token.

## Smoke test without a host

```bash
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' http://127.0.0.1:8788/mcp | head -c 400

# profile-limited variant:
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' 'http://127.0.0.1:8788/mcp?profile=core' | head -c 400
```

## Native agent capabilities (no MCP needed)

The same dispatcher is available over `POST /call` for any simple HTTP
client. Agent-native capabilities implemented in the bridge itself:

- `glob_files` (** patterns, hidden/special dirs skipped)
- `git_status` / `git_diff` / `git_log` (structured, in any directory)
- `apply_patch` (path-traversal screened, `git apply --check` first)
- `todo_write` / `todo_read` (persisted multi-step task lists)
- `skills_list` / `skill_read` (operator-installed `SKILL.md` packs)
- `catalog_search` (discover tools/groups from inside a capped session)
- `file_read_range` (byte-range paging through huge files), `json_query` (dotted paths in JSON), `diff_files` (line diff)
- `env_list` (redacted environment), `git_show`, `device_screenshot` (Termux:API screenshot when installed)
- numbered `read_file` output, `search_files`, background `start_process`
- connectors: `web_fetch`, `dns_lookup`, `whois_lookup`, `ssl_cert_info`,
  `video_probe`/`video_thumbnail`/`media_convert`, `telegram_send`,
  `mastodon_post`, `agent_run` — see [CONNECTORS.md](CONNECTORS.md)
