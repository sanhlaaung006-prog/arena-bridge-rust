# Configuration

Copy `config.example.json` to your config path (default
`~/.arena-bridge-v2/config.json`, or pass `--config <path>`). The bridge
creates a default config on first run and, if no admin token hash is set,
generates one and writes the raw token to `token.txt` next to the config
(mode 0600). The config file itself only ever stores SHA-256 hashes.

Query the live settings any time:

```bash
curl -s -H "Authorization: Bearer $TOKEN" $BRIDGE/config
# or the config_get tool — token hashes are always redacted
```

Update settings with `POST /config` (admin) or the `config_set` tool.
Changes are written atomically (0600) and apply on **restart**, except
plugins which reload live with `plugin_reload`. The response always says
`restart_required: true` — the bridge never pretends otherwise.

| Key | Default | Restart? | Meaning |
|---|---|---|---|
| `host` / `port` | `127.0.0.1` / `8788` | yes | Listen address. Keep localhost + a tunnel for remote access |
| `token_sha256` | auto-generated | yes | SHA-256 of the admin token (`--hash-token` CLI prints it) |
| `readonly_token_sha256` | empty | yes | SHA-256 of the read-only token (`--make-readonly-token` CLI creates one) |
| `allowed_write_roots` | home + `/storage/emulated/0` | yes | Directories writes are confined to; `null` = unrestricted (still credential/system-denied) |
| `disabled_tools` | `[]` | yes | Tool names to refuse (checked before scope) |
| `rate_limit_per_min` | `600` | yes | Per-IP request budget (`0` = unlimited) |
| `bash_default_timeout_sec` / `bash_max_timeout_sec` | `120` / `1800` | yes | `bash` tool timeout bounds |
| `max_upload_mb` | `1024` | yes | `PUT /files` size cap |
| `max_call_mb` | `25` | yes | `/call` body size cap |
| `audit_max_mb` | `10` | yes | Audit log size before rotation (3 rotated files kept) |
| `file_read_max_mb` | `256` | yes | `read_file` cap (larger files: use `GET /files`) |
| `tool_output_cap_chars` | `200000` | yes | stdout/stderr cap for `bash`/`adb_shell` results |
| `max_sessions` | `32` | yes | Max live `start_process` sessions (`0` = unlimited) |
| `audit_enabled` | `true` | yes | Master switch for the redacted audit log |
| `cors_allow_origin` | `""` | yes | Single origin echoed as `Access-Control-Allow-Origin` (empty = no CORS header) |
| `bash_env` | `{}` | yes | Extra environment for `bash` and `start_process` (per-call `env` wins) |
| `plugins_enabled` | `true` | yes | Load manifest plugins at startup |
| `plugins_dir` | `<config dir>/plugins` | yes | Plugin manifests directory |
| `plugin_timeout_sec` | `30` | yes | Default per-plugin call timeout |
| `write_pidfile` | `true` | yes | Write `bridge.pid` next to the config |

Environment: `BRIDGE_TOKEN` (admin token for this run, hashed in memory)
overrides the config hash. CLI: `--config PATH`, `--host`, `--port`,
`--hash-token TOKEN`, `--make-readonly-token`.
