# Changelog

## 0.1.0

First release, for the Gonvex v2 staging stack.

- Browser login with a device code (`auth login`, `--no-wait` + `auth wait`
  for agents), API-key login (`--with-token`), profiles, `logout` revokes the
  key on the server.
- Tasks: list, get, create, update, delete, comment, assign, tag, history,
  approve, acknowledge, custom fields, open in browser. References accept
  names or ids.
- Reference data: workspaces, categories, statuses, priorities, teams, users,
  spots, tags, templates, custom fields.
- Function catalog: `functions list|search|describe` and `call` for any app
  function, with schema-based argument typing and a guard on destructive
  functions.
- `api` for raw `/api/v1` requests with pagination.
- Assistant conversations, documentation search and reading.
- `guide` for AI agents; `mcp` stdio server with the same tools.
- JSON output when piped, `--jq`, stable exit codes, agent attribution.
- Self-update from the npm registry; daily update notice; minimum-version
  enforcement from `/api/v1/meta`.
