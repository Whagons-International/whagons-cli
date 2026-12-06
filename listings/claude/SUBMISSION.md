# Anthropic Claude Connectors Directory Submission — Whagons

## Overview

- **Connector Name:** Whagons
- **Publisher:** Whagons International (`https://whagons.com`)
- **MCP Endpoint (Streamable HTTP):** `https://mcp.whagons.com/mcp`
- **Target Backend Environment:** Staging (`https://api.staging.whagons.com`)
- **Authentication:** OAuth 2.1 with PKCE (`S256`), RFC 9728 Protected Resource Metadata, RFC 8414 Authorization Server Metadata, RFC 7591 Dynamic Client Registration, and RFC 7009 Token Revocation.
- **Privacy Policy:** `https://whagons.com/privacy`
- **Terms of Service:** `https://whagons.com/terms`
- **Support:** `support@whagons.com`
- **Documentation:** `https://docs.staging.whagons.com`
- **Icon Assets:** `listings/assets/whagons.svg`, `listings/assets/whagons-512.png`

## Security & Data Handling

- **Zero password sharing:** Authorization uses Whagons' browser device-approval flow (`https://staging.whagons.com/cli/authorize`) with an 8-letter code (`XXXX-XXXX`).
- **Encryption at rest:** Upstream Whagons API keys are encrypted with AES-256-GCM inside a Cloudflare Durable Object (`McpOAuthStore`) using a 256-bit Worker secret (`TOKEN_ENCRYPTION_KEY`) and are never returned to browsers or MCP clients.
- **Opaque tokens & rotation:** OAuth access tokens (1 hour TTL) and rotating refresh tokens are stored keyed only by SHA-256 hash.
- **Server-side revocation:** Calling `POST /oauth/revoke` deletes the OAuth session and revokes the underlying Whagons API key via `DELETE /api/v1/me/key`.
- **Attribution & least privilege:** Every API request runs strictly with the approving user's tenant permissions and carries `X-Whagons-Agent` attribution so Whagons audit logs show which AI client acted on behalf of the user.

## Tool Annotations Summary (23 Tools)

| Category | Tools | `readOnlyHint` | `destructiveHint` | `openWorldHint` |
| --- | --- | :---: | :---: | :---: |
| Identity & Tasks (Read) | `whoami`, `search_tasks`, `get_task`, `list_comments`, `task_history`, `list_reference_data` | `true` | `false` | `false` |
| Tasks (Write) | `create_task`, `update_task`, `comment_on_task`, `assign_task` | `false` | `false` | `false` |
| Function Catalog (Read) | `search_functions`, `describe_function` | `true` | `false` | `false` |
| Function Execution | `call_function` (enforces `confirm: true` for destructive functions) | `false` | `true` | `false` |
| Documentation | `search_docs`, `read_doc` | `true` | `false` | `true` |
| Customer Verticals (Read) | `vertical_get_config`, `vertical_collection_stats`, `vertical_list_records`, `vertical_guide`, `vertical_skill` | `true` | `false` | `false` |
| Customer Verticals (Write) | `vertical_set_collection_policies`, `vertical_upsert_record` | `false` | `false` | `false` |
| Customer Verticals (Delete) | `vertical_remove_record` | `false` | `true` | `false` |

## Reviewer Verification Steps

1. **Connect via OAuth 2.1:**
   - Add `https://mcp.whagons.com/mcp` as a custom connector in Claude.
   - Claude discovers `/.well-known/oauth-protected-resource` and `/.well-known/oauth-authorization-server`, registers dynamically via `POST /oauth/register`, and opens `/oauth/authorize`.
   - Click **Approve in Whagons**, sign in with the reviewer staging account on `https://staging.whagons.com`, confirm the 8-letter code, and click **Approve**.
   - The consent page automatically redirects back to Claude and exchanges the PKCE S256 code at `POST /oauth/token`.
2. **Test Read Tools:**
   - Prompt: *"Who am I in Whagons and what workspaces do I have access to?"* -> invokes `whoami` and `list_reference_data` (`kind: "workspaces"`).
   - Prompt: *"List my assigned tasks in Whagons."* -> invokes `search_tasks` (`mine: true`).
3. **Test Write Tools & Attribution:**
   - Prompt: *"Create a task named 'Reviewer Smoke Test' in my default workspace, then add a comment saying 'Verified via Claude'."* -> invokes `create_task` and `comment_on_task`.
   - Prompt: *"Show the history for that task."* -> invokes `task_history` and verifies agent attribution.
4. **Test Destructive Confirmation Guard:**
   - Prompt: *"Describe a destructive function and attempt to run it without confirmation."* -> `call_function` without `confirm: true` is refused until explicit user approval.
5. **Test Disconnect / Revocation:**
   - Disconnect the Whagons connector in Claude; verify subsequent calls to `/mcp` return `401 Unauthorized` with `WWW-Authenticate: Bearer realm="Whagons MCP", resource_metadata="https://mcp.whagons.com/.well-known/oauth-protected-resource"`.
