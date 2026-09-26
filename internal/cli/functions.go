package cli

import (
	"encoding/json"
	"fmt"
	"sort"
	"strings"

	"github.com/spf13/cobra"

	"github.com/Whagons-International/whagons-cli/internal/client"
	"github.com/Whagons-International/whagons-cli/internal/output"
	"github.com/Whagons-International/whagons-cli/internal/schema"
)

var functionColumns = []output.Column{
	{Header: "path", Path: "path", Max: 48},
	{Header: "kind", Path: "kind"},
	{Header: "confirm", Path: "confirmation"},
	{Header: "description", Path: "description", Max: 80},
}

func (a *App) functionsCmd() *cobra.Command {
	cmd := &cobra.Command{
		Use:     "functions",
		Aliases: []string{"fn", "function"},
		Short:   "Discover every action Whagons exposes (1000+ functions)",
		Long: `The function catalog is everything the Whagons web app can do: queries that
read data, mutations that change it, and actions. Your API key can call any
of them, with your permissions. Search the catalog, read a function's
arguments, then run it with ` + "`whagons call`" + `.`,
		Example: `  whagons functions search approval
  whagons functions list --kind query --search workspace
  whagons functions describe tasks.updateByNumericId
  whagons call tasks.getByNumericId -a id=3465`,
	}
	cmd.AddCommand(a.functionsListCmd(), a.functionsSearchCmd(), a.functionsDescribeCmd())
	return cmd
}

func (a *App) functionsListCmd() *cobra.Command {
	var q client.FunctionQuery
	cmd := &cobra.Command{
		Use:     "list",
		Aliases: []string{"ls"},
		Short:   "List callable functions",
		Args:    cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			return a.listFunctions(cmd, q)
		},
	}
	cmd.Flags().StringVarP(&q.Search, "search", "s", "", "only functions whose path, description or tags contain every word")
	cmd.Flags().StringVar(&q.Kind, "kind", "", "query, mutation or action")
	cmd.Flags().BoolVar(&q.IncludeSchema, "schema", false, "include argument and result schemas")
	return cmd
}

func (a *App) functionsSearchCmd() *cobra.Command {
	var kind string
	cmd := &cobra.Command{
		Use:   "search <words>...",
		Short: "Find functions by words in their path, description or tags",
		Args:  cobra.MinimumNArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			return a.listFunctions(cmd, client.FunctionQuery{Search: strings.Join(args, " "), Kind: kind})
		},
	}
	cmd.Flags().StringVar(&kind, "kind", "", "query, mutation or action")
	return cmd
}

func (a *App) listFunctions(cmd *cobra.Command, q client.FunctionQuery) error {
	c, _, err := a.client()
	if err != nil {
		return err
	}
	functions, err := c.ListFunctions(cmd.Context(), q)
	if err != nil {
		return err
	}
	if len(functions) == 0 && q.Search != "" {
		a.Printer.Info("No functions match %q. Try fewer or different words.", q.Search)
	}
	return a.print(functions, functionColumns...)
}

func (a *App) functionsDescribeCmd() *cobra.Command {
	return &cobra.Command{
		Use:     "describe <path>",
		Aliases: []string{"show", "info"},
		Short:   "Show a function's arguments, result and an example call",
		Args:    cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			c, _, err := a.client()
			if err != nil {
				return err
			}
			function, err := c.GetFunction(cmd.Context(), args[0])
			if err != nil {
				return err
			}
			described := describe(function)
			if a.Printer.WantsJSON() {
				return a.print(described)
			}
			return a.printDescription(described)
		},
	}
}

type functionDescription struct {
	Path         string             `json:"path"`
	Kind         string             `json:"kind"`
	Description  string             `json:"description,omitempty"`
	Confirmation string             `json:"confirmation,omitempty"`
	Tags         []string           `json:"tags,omitempty"`
	Signature    string             `json:"signature"`
	Returns      string             `json:"returns,omitempty"`
	Parameters   []schema.Parameter `json:"parameters"`
	ExampleArgs  any                `json:"exampleArgs"`
	Example      string             `json:"example"`
	Args         json.RawMessage    `json:"args,omitempty"`
	Result       json.RawMessage    `json:"result,omitempty"`
}

func describe(function *client.Function) functionDescription {
	argsSchema, _ := schema.Parse(function.Args)
	resultSchema, _ := schema.Parse(function.Returns)
	example := schema.Example(argsSchema)
	d := functionDescription{
		Path:         function.Path,
		Kind:         function.Kind,
		Description:  function.Description,
		Confirmation: function.Confirmation,
		Tags:         function.Tags,
		Signature:    schema.Signature(argsSchema),
		Parameters:   schema.Parameters(argsSchema),
		ExampleArgs:  example,
		Args:         function.Args,
		Result:       function.Returns,
	}
	if resultSchema != nil {
		d.Returns = schema.Signature(resultSchema)
	}
	if d.Parameters == nil {
		d.Parameters = []schema.Parameter{}
	}
	d.Example = exampleCommand(function, example)
	return d
}

func exampleCommand(function *client.Function, example any) string {
	var b strings.Builder
	b.WriteString("whagons call ")
	b.WriteString(function.Path)
	if object, ok := example.(map[string]any); ok {
		keys := make([]string, 0, len(object))
		for key := range object {
			keys = append(keys, key)
		}
		sort.Strings(keys)
		for _, key := range keys {
			switch value := object[key].(type) {
			case string:
				b.WriteString(" -a " + key + "=" + shellQuote(value))
			default:
				data, _ := json.Marshal(value)
				b.WriteString(" -a " + key + ":=" + shellQuote(string(data)))
			}
		}
	}
	if function.Confirmation == "destructive" {
		b.WriteString(" --yes")
	}
	return b.String()
}

