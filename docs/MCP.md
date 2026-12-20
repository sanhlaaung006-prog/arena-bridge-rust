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
| `tools/list` | every built-in tool + every loaded plugin, with input schemas (`?profile=core` or `?groups=a,b` on the URL — or `profile`/`groups` params — returns a slim selection for catalog-limited clients; `catalog_search` finds the rest) |
| `tools/call` | runs the tool (scopes enforced); result as MCP text content |
| `prompts/list`, `resources/list`, `resources/templates/list` | empty lists (tools-only server) |
| `logging/setLevel` | accepted |
| `notifications/*` | accepted, HTTP 202 |

## Connect a host

1. Start the bridge (`./run.sh`, `start-rust-bridge`, or your tunnel) and
   note its base URL + a token.
2. In the host's MCP configuration, add an **HTTP** server entry pointing
   at `http://HOST:8788/mcp` with header `Authorization: Bearer <token>`.
   Generic JSON shape (field names vary slightly per host):

```json
{
  "mcpServers": {
    "arena-bridge": {
      "type": "http",
      "url": "http://127.0.0.1:8788/mcp",
      "headers": { "Authorization": "Bearer YOUR_TOKEN" }
    }
  }
}
```

3. The host calls `initialize` → `tools/list`; every tool (96 built-ins in
   v3.1.1 plus plugins) appears with its schema, and the `instructions`
   field gives the host agent the full usage/safety briefing.

Hosts that only speak stdio MCP need a stdio↔HTTP MCP proxy in front of
the bridge; the bridge itself is HTTP-only by design (one binary).

## Tokens for agent hosts

- **Localhost bridge on your own machine:** admin token is fine.
- **Bridge on a phone / remote host via tunnel:** hand the host the
  **read-only token** unless it truly must write/exec unsupervised.
  Scopes are enforced server-side — read-only hosts can call `read`-scope
  tools (files, search, glob, git status/diff/log, diagnostics) and every
  write/exec call returns 403.
- Never commit a config file containing a real token.

## Smoke test without a host

```bash
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' http://127.0.0.1:8788/mcp | head -c 400
```

## Native agent capabilities (no MCP needed)

The same dispatcher is available over `POST /call` for any simple HTTP
client. Coding-agent style capabilities implemented natively:

- `glob_files` (** patterns, hidden/special dirs skipped)
- `git_status` / `git_diff` / `git_log` (structured, in any directory)
- `apply_patch` (path-traversal screened, `git apply --check` first)
- `todo_write` / `todo_read` (persisted multi-step task lists)
- numbered `read_file` output, `search_files`, background `start_process`
