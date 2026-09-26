# Whagons CLI: design and interface contracts

Status: implemented for the Gonvex v2 **staging** stack (September 2026).

The `whagons` CLI lets a person or an AI agent do anything in Whagons that the
signed-in user can do in the web app, with that user's permissions. Every
action is recorded as "<agent> on behalf of <user>". The CLI is also the
intended base for the future Whagons MCP server: `internal/client` is a plain
Go package with no CLI dependencies.

## Architecture

```
whagons CLI ──HTTPS /api/v1──▶ whagons-api-gateway ──WebSocket──▶ Gonvex runtime ──▶ tenant DB
  API key (whg_live_…)           │ service principal (gvx_svc_)
  X-Whagons-Agent                │   apiKeys.authenticate {keyHash}
                                 │   control.servicePrincipals.delegate {member, actor}
                                 │   GET /dev/manifest (function catalog)
                                 └ member session per (tenant, member, key, agent):
                                     REST routes, externalApi.invoke {path,args}
web app /cli/authorize ──HTTPS──▶ gateway device-login endpoints (approve with a fresh key)
```

| Component | Repo | Role |
|---|---|---|
| CLI | `Whagons-International/whagons-cli` (Go) | Commands, auth, output, releases (npm, curl, PowerShell) |
| Gateway | `Whagons-International/whagons-api-gateway` (Rust) | Public `/api/v1`: REST routes, generic functions, device login, meta |
| Framework | `Whagons-International/gonvex` (`staging`) | Service principals, delegation actor, manifest access for services |
| Module + web + docs | `Whagons-International/whagons5-client` (`staging`) | `externalApi.invoke`, key auth fields, attribution, `/cli/authorize`, docs |

## 1. Framework contract (Gonvex runtime)

### 1.1 Service principal manifest access

`GONVEX_SERVICE_PRINCIPALS` entries accept `"manifest": true` (default
false). Such a principal may call

```
GET /dev/manifest?project=<id>
Authorization: Bearer gvx_svc_…
```

for any project in its `projects` list. The response is the existing manifest
response without `schema` and `visibility`:

```json
{"project":"<id>","functions":{"<path>":{…manifest function…}},"module":{"hash":"…","generation":8}}
```

Any other principal, or a project outside the list, gets 403.

### 1.2 Delegation actor

`control.servicePrincipals.delegate` accepts an optional `actor`:

```json
{"accountId":"…","memberId":"…","reason":"api-key:<keyId>","expiresInSeconds":900,
 "actor":{"kind":"agent","name":"Claude Code 2.1.282","reference":"apiKey:<keyId>"}}
```

- `kind`: 1-32 chars of `[a-z0-9_-]`. The gateway sends `agent`.
- `name`: 1-120 printable characters.
- `reference`: optional, at most 200 characters.

The runtime stores the actor on the grant. A member session redeemed from a
service-principal grant is a **delegated session**:

- Its direct invocations use channel `api` and root channel `api` (browser
  sessions keep `ui`).
- Every invocation (including nested `ctx.functions.invoke` calls, whose
  channel is `agent`) exposes

  ```ts
  ctx.invocation.delegation = {
    principal: "whagons-api-gateway",           // service principal id
    actor: { kind: "agent", name: "Claude Code 2.1.282", reference: "apiKey:<keyId>" } | null,
  } | null
  ```

  `delegation` is `null` for non-delegated sessions. Functions treat it as
  host-authenticated: only the runtime sets it.

## 2. Whagons module contract

- `externalApi.invoke` (Action, agent profile, `functions: true`, not in the
  agent catalog). Args `{path: string, args?: object}`; returns the target's
  result. It refuses to run unless `ctx.invocation.rootChannel === "api"`
  and `ctx.invocation.delegation` is set. It refuses paths starting with
  `apiKeys.`, `externalApi.`, `internal.`, `testing.`, `control.`, `__local.`,
  and `assistant.invokeFunction`. It calls
  `ctx.functions.invoke({path, args, artifactHash: ctx.invocation.artifactHash})`,
  so the target runs with the member's normal authorization.
