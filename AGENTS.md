# Working on the whagons CLI

Read [docs/design.md](docs/design.md) first. It holds the interface contracts
for the shared CLI/MCP implementation and the versioned Whagons API.

## Layout

| Path | What |
|---|---|
| `cmd/whagons` | entry point |
| `internal/cli` | cobra commands; `Run(args, stdin, stdout, stderr)` for tests and embedding |
| `internal/client` | HTTP client for `/api/v1`; no CLI imports, reused by the MCP server |
| `internal/client/operations.go` | the gateway operations the CLI uses (consumer contract) |
| `internal/output` | JSON/table rendering, `--jq`, error JSON, exit codes |
| `internal/schema` | Gonvex portable schemas: coercion, signatures, examples |
| `internal/config` | profiles, environments, precedence |
| `internal/update` | npm-registry releases and self-update |
| `npm/`, `scripts/release.mjs`, `install/` | distribution |
| `contract/gateway-operations.json` | generated from `client.Operations`; the gateway repo checks it |

## Compatibility rules (public contract)

Agents and scripts depend on this CLI. Do not break them.

- Command names, flags, exit codes, and the JSON error shape
  `{"error":{"code","message","hint","status","requestId","exitCode"}}` are
  public. Renaming a command or flag: keep the old one as a hidden alias with
  cobra's `Deprecated` for at least two minor releases.
- JSON output is whatever the API returns; do not reshape it. Table-only
  enrichment (names instead of ids) happens only in table mode.
- Any new gateway endpoint goes into `client.Operations` in the same change.
  The end-to-end tests fail if a command calls an unregistered endpoint. Then
  regenerate the contract (`UPDATE_CONTRACT=1 go test ./internal/client -run TestContractFile`)
  and copy it to the gateway repo as `contracts/consumers/whagons-cli.json`.
- Mark endpoints newer than `/api/v1` 1.0.0 `Optional` when the CLI can fall
  back on older servers (legacy production `/api/v1` has functions but no
  meta, describe or device login).
- Tolerate unknown response fields and both `mutation`/`reducer` kinds.

## Tests

`go test ./...` runs unit tests and end-to-end tests against an in-process fake
gateway (`internal/cli/cli_test.go`). Add a case there for every new command.
`gofmt -l .` and `go vet ./...` must be clean.

`e2e/live.sh` runs the CLI against a real stack (staging by default): browser
login through Playwright, then create, read, update, comment, MCP, history
attribution, delete and logout. Run it after upgrading the Gonvex runtime, the
gateway, or before a release; the fake gateway cannot catch server drift.
Setup once with `cd e2e && npm run setup`, then
`E2E_EMAIL=… E2E_PASSWORD=… W=./whagons e2e/live.sh`. The user must be allowed
to approve CLI logins in `E2E_TENANT` (default `whagons`).

## Releasing

1. Update `CHANGELOG.md` and run `e2e/live.sh` with the new build.
2. `git tag vX.Y.Z && git push origin vX.Y.Z`. The release workflow builds all
   platforms, attaches archives and checksums to the GitHub release, and
   publishes to npm when the `NPM_TOKEN` secret is set.
3. Without CI publishing: `node scripts/release.mjs X.Y.Z --publish` on a
   machine logged in to npm (publishes platform packages, then `whagons`).
4. To force old CLIs to upgrade, raise `GATEWAY_CLI_MINIMUM_VERSION` on the
   gateway. Raise `GATEWAY_CLI_LATEST_VERSION` to show update notices.

## Public repository

The terminal CLI and stdio MCP server ship together under MIT. Keep the
primary install command `npm install -g whagons`; do not create a second MCP
package or duplicate its command logic. Use the Whagons External API, not
private app bindings or direct Gonvex SDK sessions.

Do not commit credentials, saved profiles, private infrastructure settings,
customer data or live-test artifacts. Run the source and history scans in
`SECURITY.md` before publication. Every npm package and release archive must
include `LICENSE` and use the MIT package metadata.
