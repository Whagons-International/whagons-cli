# Changelog

## 0.1.2

- `guide` and the MCP tools tell agents to change tasks by id: numbers are
  for people, and imported tenants had tasks sharing a number.
- `tasks open` built a broken link: it put the tenant id in front of a host
  that already had the tenant. It now opens the task's details on the
  tenant's host (`?task=<id>&taskOpen=details`, or
  `?search=<number>&taskOpen=details`), and `whoami` shows that host as
  `appUrl`.
- Releases publish `whagons` only after the registry serves every platform
  package, so no one installs it without its binary.
- The launcher's "platform package is not installed" error suggests
  `--include=optional --prefer-online`.

## 0.1.1

- Windows npm packages are now named `whagons-cli-windows-<arch>` (npm refused
  the `win32` names); the launcher, installer and self-update follow.
- Browser login keeps the organization's readable name (`tenantDomain`) and
  shows it in `whoami` and `auth list`.
- `docs search` returns one row per page with clean snippets.
- JSON output keeps `<`, `>` and `&` readable.
- `call` takes `-d/--data` (JSON, `@file` or `-`) like `api` does.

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