func shellQuote(value string) string {
	if value != "" && !strings.ContainsAny(value, " \t\n'\"\\$`!*?[]{}()<>|&;#~") {
		return value
	}
	return "'" + strings.ReplaceAll(value, "'", `'\''`) + "'"
}

func (a *App) printDescription(d functionDescription) error {
	w := a.stdout
	fmt.Fprintf(w, "%s  (%s", d.Path, d.Kind)
	if d.Confirmation != "" && d.Confirmation != "none" {
		fmt.Fprintf(w, ", %s", d.Confirmation)
	}
	fmt.Fprintln(w, ")")
	if d.Description != "" {
		fmt.Fprintln(w, d.Description)
	}
	fmt.Fprintln(w)
	if len(d.Parameters) == 0 {
		fmt.Fprintln(w, "Arguments: none")
	} else {
		fmt.Fprintln(w, "Arguments:")
		width := 0
		for _, p := range d.Parameters {
			if len(p.Name) > width {
				width = len(p.Name)
			}
		}
		for _, p := range d.Parameters {
			need := "optional"
			if p.Required {
				need = "required"
			}
			fmt.Fprintf(w, "  %-*s  %-8s  %s\n", width, p.Name, need, p.Type)
		}
	}
	if d.Returns != "" {
		fmt.Fprintf(w, "\nReturns: %s\n", d.Returns)
	}
	fmt.Fprintf(w, "\nExample:\n  %s\n", d.Example)
	return nil
}

func (a *App) callCmd() *cobra.Command {
	var (
		in     argInput
		data   string
		dryRun bool
	)
	cmd := &cobra.Command{
		Use:   "call <path> [JSON]",
		Short: "Run any Whagons function as your user",
		Long: `Run a function from the catalog (` + "`whagons functions search …`" + `) with your
permissions. Arguments come from a JSON object, a file, stdin, or -a flags:

  -d '{"k": 1}'    JSON object (also as the second argument; -d @file, -d -)
  -a key=value     value is converted to the type the function expects
  -a key:=JSON     raw JSON (numbers, booleans, arrays, objects)
  -a a.b=value     nested object fields

Functions marked destructive need --yes when no one is at a terminal.`,
		Example: `  whagons call workspaces.list
  whagons call tasks.getByNumericId -a id=3465
  whagons call tasks.listWindow -d '{"offset": 0, "limit": 20, "search": "leak"}'
  whagons call taskResources.listTaskNotes -a taskId=<task id>
  whagons call tasks.updateByNumericId -a numericId:=3465 -a updates:='{"name":"New title"}'
  echo '{"id": 3465}' | whagons call tasks.getByNumericId -
  whagons call tasks.remove -a numericId:=3465 --yes`,
		Args: cobra.RangeArgs(1, 2),
		ValidArgsFunction: func(cmd *cobra.Command, args []string, toComplete string) ([]string, cobra.ShellCompDirective) {
			return nil, cobra.ShellCompDirectiveNoFileComp
		},
		RunE: func(cmd *cobra.Command, args []string) error {
			path := strings.TrimSpace(args[0])
			if len(args) == 2 {
				in.JSON = args[1]
			}
			if data != "" {
				if len(args) == 2 {
					return output.Usage("pass the JSON arguments once: as the second argument or with --data")
				}
				if file, ok := strings.CutPrefix(data, "@"); ok {
					if in.File != "" {
						return output.Usage("use --data @file or --args-file, not both")
					}
					in.File = file
				} else {
					in.JSON = data
				}
			}
			c, _, err := a.client()
			if err != nil {
				return err
			}
			// The catalog entry types -a values and says whether the call is
			// destructive. With --yes and a ready JSON body it is not needed.
			var function *client.Function
			if len(in.Pairs) > 0 || !a.Flags.Yes || dryRun {
				function, err = c.GetFunction(cmd.Context(), path)
				if err != nil {
					return err
				}
			}
			var argsSchema *schema.Schema
			if function != nil {
				argsSchema, _ = schema.Parse(function.Args)
			}
			callArgs, err := in.build(a.stdin, argsSchema)
			if err != nil {
				return err
			}
			if dryRun {
				preview := map[string]any{"path": path, "args": callArgs, "dryRun": true}
				if function != nil {
					preview["kind"] = function.Kind
					preview["confirmation"] = function.Confirmation
				}
				return a.print(preview)
			}
			if function != nil && function.Confirmation == "destructive" {
				if err := a.confirm(fmt.Sprintf("%s is destructive. Run it", path)); err != nil {
					return err
				}
			}
			value, err := c.CallFunction(cmd.Context(), path, callArgs)
			if err != nil {
				e := output.AsError(err)
				if e.Code == "not_found" && e.Hint == "" {
					e.Hint = "find the right path with `whagons functions search <words>`"
				}
				if e.Exit == output.ExitInvalid && e.Hint == "" {
					e.Hint = "check the arguments with `whagons functions describe " + path + "`"
				}
				return e
			}
			return a.print(value)
		},
	}
	cmd.Flags().StringVarP(&data, "data", "d", "", "JSON arguments, @file, or - for stdin")
	cmd.Flags().StringArrayVarP(&in.Pairs, "arg", "a", nil, "argument key=value or key:=json (repeatable)")
	cmd.Flags().StringVarP(&in.File, "args-file", "f", "", "read arguments from a JSON file (- for stdin)")
	cmd.Flags().BoolVar(&dryRun, "dry-run", false, "print the request without running it")
	return cmd
}
