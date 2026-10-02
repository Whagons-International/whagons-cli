# CLI and MCP architecture

Whagons ships one Go binary and one npm install, `npm install -g whagons`.
The terminal CLI and stdio MCP server are interfaces to the same commands.

```text
Terminal commands ----+                       +--> Whagons API --> backend
                      +--> shared CLI logic --+
MCP tools over stdio -+     and HTTP client
```

## Shared implementation

`internal/cli/mcp.go` maps tool calls to CLI arguments and calls `Run`
in-process. It does not launch a shell. The same command logic handles saved
profiles, authentication, attribution, confirmation, API calls and errors.
`internal/client` communicates with the versioned `/api/v1` External API.
MCP stdout contains JSON-RPC messages only; diagnostics use stderr.

## Why use the External API instead of the Gonvex SDK?

The CLI is a Go application using API-key authentication. The Gonvex client
SDK is a TypeScript browser client for sessions, persistent connections,
live queries and local replicas. Those facilities are useful in the web app,
but are not required by this CLI's request/response commands or stdio MCP
server. Adding the SDK would introduce another runtime and backend protocol
dependencies without replacing the Whagons API-key boundary.

Keep backend SDK usage behind the gateway. The public client depends on the
Whagons API contract, not private application bindings, deployment settings,
service credentials or database access. If a future feature needs realtime
subscriptions, define an authenticated public API contract before choosing
its client implementation.

## Staging and cutover

Fresh installations target `https://api.staging.whagons.com` until the
production cutover. The CLI repository's `main` branch is independent of the
retiring `main` branch in the web application repository. Do not change the
production default merely to publish this client.

Custom deployments use `--api-url`, `--app-url`, and a saved profile.
Production compatibility remains available for existing API-key users.

## Compatibility

- Commands, flags, exit codes and JSON errors are public contracts. Keep a
  deprecated alias for renamed commands or flags for two minor releases.
- `contract/gateway-operations.json` records required API operations. Update
  it when adding an endpoint; mark optional endpoints with a safe fallback.
- `/api/v1/meta` supplies the minimum and latest CLI versions. Unsupported
  clients fail with exit code 9; older supported clients receive an update
  notice.
- Tolerate unknown response fields and `mutation` or `reducer` kinds.
- Discover function arguments from the API catalog instead of embedding
  private generated bindings.

## Authentication and safety

Browser login requires the user to approve in Whagons. CLI and MCP share the
resulting local profile. Keys act with the creator's current server-side
permissions. `auth logout` revokes the key.

MCP uses the connecting application's name for attribution unless overridden
with `--agent`. Destructive tools require `confirm=true`; terminal commands
require confirmation or `--yes`. Confirmation is a client interaction rule;
server authorization remains the access-control boundary.

## Releases

The repository uses the MIT license. The release builder includes it in
all npm packages and release archives. The launcher selects the native
binary; no separate MCP install or release is needed. Backend deployment
and client releases remain independent.
