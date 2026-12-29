# Working on `whagons-cli`

This repository is the single canonical public (MIT) home for:

1. **Unified Rust `whagons` CLI & stdio MCP server** (`Cargo.toml`, `src/`, `skills/`, `tests/`).
2. **Hosted Remote MCP Cloudflare Worker** (`remote-mcp/`, deployed at `https://mcp.whagons.com/mcp` for staging).
3. **Official directory listing manifests** (`server.json`, `listings/`).

## Layout

| Path | Purpose |
|---|---|
| `src/main.rs` | Unified `whagons` CLI entrypoint |
| `src/mcp.rs` | Stdio MCP JSON-RPC 2.0 server (`2025-06-18`, `2025-03-26`, `2024-11-05`) |
| `src/app_tools.rs` | App/tasks/reference/functions/docs MCP tools |
| `src/tools.rs` | Auth, customer-vertical, live policy, migration, and skill MCP tools + WHSEC-2026-107/108 guards |
| `src/transport/gateway.rs` | `/api/v1` REST client + WHSEC-2026-108 URL validation |
| `src/transport/gonvex_ws.rs` | Direct Cloudflare Workers Gonvex v2 WebSocket transport |
| `src/refs.rs` | Accent/case-insensitive reference resolver & natural date parser |
| `src/config.rs` | Atomic `0600` profile store (`config.json`, imports legacy `mcp-auth.json` & Go `config.json`) |
| `remote-mcp/` | Hosted Cloudflare Worker Streamable HTTP MCP + OAuth 2.1 + Durable Object store |
| `listings/` | Claude, ChatGPT, and MCP Registry listing manifests & 512px icon |
| `npm/`, `install/`, `scripts/release.mjs` | Cross-platform npm, shell, PowerShell, and Homebrew packaging |

## Tests

```sh
cargo test --locked --all-targets
(cd remote-mcp && npm ci && npx tsc --noEmit && npm test)
sh -n install/install.sh
node --check npm/whagons/bin/whagons.js
node --check scripts/release.mjs
```

## Pull Requests

- Branch from `origin/main` and open a ready pull request with the checks you ran.
- Another agent reviews it. Merge once that review passes and every check is green.

## Security Rules

- Never commit real API keys, tokens, or credentials. Keep `.gitleaks.toml` strict.
- Preserve WHSEC-2026-107 (filesystem path containment in `read_local_doc`, `repoDir`, `backupPath`) and WHSEC-2026-108 (`apiUrl` and `verificationUri` origin validation).
- In `remote-mcp/`, never log raw Whagons API keys or OAuth tokens, always encrypt stored API keys with AES-256-GCM, and revoke the underlying Whagons API key on `/oauth/revoke`.
