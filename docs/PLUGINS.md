# Plugins

Plugins add new tools to the bridge without recompiling. A plugin is a JSON
**manifest** plus an executable command, living in the plugins directory
(default: `<config dir>/plugins`, override with `plugins_dir`).

## Manifest format

```json
{
  "name": "echo_test",
  "description": "Echo back the arguments you sent me.",
  "command": ["python3", "echo.py"],
  "scope": "read",
  "timeout_sec": 10,
  "input_schema": {
    "type": "object",
    "properties": {"hello": {"type": "string"}},
    "additionalProperties": true
  }
}
```

| Field | Meaning |
|---|---|
| `name` | Tool name: lowercase letters/digits/underscore, must not collide with a built-in tool |
| `description` | Shown in `GET /tools` and MCP `tools/list` |
| `command` | argv array. Program + relative paths resolve inside the plugin dir; the plugin runs with the plugin dir as its working directory |
| `scope` | `read`, `write`, or `exec` — same meaning as built-ins (read-only tokens can only call `read`) |
| `timeout_sec` | Per-call timeout (default `plugin_timeout_sec` from config, clamped 1–600) |
| `input_schema` | Optional JSON Schema object advertised in the catalog |

## Runtime contract

- The tool's `args` object is sent as JSON on **stdin**, and also in the
  `ARENA_BRIDGE_PLUGIN_ARGS` environment variable.
- Print a JSON value to stdout and exit 0. Objects are returned as the tool
  result; other JSON values are wrapped as `{"result": ...}`.
- Non-zero exit, bad output, or timeout becomes an error
  (502 plugin failed / 504 plugin timeout) — never a fake success.
- stdout/stderr are captured with a timeout and the whole process group is
  killed on timeout.

## Managing plugins

- `plugins_list` (tool) / startup logs: what is loaded, plus load errors.
- `plugin_reload` (admin): rescan the directory live — no restart needed.
- Invalid manifests are skipped and reported in `plugins_list`; one bad
  plugin never stops the bridge.

## Plugins as unofficial connectors

Any CLI can be wrapped as a plugin — that is the intended path for
unofficial integrations (media downloaders, `gh`-style APIs, scrapers you
wrote): the manifest is the contract, the script shells out to the real
tool with argv arrays (never a shell string built from arguments), and
honest errors beat fake success. A complete example ships in
`examples/connectors/` (`yt-dlp.json` + `yt_dlp.py`: info/download via the
`yt-dlp` binary when installed, clean "not installed" report otherwise).
See [CONNECTORS.md](CONNECTORS.md) for the connector safety rules —
respect platform terms, robots/rate limits, and copyright; only fetch or
download what you have the right to use.

Plugin tools join the full catalogue (`GET /tools`, MCP `tools/list`).
Under a catalogue profile they follow their group: a plugin whose name
matches no core/group rule lands in `files-diagnostics`, so connect with
`?profile=core&groups=files-diagnostics` (or just call it — selection
never blocks calls). `catalog_search` finds plugin tools by name too.

## Security

A plugin is code you choose to run — an `exec`-scope plugin is exactly as
powerful as the `bash` tool. Only install plugins you trust, keep plugin
dirs outside shared folders, and prefer `read` scope when the plugin only
observes. The bridge never downloads or auto-installs plugins.

## Try the example

`examples/plugins/` contains a ready-to-copy echo plugin:

```bash
mkdir -p ~/.arena-bridge-v2/plugins
cp examples/plugins/echo.json examples/plugins/echo.py ~/.arena-bridge-v2/plugins/
# then call plugin_reload, or restart the bridge
```
