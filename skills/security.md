# Skill: Whagons Vertical Security

Use this checklist before writing code, changing permissions, or opening a pull request in any customer-vertical repository (`whagons-vertical-*`).

## 1. Permissions are live tenant configuration, NEVER code

- **Never** hardcode collection write policies (`collections`) inside `vertical.json` or require a code deployment to change who can write to a collection.
- Configure collection write policies live via the MCP tool `vertical_set_collection_policies` (backed by `settings.setVerticalCollectionPolicies`) as an authorized tenant admin or manager.
- Use trailing-`*` prefix patterns (`"history-*"`, `"reportArchives-*"`, `"*"`) so recurring buckets (months, years, sites) stay protected automatically without editing lists of years (`2026`, `2027`, ...).
- Remember exact matches override prefix rules, and longer prefixes override shorter ones (`"history-*"` beats `"*"`; `"history-public"` beats `"history-*"`).

## 2. Respect the host security boundary

- A v1 vertical bundle executes inside the Whagons host origin with core-level trust. Treat every bundle byte as security-critical.
- Import **only** `@whagons/vertical-sdk` (and pure npm packages). Never reach into the host's DOM internals, `localStorage`/`IndexedDB` auth tokens, `window.__*` globals, or internal Gonvex sockets.
- Never embed secrets, API keys, passwords, service tokens, or private URLs in source files, tests, fixtures, or build artifacts. Run gitleaks / secret scans before pushing.
- Never call `eval`, `new Function`, `document.write`, or inject unsanitized HTML (`dangerouslySetInnerHTML`, `innerHTML`) with user-controlled strings. Escape or render through React text nodes and structured JSX.
- Validate and bound all external inputs (CSV imports, uploaded files, query params, URL hashes) before persisting to `verticalRecords`.

## 3. Tenant isolation & least privilege

- Never invent client-side `tenantId` routing, shadow auth checks, or client-only "admin" flags stored in `verticalRecords`.
- Authorization is enforced server-side on every `verticalRecords.*` and `verticalFiles.*` Reducer using the tenant's live `settings.vertical.collections` policy and member role/permissions.
- UI hiding (`canManage`) is a UX convenience only—never a security boundary. Always pair UI restrictions with server-side `"managers"` collection write policies.
- Keep API keys and CLI/MCP logins revocable and scoped to the approving member. Never share personal passwords with agents; use browser device login (`/cli/authorize`) so the session is attributed and revocable from Settings.

## 4. Scanner & release hygiene

- Every release runs `packages/vertical-sdk/scan/scan-bundle.mjs` on the exact served bytes. Fix every error finding rather than requesting overrides.
- Keep `AGENTS.md`, `.agents/skills/whagons-vertical/SKILL.md`, and `@whagons/vertical-sdk` synced with the template so security rules never drift.
