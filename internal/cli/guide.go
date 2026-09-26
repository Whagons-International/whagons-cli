package cli

import (
	"io"

	"github.com/spf13/cobra"

	"github.com/Whagons-International/whagons-cli/internal/output"
)

// agentGuide is printed by `whagons guide`. Keep it short and exact: agents
// read all of it before their first command.
const agentGuide = `# Using the whagons CLI as an agent

You act for a Whagons user. Every call runs with that user's permissions and
Whagons records it as "<agent> on behalf of <user>". Do only what the user
asked for.

## 1. Check the login

    whagons whoami --json

- Exit code 0 and "verified": true: ready.
- Exit code 3: not logged in. Start a browser login the user approves:

      whagons auth login --no-wait --json

  Show the user the "verificationUriComplete" link and the "userCode". After
  they approve, run:

      whagons auth wait

  If the user has an API key instead:
  printf '%s' "$KEY" | whagons auth login --with-token --tenant <tenant>

## 2. Everyday tasks

    whagons tasks list --mine
    whagons tasks list --workspace "<name>" --status "<name>" --search "<text>"
    whagons tasks get 3465
    whagons tasks create --name "…" --workspace "<name>" [--priority …] [--assign me] [--due tomorrow]
    whagons tasks update 3465 --status "<status name>"
    whagons tasks comment 3465 "<text>"
    whagons tasks assign 3465 me
    whagons tasks logs 3465

A task is its board number (3465) or its id. Numbers are for people: when
you change a task you found or created, pass its id ("taskId" in create
output, "_id" in lists). Workspaces, statuses, priorities, teams, spots,
templates, tags and users accept an id or a name (accents and case are
ignored). "me" means the logged-in user.

Reference data: whagons workspaces | statuses | priorities | categories |
teams | users | spots | tags | templates | custom-fields.

## 3. Anything else the app can do

The function catalog has every query, mutation and action of the web app.

    whagons functions search <words>        # find candidates
    whagons functions describe <path>       # arguments, result, example
    whagons call <path> -a key=value -a other:='{"json":true}'
    whagons call <path> -d '{"json":"object"}'   # or -d @args.json, -d -

-a values are converted to the types the function expects. Use key:=JSON for
arrays and objects. Functions marked "destructive" need --yes; confirm with the
user first. --dry-run prints the request without sending it.

Raw REST: whagons api GET tasks -Q assignedToMe=true (see whagons api --help).

## 4. Output

- Piped output is JSON (one line). Add --pretty to indent, or --jq '<expr>' to
  filter, e.g. --jq '.[] | {id, name}'.
- Errors go to stderr as {"error":{"code","message","hint","status","exitCode"}}.
- Lists: add --all to fetch every page.

## 5. Exit codes

0 ok, 1 error, 2 usage, 3 not logged in or bad key, 4 forbidden,
5 not found, 6 invalid or conflict, 7 rate limited (retry later),
8 server or network, 9 CLI too old (run whagons update).

## 6. Rules

- Never print or store the API key (whagons auth token) in chat, commits or logs.
- Read before you write: get the task, then change it.
- For bulk changes, list what you will change and confirm with the user.
- Search the docs when unsure how a feature works:
  whagons docs search <words> and whagons docs read <path>.
`

func (a *App) guideCmd() *cobra.Command {
	return &cobra.Command{
		Use:     "guide",
		Aliases: []string{"agent-guide", "agents"},
		Short:   "How to use this CLI from an AI agent (read this first)",
		Args:    cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			if a.Printer.Effective() == output.FormatJSON && a.Printer.JQ == "" && !a.Printer.StdoutIsTTY() && a.Flags.JSON {
				return a.print(map[string]any{"guide": agentGuide})
			}
			_, err := io.WriteString(a.stdout, agentGuide)
			return err
		},
	}
}
