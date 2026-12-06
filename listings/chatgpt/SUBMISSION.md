# OpenAI ChatGPT & Codex Remote MCP Submission — Whagons

## Listing Metadata

- **Name:** Whagons
- **Remote MCP URL:** `https://mcp.whagons.com/mcp`
- **Transport:** MCP Streamable HTTP (`2025-06-18`, `2025-03-26`, `2024-11-05`)
- **Environment:** Whagons Staging (`https://api.staging.whagons.com`)
- **OAuth 2.1 Discovery:**
  - Protected Resource Metadata: `https://mcp.whagons.com/.well-known/oauth-protected-resource`
  - Authorization Server Metadata: `https://mcp.whagons.com/.well-known/oauth-authorization-server`
  - Dynamic Client Registration: `POST https://mcp.whagons.com/oauth/register`
  - Token Revocation: `POST https://mcp.whagons.com/oauth/revoke`
- **Scopes:** `whagons:read`, `whagons:write`
- **Support / Legal:** `support@whagons.com`, `https://whagons.com/privacy`, `https://whagons.com/terms`

## Codex Configuration (`.mcp.json`)

```json
{
  "mcpServers": {
    "whagons": {
      "type": "http",
      "url": "https://mcp.whagons.com/mcp"
    }
  }
}
```

## Reviewer Test Cases

### Test Case 1 — OAuth 2.1 + PKCE S256 Onboarding
1. Configure the Whagons remote MCP endpoint (`https://mcp.whagons.com/mcp`).
2. Verify an unauthenticated call returns `401` with `WWW-Authenticate: Bearer realm="Whagons MCP", resource_metadata="https://mcp.whagons.com/.well-known/oauth-protected-resource"`.
3. Complete OAuth authorization via the Whagons consent bridge page by clicking **Approve in Whagons** and confirming the 8-letter code (`XXXX-XXXX`) on `https://staging.whagons.com/cli/authorize`.
4. Confirm redirect back to ChatGPT/Codex and token issuance (`access_token` + rotating `refresh_token`).

### Test Case 2 — Read-Only Operations (`readOnlyHint: true`)
1. Run: *"Check who I am in Whagons and list available workspaces and statuses."*
   - Expected tools: `whoami`, `list_reference_data`.
2. Run: *"Search tasks assigned to me."*
   - Expected tool: `search_tasks` with `mine: true`.
3. Run: *"Search Whagons documentation for task API endpoints and read the tasks page."*
   - Expected tools: `search_docs`, `read_doc`.

### Test Case 3 — Non-Destructive Write Operations (`destructiveHint: false`)
1. Run: *"Create a task titled 'ChatGPT MCP Check' in workspace Operations with due date tomorrow."*
   - Expected tool: `create_task`.
2. Run: *"Add a comment 'Checked by reviewer' on that task and assign it to me."*
   - Expected tools: `comment_on_task`, `assign_task`.
3. Run: *"Show comments and audit history for that task."*
   - Expected tools: `list_comments`, `task_history`.

### Test Case 4 — Destructive Function Guard (`destructiveHint: true`)
1. Run: *"Search for task deletion functions and describe one."*
   - Expected tools: `search_functions`, `describe_function`.
2. Confirm that calling `call_function` on a function with `confirmation: "destructive"` without `confirm: true` returns a clear safety error instructing the assistant to obtain explicit user confirmation first.

### Test Case 5 — Vertical Engineering & Policy Tools
1. Run: *"Read the Whagons vertical security skill and inspect our live vertical plugin configuration."*
   - Expected tools: `vertical_skill` (`name: "security"`), `vertical_get_config`.
2. Confirm `vertical_set_collection_policies` rejects invalid wildcard patterns and accepts valid trailing-`*` prefix patterns (`"history-*"`).

### Test Case 6 — Revocation
1. Disconnect the Whagons app in ChatGPT/Codex (invoking `POST /oauth/revoke`).
2. Confirm the OAuth tokens are invalidated immediately and the upstream Whagons API key is revoked via `DELETE /api/v1/me/key`.
