# Changelog

## Unreleased

- Fix `--env production` (and `WHAGONS_ENV=production`): it now uses the live API, `https://api.staging.whagons.com`, instead of the retired `gonvex.whagons.com`, which answers HTTP 410. Saved profiles that point at the retired host switch automatically.

## 0.2.1

- Support `write: "scoped"` and optional `read: "tenant" | "managers" | "scoped"` in `whagons vertical set-policies` (`vertical_set_collection_policies`) and `whagons vertical check`.

## 0.2.0

- **Unified single Rust binary (`whagons`):** Merged all everyday Whagons CLI + MCP capabilities (tasks, comments, assignments, tags, approvals, acknowledgments, custom fields, reference data, function catalog, `call`, `api`, `docs`, `assistant`, `guide`, `whoami`, `auth wait/switch/token`, structured exit codes 0–9, TTY tables) with the Rust vertical, live collection policy, batched migration, embedded skills, and direct Cloudflare Gonvex WebSocket engine. Retired the separate Go codebase.
- **Backwards compatibility:** Ships `whagons-mcp` as an alias/symlink alongside `whagons` and imports legacy `mcp-auth.json` and Go `config.json` profiles automatically.
- **Security:** Includes WHSEC-2026-107 filesystem containment, WHSEC-2026-108 gateway/verification URL validation, and WHSEC-2026-012 SHA-pinned workflow hardening.
- **Hosted Remote MCP (`remote-mcp/`):** Added the Cloudflare Worker Streamable HTTP MCP + OAuth 2.1 (PKCE, RFC 9728, RFC 8414, RFC 7591 DCR, Durable Object AES-256-GCM encrypted token store) targeting staging at `https://mcp.whagons.com/mcp`.
- **Distribution:** Added Homebrew tap formula generation, official MCP Registry `server.json`, and Claude / ChatGPT directory listing packages (`listings/`).

## 0.1.2

- Previous Go CLI release.
