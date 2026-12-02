# `whagons-mcp`

Standalone Rust CLI and Model Context Protocol (MCP) server for Whagons customer verticals, live tenant configuration, safe batched data migrations, and built-in engineering skills.

## Features

- **Zero-friction browser auth (8-letter code):** Agents call `auth_start` and hand the user a link + code (`XXXX-XXXX`) to confirm on their Whagons site (`/cli/authorize`). The approving admin's permissions are inherited and revocable anytime from Settings.
- **Handles both Whagons Gateway & isolated Cloudflare Workers stacks:**
  - **Gateway mode** (`/api/v1`): uses `whagons-api-gateway` with revocable API keys.
  - **Direct Gonvex WebSocket mode**: speaks the native Gonvex v2 wire protocol (`wss://<worker>/ws?project=<id>`) with automatic `client.updateRequired` negotiation and `control.auth.refreshSession` token rotation.
- **Live configuration (permissions are config, not code):** Inspect vertical config (`vertical_get_config`) and update collection write policies (`vertical_set_collection_policies`) using trailing-`*` prefix patterns (`history-*`, `reportArchives-*`, `*`) without code deploys.
- **Data inspection & batched migrations:** `vertical_collection_stats`, `vertical_list_records`, `vertical_upsert_record`, `vertical_remove_record`, and `vertical_migrate_records` (dry-run by default, optional local backup snapshot, atomic 100-record `putMany` batches).
- **Embedded engineering skills** (available as MCP tools, resources, prompts, and CLI):
  - `security` — vertical security contract, zero secrets, live permissions, scanner rules
  - `data-oriented` — best practices inspired by Whagons Lite Data-Oriented Design (DOD)
  - `migrations` — dry-run-first migrations, backups, deterministic keys
  - `workflow` — PR babysitting, GraphQL `resolveReviewThread`, CI gates

## MCP Configuration (Claude Code / Codex / Cursor)

```json
{
  "mcpServers": {
    "whagons": {
      "command": "whagons-mcp",
      "args": ["mcp"]
    }
  }
}
```

## CLI Quickstart

```sh
# 1. Log in with an 8-letter browser code (staging / production gateway)
whagons-mcp auth login

# Or connect to an isolated Cloudflare Gonvex stack directly
printf '%s' "$PASSWORD" | whagons-mcp auth login \
  --gonvex-url https://<worker>.workers.dev \
  --project <project-id> \
  --tenant <tenant-id> \
  --email admin@example.com \
  --password-stdin

# 2. Check a local vertical repository before opening a PR
whagons-mcp vertical check .

# 3. Read built-in engineering skills
whagons-mcp skill list
whagons-mcp skill show data-oriented

# 4. Update live collection write policies (no deploy required)
whagons-mcp vertical set-policies \
  --plugin vertical-acme \
  --collections '{"history-*":{"write":"managers"},"reportArchives-*":{"write":"managers"}}'
```

## Build & Test

```sh
cargo test --manifest-path crates/whagons-mcp/Cargo.toml
cargo build --release --manifest-path crates/whagons-mcp/Cargo.toml
```
