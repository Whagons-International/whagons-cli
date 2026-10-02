# Whagons CLI and MCP

The Whagons command line. It does what you can do in the Whagons web app,
from a terminal, a script, or an AI agent. Every command runs as the user who
approved the login, with that user's permissions, and Whagons records each
change as "<agent> on behalf of <user>".

This release targets the Gonvex v2 **staging** stack
(`https://api.staging.whagons.com`). Production (`--env production`) accepts
API keys; browser login arrives there with the staging cutover.

## Install CLI and MCP together

One package installs the terminal CLI and the MCP server on macOS, Linux and
Windows. With Node.js 16 or later:

```sh
npm install -g whagons
```

Log in once with `whagons auth login`. Use terminal commands directly, or
configure your AI app to run `whagons mcp`. Both share the same saved login,
permissions and implementation. There is no separate MCP package.

For a one-off MCP session without a global installation, after logging in
with `npx -y whagons auth login`:

```json
{ "mcpServers": { "whagons": { "command": "npx", "args": ["-y", "whagons", "mcp"] } } }
```

Standalone installation without Node.js, on macOS and Linux:

```sh
curl -fsSL https://docs.staging.whagons.com/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://docs.staging.whagons.com/install.ps1 | iex
```

All install paths provide the same binary from the npm registry. npm verifies
package integrity; the standalone installers check sha512 when supported.
`whagons update` upgrades in place.

## Log in

```sh
whagons auth login
```

The CLI shows a code and opens Whagons in your browser. Sign in, pick the
tenant, check the code, and approve. Whagons creates an API key for this CLI
(your role needs the Integrations permission to create keys).

Agents without a browser:

```sh
whagons auth login --no-wait --json   # prints the approval link and code
whagons auth wait                     # after the person approves
```

With an existing key (Settings → Integrations → API keys):

```sh
printf '%s' "$KEY" | whagons auth login --with-token --tenant whagons
```

`whagons whoami` shows who you act as. `whagons auth logout` revokes the key.

## Use it

```sh
whagons tasks list --mine
whagons tasks list --workspace Desarrollo --status "en progreso"
whagons tasks create --name "Revisar aire" --workspace Mantenimiento --assign me --due tomorrow
whagons tasks update 3465 --status "en revisión"
whagons tasks comment 3465 "Revisado en sitio"
whagons tasks logs 3465
```

Tasks take a board number (3465) or an id. Workspaces, statuses, priorities,
teams, spots, templates, tags and users take an id or a name, ignoring case
and accents.

Anything else the app can do is in the function catalog:

```sh
whagons functions search approval
whagons functions describe tasks.updateByNumericId
whagons call tasks.updateByNumericId -a numericId:=3465 -a updates:='{"name":"Nuevo"}'
```

`-a key=value` values are converted to the type the function expects;
`key:=JSON` passes raw JSON. Destructive functions ask for confirmation, or
need `--yes` when nobody is at the terminal. `whagons api GET tasks` calls the
REST API directly.

## For AI agents

Run `whagons guide` first. It explains login, discovery, output and exit codes
in a page an agent can read in one pass.

- Output is JSON when piped, a table on a terminal. `--json` forces JSON and
  `--jq '<expr>'` filters it.
- Errors are JSON on stderr: `{"error":{"code","message","hint","status","exitCode"}}`.
- The agent name comes from `--agent`, `WHAGONS_AGENT`, or is detected
  (Claude Code, Codex, Cursor, Gemini CLI, OpenCode and others).

MCP: `whagons mcp` serves the same tools over stdio.

```json
{ "mcpServers": { "whagons": { "command": "whagons", "args": ["mcp"] } } }
```

## Exit codes

| Code | Meaning |
|---|---|
| 0 | success |
| 1 | error |
| 2 | usage error |
| 3 | not logged in, or the key is invalid, expired or revoked |
| 4 | forbidden |
| 5 | not found |
| 6 | invalid input or conflict |
| 7 | rate limited |
| 8 | server or network error |
| 9 | the server needs a newer CLI (`whagons update`) |

## Configuration

Logins are saved as profiles in `~/.config/whagons/config.json` (mode 0600;
`%AppData%\whagons` on Windows, `~/Library/Application Support/whagons` on
macOS). Flags beat environment variables, which beat the profile.

| Variable | Purpose |
|---|---|
| `WHAGONS_API_KEY`, `WHAGONS_TENANT` | Use a key without saving it |
| `WHAGONS_PROFILE` | Saved login to use (`--profile`) |
| `WHAGONS_ENV` | `staging` (default) or `production` (`--env`) |
| `WHAGONS_API_URL`, `WHAGONS_APP_URL` | Custom gateway or web app |
| `WHAGONS_AGENT` | Agent name recorded on changes (`--agent`) |
| `WHAGONS_CONFIG_DIR` | Config directory |
| `WHAGONS_NO_UPDATE_CHECK` | Skip the daily release check |

## Compatibility

The CLI only uses the versioned `/api/v1` API. The operations it depends on
are listed in [`contract/gateway-operations.json`](contract/gateway-operations.json);
the gateway's CI checks that file, so a server change cannot silently break a
released CLI. `GET /api/v1/meta` publishes the oldest supported CLI version;
older CLIs stop with exit code 9. Details: [docs/design.md](docs/design.md).

## Development

```sh
go test ./...                           # unit and end-to-end tests (fake gateway)
E2E_EMAIL=… E2E_PASSWORD=… e2e/live.sh  # against real staging (see AGENTS.md)
go run ./cmd/whagons --help
node scripts/release.mjs 0.2.0          # build every platform into dist/
node scripts/release.mjs 0.2.0 --publish
```

See [AGENTS.md](AGENTS.md) before changing commands or API usage.

## License and contributions

CLI and MCP source code are licensed under [MIT](LICENSE). This license
covers this repository, not the hosted Whagons service or its backend.
See [CONTRIBUTING.md](CONTRIBUTING.md) for local development and
[SECURITY.md](SECURITY.md) for private vulnerability reporting.
