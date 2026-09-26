// Package cli defines the whagons command tree.
package cli

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"os/signal"
	"strings"
	"time"

	"github.com/spf13/cobra"

	"github.com/Whagons-International/whagons-cli/internal/agentenv"
	"github.com/Whagons-International/whagons-cli/internal/buildinfo"
	"github.com/Whagons-International/whagons-cli/internal/client"
	"github.com/Whagons-International/whagons-cli/internal/config"
	"github.com/Whagons-International/whagons-cli/internal/output"
)

// App holds per-invocation state shared by commands.
type App struct {
	Flags struct {
		Profile   string
		Env       string
		APIURL    string
		AppURL    string
		Tenant    string
		ProjectID string
		APIKey    string
		Agent     string
		Format    string
		JSON      bool
		JQ        string
		Pretty    bool
		Quiet     bool
		Debug     bool
		NoColor   bool
		Yes       bool
		Timeout   time.Duration
	}
	Config  *config.File
	Printer *output.Printer

	notice chan string
	stdin  io.Reader
	stdout io.Writer
	stderr io.Writer
}

// Execute runs the CLI and returns the process exit code.
func Execute(args []string) int {
	return Run(args, os.Stdin, os.Stdout, os.Stderr)
}

// Run executes the CLI with explicit streams (used by tests and embedders).
func Run(args []string, stdin io.Reader, stdout, stderr io.Writer) int {
	app := &App{stdin: stdin, stdout: stdout, stderr: stderr}
	root := app.newRoot()
	root.SetArgs(args)
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt)
	defer stop()
	err := root.ExecuteContext(ctx)
	if app.Printer == nil {
		app.Printer = output.New(output.FormatAuto)
		app.Printer.Out, app.Printer.Err = stdout, stderr
	}
	app.flushNotice()
	if err != nil {
		if isUsageError(err) {
			err = output.Usage("%s", err.Error())
		}
		return app.Printer.ReportError(err)
	}
	return output.ExitOK
}

func isUsageError(err error) bool {
	var e *output.Error
	if errors.As(err, &e) {
		return false
	}
	message := err.Error()
	for _, prefix := range []string{"unknown command", "unknown flag", "unknown shorthand", "flag needs an argument", "invalid argument", "accepts ", "requires at least", "requires at most", "required flag"} {
		if strings.HasPrefix(message, prefix) || strings.Contains(message, prefix) {
			return true
		}
	}
	return false
}

func (a *App) newRoot() *cobra.Command {
	root := &cobra.Command{
		Use:   "whagons",
		Short: "Work with Whagons from the terminal or an AI agent",
		Long: `whagons drives Whagons through its External API. Every command runs as the
user who owns the API key, with that user's permissions, and is recorded as
"<agent> on behalf of <user>".

Start here:
  whagons auth login              sign in through the browser
  whagons guide                   how to use this CLI from an AI agent
  whagons functions search task   find any action the app can perform
  whagons tasks list --mine       everyday task commands

Output is a table on a terminal and JSON when piped. Use --json to force
JSON and --jq to filter it.`,
		Version:       buildinfo.Version,
		SilenceUsage:  true,
		SilenceErrors: true,
		PersistentPreRunE: func(cmd *cobra.Command, args []string) error {
			return a.setup(cmd)
		},
	}
	root.SetVersionTemplate("whagons {{.Version}}\n")
	root.SetOut(a.stdout)
	root.SetErr(a.stderr)

	flags := root.PersistentFlags()
	flags.StringVar(&a.Flags.Profile, "profile", "", "saved login to use (env WHAGONS_PROFILE)")
	flags.StringVar(&a.Flags.Env, "env", "", "environment: staging or production (env WHAGONS_ENV)")
	flags.StringVar(&a.Flags.APIURL, "api-url", "", "External API base URL (env WHAGONS_API_URL)")
	flags.StringVar(&a.Flags.AppURL, "app-url", "", "Whagons web app URL used for browser login (env WHAGONS_APP_URL)")
	flags.StringVarP(&a.Flags.Tenant, "tenant", "t", "", "tenant id (env WHAGONS_TENANT)")
	flags.StringVar(&a.Flags.ProjectID, "project", "", "Gonvex project id, when the gateway serves several")
	flags.StringVar(&a.Flags.APIKey, "api-key", "", "API key for this call; prefer WHAGONS_API_KEY or `auth login`")
	flags.StringVar(&a.Flags.Agent, "agent", "", "agent name recorded on every action (env WHAGONS_AGENT; detected automatically)")
	flags.StringVarP(&a.Flags.Format, "format", "o", "auto", "output: auto, json, table or raw")
	flags.BoolVar(&a.Flags.JSON, "json", false, "shorthand for --format json")
	flags.StringVar(&a.Flags.JQ, "jq", "", "filter JSON output with a jq expression")
	flags.BoolVar(&a.Flags.Pretty, "pretty", false, "indent JSON even when piped")
	flags.BoolVarP(&a.Flags.Quiet, "quiet", "q", false, "suppress informational messages")
	flags.BoolVar(&a.Flags.Debug, "debug", false, "log HTTP requests to stderr (never the key)")
	flags.BoolVar(&a.Flags.NoColor, "no-color", false, "disable colors (also NO_COLOR)")
	flags.BoolVarP(&a.Flags.Yes, "yes", "y", false, "skip confirmation prompts")
	flags.DurationVar(&a.Flags.Timeout, "timeout", 60*time.Second, "per-request timeout")
	_ = flags.MarkHidden("api-key")

	root.AddGroup(
		&cobra.Group{ID: "start", Title: "Getting started:"},
		&cobra.Group{ID: "work", Title: "Everyday commands:"},
		&cobra.Group{ID: "reference", Title: "Reference data (ids and names):"},
		&cobra.Group{ID: "power", Title: "Any action in Whagons:"},
		&cobra.Group{ID: "cli", Title: "CLI:"},
	)
	add := func(group string, commands ...*cobra.Command) {
		for _, command := range commands {
			command.GroupID = group
			root.AddCommand(command)
		}
	}
	add("start", a.authCmd(), a.whoamiCmd(), a.guideCmd())
	add("work", a.tasksCmd(), a.commentsCmd())
	add("reference", a.referenceCmds()...)
	add("work", a.assistantCmd(), a.docsCmd())
	add("power", a.functionsCmd(), a.callCmd(), a.apiCmd(), a.mcpCmd())
	add("cli", a.updateCmd(), a.versionCmd(), a.configCmd())
	root.SetHelpCommandGroupID("cli")
	root.SetCompletionCommandGroupID("cli")
	return root
}