- `apiKeys.authenticate` additionally returns `keyName` and `keyHint`
  (additive).
- `apiKeys.create` refuses `channel === "api"` or `rootChannel === "api"`, so
  a key can never mint keys.
- Attribution: when `ctx.invocation.delegation?.actor` is set,
  - task logs get `newValues.agentName` and `newValues.onBehalfOfUserId`,
  - notes created without an explicit author kind get `authorKind: "agent"`,
    `authorName: <actor name>`, `source: "api"`,
  - tasks created without an explicit `createdVia` get
    `createdVia: "external_agent"`.
  The web app renders these as "<agent> on behalf of <user>".

## 3. Gateway contract (`/api/v1`, OpenAPI 1.1.0)

All existing 1.0.0 operations are unchanged. Additions:

| Method | Path | Auth | Purpose |
|---|---|---|---|
| GET | `/api/v1/meta` | none | Versions, features, CLI version policy |
| GET | `/api/v1/functions` | `ext:read` | Catalog: `[{path, kind, runtimeKind, description, module, confirmation, tags, args?, returns?}]`; `?q=`, `?kind=`, `?include=schema` |
| GET | `/api/v1/functions/{path}` | `ext:read` | One entry with `args` and `returns` schemas |
| POST | `/api/v1/functions` | by kind | `{path, args}` → `{value}`; queries need `ext:read`, mutations and actions `ext:tasks:write` |
| DELETE | `/api/v1/me/key` | any valid key | Revoke the calling key (CLI logout) |
| POST | `/api/v1/cli/login` | none | Start a device login |
| POST | `/api/v1/cli/login/token` | none | Poll with `{deviceCode}` |
| GET | `/api/v1/cli/login/{userCode}` | none | Details shown on the approval page |
| POST | `/api/v1/cli/login/{userCode}/approve` | the new key | Attach a freshly created key |
| POST | `/api/v1/cli/login/{userCode}/deny` | none | Refuse the login |

`GET /api/v1/me/tenants` entries gain `keyId`, `keyName`, `keyHint`,
`expiresAt`, `accountId`, `permissions` (additive; the schema already allowed
extra properties).

`kind` in the catalog uses the 1.0 vocabulary (`query`, `mutation`, `action`)
so clients written for the legacy Go `/api/v1/functions` keep working;
`runtimeKind` carries the Gonvex v2 name (`reducer`). The catalog contains the
module's interactive, non-internal functions minus the denied prefixes above.

Request headers the gateway reads:

- `X-Whagons-Agent`: attribution label, printable ASCII, at most 100 chars.
  Falls back to the key name.
- `X-Whagons-Client`: `whagons-cli/<version>`, logged for support.
- `Idempotency-Key`: for writes. The gateway replays the stored response for a
  repeated key from the same API key within 10 minutes.

Response headers: `X-Whagons-Api-Version: 1.1.0` on every response.

### Device login

```
POST /api/v1/cli/login
{"client":"whagons-cli","clientVersion":"0.1.0","agent":"Claude Code 2.1.282","agentId":"claude-code",
 "hostname":"arch3","os":"linux/amd64","tenant":"whagons"}            (all optional)
→ 200 {"deviceCode":"<64 hex>","userCode":"WXYZ-2345",
       "verificationUri":"https://staging.whagons.com/cli/authorize",
       "verificationUriComplete":"https://staging.whagons.com/cli/authorize?code=WXYZ-2345&tenant=whagons",
       "expiresIn":600,"interval":2}

POST /api/v1/cli/login/token {"deviceCode":"…"}
→ 400 {"error":{"code":"authorization_pending"}} | slow_down | expired_token | access_denied
→ 200 {"apiKey":"whg_live_…","tenantId":"whagons","projectId":"…","keyId":"…","keyName":"…",
       "scopes":["*"],"expiresAt":1790000000000,
       "user":{"id":"<member id>","email":"…","name":"…"},"appUrl":"https://whagons.staging.whagons.com"}
       (delivered once, then forgotten)

GET  /api/v1/cli/login/WXYZ-2345
→ 200 {"userCode":"WXYZ-2345","status":"pending","client":"whagons-cli","clientVersion":"0.1.0",
       "agent":"Claude Code 2.1.282","hostname":"arch3","os":"linux/amd64","tenant":"whagons",
       "createdAt":…,"expiresAt":…}

POST /api/v1/cli/login/WXYZ-2345/approve
     Authorization: Bearer <freshly created key>, X-Gonvex-Tenant-Id: <tenant>
     {"keyId":"<id from apiKeys.create>"}
→ 200 {"ok":true} | 401 bad key | 404 unknown code | 409 not pending

POST /api/v1/cli/login/WXYZ-2345/deny → 200 {"ok":true}
```

