# Whagons Remote MCP Server (`whagons-remote-mcp`)

Hosted Cloudflare Worker implementing the unified Whagons Model Context Protocol (MCP) server over **Streamable HTTP** (`https://mcp.whagons.com/mcp`) with full **OAuth 2.1 + PKCE S256** authentication targeting the Whagons **staging** stack (`https://api.staging.whagons.com`).

## Endpoints

| Route | Purpose |
| --- | --- |
| `GET /healthz` | Health & staging environment metadata |
| `GET /.well-known/oauth-protected-resource` | RFC 9728 Protected Resource Metadata (also at `/.well-known/oauth-protected-resource/mcp`) |
| `GET /.well-known/oauth-authorization-server` | RFC 8414 Authorization Server Metadata |
| `POST /oauth/register` | RFC 7591 Dynamic Client Registration (strict `redirect_uri` validation) |
| `GET /oauth/authorize` | OAuth 2.1 PKCE S256 authorization bridge (starts Whagons device login & renders CSP-hardened consent page) |
| `GET /oauth/authorize/status?tx=...` | Server-side device-login polling; encrypts Whagons API key at rest and mints single-use OAuth code |
| `POST /oauth/token` | `authorization_code` (PKCE S256) and rotating `refresh_token` exchange |
| `POST /oauth/revoke` | Revokes OAuth session in Durable Object and upstream key via `DELETE /api/v1/me/key` |
| `POST /mcp`, `GET /mcp`, `DELETE /mcp` | MCP Streamable HTTP (`2025-06-18`, `2025-03-26`, `2024-11-05`) |

## Configuration & Secrets

Defined in `wrangler.toml`:
- `WHAGONS_API_URL` (default `https://api.staging.whagons.com`)
- `WHAGONS_APP_URL` (default `https://staging.whagons.com`)
- `WHAGONS_DOCS_URL` (default `https://docs.staging.whagons.com`)
- `MCP_ORIGIN` (default `https://mcp.whagons.com`)
- Durable Object binding `OAUTH_STORE` -> `McpOAuthStore`

Required Worker secret before deploying:
```bash
# Generate a 32-byte base64 AES-256-GCM key:
openssl rand -base64 32 | npx wrangler secret put TOKEN_ENCRYPTION_KEY
```

## Development & Verification

```bash
npm install
npm test
npm run typecheck
npm run deploy:dry-run
```

## Official Directory Listing Packages

- `listings/assets/whagons.svg` & `listings/assets/whagons-512.png`
- `listings/claude/connector.json` & `listings/claude/SUBMISSION.md`
- `listings/chatgpt/plugin.json`, `listings/chatgpt/.mcp.json`, & `listings/chatgpt/SUBMISSION.md`
- `listings/mcp-registry/server.json`