// setup resolves config and output before any command runs.
func (a *App) setup(cmd *cobra.Command) error {
	format, err := output.ParseFormat(a.Flags.Format)
	if err != nil {
		return output.Usage("%s", err.Error())
	}
	if a.Flags.JSON {
		format = output.FormatJSON
	}
	a.Printer = output.New(format)
	a.Printer.Out, a.Printer.Err = a.stdout, a.stderr
	if a.stdout != io.Writer(os.Stdout) {
		// Captured output (tests, embedding) is never a terminal.
		a.Printer.SetTTY(false, false)
	}
	a.Printer.JQ = a.Flags.JQ
	a.Printer.Pretty = a.Flags.Pretty
	a.Printer.Quiet = a.Flags.Quiet
	if a.Flags.NoColor {
		a.Printer.NoColor = true
	}
	cfg, err := config.Load()
	if err != nil {
		return &output.Error{Code: "config_error", Message: err.Error(), Exit: output.ExitGeneral}
	}
	a.Config = cfg
	if !isCommand(cmd, "update", "version", "completion", "help", "__complete") {
		a.maybeNotifyUpdate()
	}
	return nil
}

func isCommand(cmd *cobra.Command, names ...string) bool {
	for c := cmd; c != nil; c = c.Parent() {
		for _, name := range names {
			if c.Name() == name {
				return true
			}
		}
	}
	return false
}

func (a *App) overrides() config.Overrides {
	return config.Overrides{
		Profile:     a.Flags.Profile,
		Environment: a.Flags.Env,
		APIURL:      a.Flags.APIURL,
		AppURL:      a.Flags.AppURL,
		Tenant:      a.Flags.Tenant,
		ProjectID:   a.Flags.ProjectID,
		APIKey:      a.Flags.APIKey,
		Agent:       a.Flags.Agent,
	}
}

// resolve returns the effective settings.
func (a *App) resolve() (*config.Resolved, error) {
	resolved, err := a.Config.Resolve(a.overrides())
	if err != nil {
		return nil, output.Usage("%s", err.Error())
	}
	return resolved, nil
}

// agent returns who is calling, for attribution.
func (a *App) agent(resolved *config.Resolved) agentenv.Agent {
	explicit := a.Flags.Agent
	if explicit == "" && resolved != nil && os.Getenv("WHAGONS_AGENT") == "" {
		// A saved profile agent only applies when nothing is detected, so a
		// login made from Claude Code still reports Codex when Codex runs it.
		detected := agentenv.Detect("", output.Interactive())
		if (detected.ID == "agent" || detected.ID == "human") && resolved.Agent != "" {
			return agentenv.Agent{Name: resolved.Agent, ID: "profile", Source: "profile"}
		}
		return detected
	}
	return agentenv.Detect(explicit, output.Interactive())
}

// client builds an authenticated API client.
func (a *App) client() (*client.Client, *config.Resolved, error) {
	resolved, err := a.resolve()
	if err != nil {
		return nil, nil, err
	}
	if err := a.enforceMinimum(resolved); err != nil {
		return nil, nil, err
	}
	c := a.newClient(resolved)
	return c, resolved, nil
}

func (a *App) newClient(resolved *config.Resolved) *client.Client {
	c := client.New(resolved.APIURL, resolved.APIKey, resolved.Tenant)
	c.ProjectID = resolved.ProjectID
	c.Agent = a.agent(resolved)
	c.HTTP.Timeout = a.Flags.Timeout
	if a.Flags.Debug {
		c.Debug = a.stderr
	}
	c.OnNotice = func(message string) {
		if !a.Flags.Quiet {
			fmt.Fprintln(a.stderr, "warning: "+message)
		}
	}
	return c
}

// print renders a result with optional table columns.
func (a *App) print(value any, columns ...output.Column) error {
	if len(columns) == 0 {
		return a.Printer.Result(value, nil)
	}
	return a.Printer.Result(value, columns)
}

// confirm asks before destructive work. Non-interactive runs need --yes.
func (a *App) confirm(prompt string) error {
	if a.Flags.Yes {
		return nil
	}
	if !output.Interactive() {
		return &output.Error{Code: "confirmation_required", Message: prompt + " requires confirmation", Hint: "re-run with --yes", Exit: output.ExitUsage}
	}
	fmt.Fprintf(a.stderr, "%s [y/N]: ", prompt)
	var answer string
	fmt.Fscanln(a.stdin, &answer)
	switch strings.ToLower(strings.TrimSpace(answer)) {
	case "y", "yes", "s", "si", "sí":
		return nil
	}
	return &output.Error{Code: "aborted", Message: "aborted", Exit: output.ExitGeneral}
}