User codes use the alphabet `BCDFGHJKLMNPQRSTVWXZ` (no vowels, no look-alike
digits), 8 characters shown as `XXXX-XXXX`; lookups ignore case, spaces and
dashes. Device codes are 32 random bytes. Sessions live in gateway memory for
10 minutes; a gateway restart cancels pending logins. Start requests are rate
limited per client IP.

## 4. Web approval page

`/cli/authorize?code=<userCode>[&tenant=<hint>]` on the landlord host
(`staging.whagons.com`) asks the signed-in account to pick a tenant and moves
to the same path on the tenant host. On the tenant host it shows the agent,
hostname, OS and code from `GET /cli/login/{code}`, the key lifetime (default
90 days), and Approve / Deny. Approve calls `apiKeys.create` with
`name: "<agent> on <hostname> (Whagons CLI)"` and scopes `["*"]`, then
`POST …/approve` with the new key; if that fails it revokes the key. The page
only talks to the gateway URL built into the app (`VITE_WHAGONS_API_URL`),
never to a URL taken from the query string.

## 5. Versioning and compatibility

- `/api/v1` is additive only: new operations and new response fields bump the
  OpenAPI `info.version` minor (1.0.0 → 1.1.0). Removing or changing an
  operation, parameter or field requires `/api/v2`.
- The gateway pins its OpenAPI file with a SHA-256 (`openapi/whagons-v1.json.sha256`);
  the docs site serves the same file.
- `GET /api/v1/meta` publishes `cli.minimum` and `cli.latest`. The CLI warns
  when it is older than `latest` and refuses to run below `minimum`
  (exit code 9).
- Consumer contracts: `whagons5-client/contracts/consumers/*.json` list every
  module function the gateway and CLI depend on, with the arguments they send.
  `pnpm contracts:consumers` fails a staging PR that removes such a function,
  changes its kind, adds a required argument, or removes an argument a
  consumer sends. The failure names the consumer and what to update.
- The CLI tolerates unknown response fields, accepts both `mutation` and
  `reducer`, and falls back gracefully when an endpoint is missing (legacy
  production `/api/v1` has functions but no meta, describe or device login).
- CLI exit codes, JSON error shape and command names are public contract;
  renamed commands keep a hidden deprecated alias for at least two minor
  releases.

## 6. Security notes

- Keys act only as their creator, with the creator's current permissions and
  visibility, re-checked on every delegation.
- Keys cannot mint or re-enable keys (`apiKeys.*` denied through functions,
  `apiKeys.create` refuses the api channel).
- Destructive functions (`confirmation: destructive`) need `--yes` in the CLI
  when not interactive.
- The config file is mode 0600 in a 0700 directory. `--debug` never prints
  keys. `auth logout` revokes the key on the server.
- Device-login phishing: the approval page shows the agent, host, OS and code
  and warns the user to approve only logins they started.

## 7. Rollout order

1. Gonvex `staging`: service principals + delegation actor + manifest access;
   configure `GONVEX_SERVICE_PRINCIPALS` on the staging runtime.
2. whagons5-client `staging`: module functions, attribution, approval page,
   consumer contracts, docs.
3. Gateway 1.1.0 at `https://api.staging.whagons.com`.
4. Docs at `https://docs.staging.whagons.com` (CLI page, install scripts).
5. CLI release (npm `whagons`, GitHub release, curl/PowerShell installers).
