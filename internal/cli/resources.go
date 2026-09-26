package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"

	"github.com/spf13/cobra"

	"github.com/Whagons-International/whagons-cli/internal/buildinfo"
	"github.com/Whagons-International/whagons-cli/internal/client"
	"github.com/Whagons-International/whagons-cli/internal/output"
)

type referenceSpec struct {
	use, short, endpoint string
	aliases              []string
	columns              []output.Column
	// filters maps flag name to query parameter and reference kind ("" = raw).
	filters []referenceFilter
	// search filters rows locally on these fields.
	search []string
}

type referenceFilter struct {
	flag, param, kind, usage string
}

var referenceSpecs = []referenceSpec{
	{use: "workspaces", aliases: []string{"workspace", "ws"}, short: "List workspaces", endpoint: "workspaces",
		columns: []output.Column{{Header: "id", Path: "_id"}, {Header: "name", Path: "name", Max: 40}, {Header: "type", Path: "type"}, {Header: "description", Path: "description", Max: 60}}},
	{use: "categories", aliases: []string{"category"}, short: "List task categories", endpoint: "categories",
		columns: []output.Column{{Header: "id", Path: "_id"}, {Header: "name", Path: "name", Max: 40}, {Header: "workspace", Path: "workspaceId"}, {Header: "enabled", Path: "enabled"}},
		filters: []referenceFilter{{"workspace", "workspaceId", "workspace", "workspace id or name"}}},
	{use: "statuses", aliases: []string{"status"}, short: "List task statuses", endpoint: "statuses",
		columns: []output.Column{{Header: "id", Path: "_id"}, {Header: "name", Path: "name", Max: 30}, {Header: "action", Path: "action"}, {Header: "category", Path: "categoryId"}, {Header: "initial", Path: "initial"}, {Header: "final", Path: "final"}},
		filters: []referenceFilter{{"category", "categoryId", "category", "category id or name"}}},
	{use: "priorities", aliases: []string{"priority"}, short: "List task priorities", endpoint: "priorities",
		columns: []output.Column{{Header: "id", Path: "_id"}, {Header: "name", Path: "name", Max: 30}, {Header: "category", Path: "categoryId"}, {Header: "order", Path: "order"}},
		filters: []referenceFilter{{"category", "categoryId", "category", "category id or name"}}},
	{use: "teams", aliases: []string{"team"}, short: "List teams", endpoint: "teams",
		columns: []output.Column{{Header: "id", Path: "_id"}, {Header: "name", Path: "name", Max: 40}, {Header: "slug", Path: "slug"}, {Header: "description", Path: "description", Max: 50}}},
	{use: "users", aliases: []string{"user", "members"}, short: "List users", endpoint: "users", search: []string{"name", "email", "apodo"},
		columns: []output.Column{{Header: "id", Path: "id"}, {Header: "name", Path: "name", Max: 36}, {Header: "email", Path: "email", Max: 40}}},
	{use: "spots", aliases: []string{"spot", "locations"}, short: "List spots (locations)", endpoint: "spots",
		columns: []output.Column{{Header: "id", Path: "_id"}, {Header: "name", Path: "name", Max: 40}, {Header: "parent", Path: "parentId"}, {Header: "branch", Path: "isBranch"}}},
	{use: "tags", aliases: []string{"tag"}, short: "List tags", endpoint: "tags",
		columns: []output.Column{{Header: "id", Path: "_id"}, {Header: "name", Path: "name", Max: 40}, {Header: "color", Path: "color"}}},
	{use: "templates", aliases: []string{"template"}, short: "List task templates", endpoint: "templates",
		columns: []output.Column{{Header: "id", Path: "_id"}, {Header: "name", Path: "name", Max: 40}, {Header: "category", Path: "categoryId"}, {Header: "priority", Path: "priorityId"}},
		filters: []referenceFilter{{"workspace", "workspaceId", "workspace", "workspace id or name"}, {"category", "categoryId", "category", "category id or name"}}},
	{use: "custom-fields", aliases: []string{"fields", "custom-field"}, short: "List custom fields", endpoint: "custom-fields",
		columns: []output.Column{{Header: "id", Path: "fieldId"}, {Header: "name", Path: "name", Max: 36}, {Header: "type", Path: "fieldType"}, {Header: "required", Path: "isRequired"}, {Header: "group", Path: "groupName", Max: 20}},
		filters: []referenceFilter{{"category", "categoryId", "category", "category id or name"}, {"template", "templateId", "template", "template id or name"}}},
}

func (a *App) referenceCmds() []*cobra.Command {
	commands := []*cobra.Command{}
	for _, spec := range referenceSpecs {
		commands = append(commands, a.referenceCmd(spec))
	}
	return commands
}

func (a *App) referenceCmd(spec referenceSpec) *cobra.Command {
	values := make([]string, len(spec.filters))
	var search string
	var all bool
	run := func(cmd *cobra.Command, args []string) error {
		ctx := cmd.Context()
		c, _, err := a.client()
		if err != nil {
			return err
		}
		r := newResolver(c)
		query := url.Values{"limit": {"500"}}
		for i, filter := range spec.filters {
			if values[i] == "" {
				continue
			}
			id, err := r.resolve(ctx, filter.kind, values[i], nil)
			if err != nil {
				return err
			}
			query.Set(filter.param, id)
		}
		rows, err := paginate(ctx, c, client.Request{Method: http.MethodGet, Path: "/api/v1/" + spec.endpoint, Query: query})
		if err != nil {
			return err
		}
		if !all && len(rows) > 500 {
			rows = rows[:500]
		}
		if search != "" {
			rows = filterRows(rows, search, append(spec.search, "name"))
		}
		return a.print(rows, spec.columns...)
	}
	cmd := &cobra.Command{
		Use:     spec.use,
		Aliases: spec.aliases,
		Short:   spec.short,
		Args:    cobra.NoArgs,
		RunE:    run,
	}
	list := &cobra.Command{Use: "list", Aliases: []string{"ls"}, Short: spec.short, Args: cobra.NoArgs, RunE: run}
	for _, target := range []*cobra.Command{cmd, list} {
		for i, filter := range spec.filters {
			target.Flags().StringVar(&values[i], filter.flag, "", filter.usage)
		}
		target.Flags().StringVarP(&search, "search", "s", "", "only rows whose name contains this text")
		target.Flags().BoolVar(&all, "all", false, "return every row (default caps at 500)")
	}
	cmd.AddCommand(list)
	return cmd
}

func filterRows(rows []json.RawMessage, search string, fields []string) []json.RawMessage {
	needle := fold(search)
	out := []json.RawMessage{}
	for _, raw := range rows {
		var row map[string]any
		if json.Unmarshal(raw, &row) != nil {
			continue
		}
		for _, field := range fields {
			if strings.Contains(fold(text(row[field])), needle) {
				out = append(out, raw)
				break
			}
		}
	}
	return out
}

func (a *App) commentsCmd() *cobra.Command {
	cmd := &cobra.Command{
		Use:     "comments",
		Aliases: []string{"comment", "notes"},
		Short:   "Read and add task comments",
	}
	var all bool
	list := &cobra.Command{
		Use:   "list <task>",
		Short: "List a task's comments",
		Args:  cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			return a.listTaskResource(cmd, "task-comments", args[0], all, []output.Column{
				{Header: "author", Path: "authorName", Max: 22},
				{Header: "user", Path: "userId", Max: 16},
				{Header: "note", Path: "note", Max: 90},
			})
		},
	}
	list.Flags().BoolVar(&all, "all", false, "fetch every page")
	add := &cobra.Command{
		Use:   "add <task> <text>...",
		Short: "Comment on a task (text \"-\" reads stdin)",
		Args:  cobra.MinimumNArgs(2),
		RunE: func(cmd *cobra.Command, args []string) error {
			return a.addComment(cmd, args[0], args[1:])
		},
	}
	cmd.AddCommand(list, add)
	return cmd
}

func (a *App) assistantCmd() *cobra.Command {
	cmd := &cobra.Command{
		Use:   "assistant",
		Short: "Read your Whagons assistant conversations",
	}
	var status, search string
	var limit int
	conversations := &cobra.Command{
		Use:     "conversations",
		Aliases: []string{"threads", "list"},
		Short:   "List assistant conversations",
		Args:    cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			c, _, err := a.client()
			if err != nil {
				return err
			}
			query := url.Values{}
			if status != "" {
				query.Set("status", status)
			}
			if search != "" {
				query.Set("search", search)
			}
			if limit > 0 {
				query.Set("limit", strconv.Itoa(limit))
			}
			raw, err := c.Get(cmd.Context(), "/api/v1/assistant-conversations", query)
			if err != nil {
				return err
			}
			return a.print(raw,
				output.Column{Header: "id", Path: "conversationId"},
				output.Column{Header: "title", Path: "title", Max: 50},
				output.Column{Header: "status", Path: "status"},
				output.Column{Header: "messages", Path: "messageCount"},
			)
		},
	}
	conversations.Flags().StringVar(&status, "status", "", "filter by status")
	conversations.Flags().StringVarP(&search, "search", "s", "", "search titles")
	conversations.Flags().IntVarP(&limit, "limit", "n", 0, "page size")
	var all bool
	messages := &cobra.Command{
		Use:   "messages <conversation-id>",
		Short: "List the messages of a conversation",
		Args:  cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			c, _, err := a.client()
			if err != nil {
				return err
			}
			req := client.Request{Method: http.MethodGet, Path: "/api/v1/assistant-messages", Query: url.Values{"conversationId": {args[0]}}}
			var rows []json.RawMessage
			if all {
				rows, err = paginate(cmd.Context(), c, req)
			} else {
				var resp *client.Response
				resp, err = c.Do(cmd.Context(), req)
				if err == nil {
					err = json.Unmarshal(resp.Body, &rows)
				}
			}
			if err != nil {
				return err
			}
			return a.print(rows,
				output.Column{Header: "role", Path: "role"},
				output.Column{Header: "content", Path: "content", Max: 100},
			)
		},
	}
	messages.Flags().BoolVar(&all, "all", false, "fetch every page")
	cmd.AddCommand(conversations, messages)
	return cmd
}

func (a *App) docsCmd() *cobra.Command {
	cmd := &cobra.Command{
		Use:   "docs",
		Short: "Search and read the Whagons documentation",
	}
	var limit int
	search := &cobra.Command{
		Use:   "search <query>...",
		Short: "Search the documentation",
		Args:  cobra.MinimumNArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			resolved, err := a.resolve()
			if err != nil {
				return err
			}
			endpoint := resolved.DocsURL + "/api/search?query=" + url.QueryEscape(strings.Join(args, " "))
			data, err := fetchPublic(cmd.Context(), endpoint)
			if err != nil {
				return err
			}
			var results []map[string]any
			if err := json.Unmarshal(data, &results); err != nil {
				return fmt.Errorf("unexpected docs search response")
			}
			// One row per page, in ranking order, with up to three clean
			// snippets from its matching headings and text.
			type hit struct {
				Title    string   `json:"title"`
				Path     string   `json:"path"`
				URL      string   `json:"url"`
				Snippets []string `json:"snippets,omitempty"`
			}
			order := []string{}
			pages := map[string]*hit{}
			for _, result := range results {
				link := text(result["url"])
				if link == "" {
					continue
				}
				page := strings.SplitN(link, "#", 2)[0]
				entry, ok := pages[page]
				if !ok {
					if limit > 0 && len(order) >= limit {
						continue
					}
					entry = &hit{Path: strings.TrimPrefix(page, "/docs/"), URL: resolved.DocsURL + page}
					pages[page] = entry
					order = append(order, page)
				}
				content := cleanSearchText(text(result["content"]))
				if text(result["type"]) == "page" {
					entry.Title = content
				} else if content != "" && len(entry.Snippets) < 3 && !containsString(entry.Snippets, content) && !strings.EqualFold(content, entry.Title) {
					entry.Snippets = append(entry.Snippets, content)
				}
			}
			out := make([]*hit, 0, len(order))
			for _, page := range order {
				entry := pages[page]
				if entry.Title == "" {
					entry.Title = entry.Path
				}
				out = append(out, entry)
			}
			return a.print(out,
				output.Column{Header: "path", Path: "path", Max: 44},
				output.Column{Header: "title", Path: "title", Max: 40},
				output.Column{Header: "matches", Path: "snippets", Max: 60},
			)
		},
	}
	search.Flags().IntVarP(&limit, "limit", "n", 10, "maximum results")
	read := &cobra.Command{
		Use:   "read <path>",
		Short: "Print a documentation page as Markdown (e.g. external-api/tasks)",
		Args:  cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			resolved, err := a.resolve()
			if err != nil {
				return err
			}
			path := strings.Trim(strings.TrimPrefix(strings.TrimPrefix(args[0], resolved.DocsURL), "/docs"), "/")
			path = strings.SplitN(path, "#", 2)[0]
			endpoint := resolved.DocsURL + "/llms.mdx/docs/" + path + "/content.md"
			if path == "" {
				endpoint = resolved.DocsURL + "/llms.txt"
			}
			data, err := fetchPublic(cmd.Context(), endpoint)
			if err != nil {
				return err
			}
			if a.Printer.WantsJSON() && a.Printer.Format != output.FormatRaw {
				return a.print(map[string]any{"path": path, "url": resolved.DocsURL + "/docs/" + path, "markdown": string(data)})
			}
			_, err = a.stdout.Write(data)
			return err
		},
	}
	cmd.AddCommand(search, read)
	return cmd
}

var searchMarkup = strings.NewReplacer("<mark>", "", "</mark>", "", "**", "", "`", "")

func containsString(list []string, value string) bool {
	for _, item := range list {
		if strings.EqualFold(item, value) {
			return true
		}
	}
	return false
}

func cleanSearchText(value string) string {
	return strings.Join(strings.Fields(searchMarkup.Replace(value)), " ")
}

func fetchPublic(ctx context.Context, endpoint string) ([]byte, error) {
	ctx, cancel := context.WithTimeout(ctx, 30*time.Second)
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, endpoint, nil)
	if err != nil {
		return nil, err
	}
	req.Header.Set("User-Agent", buildinfo.UserAgent())
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return nil, &output.Error{Code: "network_error", Message: err.Error(), Exit: output.ExitServer}
	}
	defer resp.Body.Close()
	data, err := io.ReadAll(io.LimitReader(resp.Body, 8<<20))
	if err != nil {
		return nil, err
	}
	if resp.StatusCode == http.StatusNotFound {
		return nil, &output.Error{Code: "not_found", Message: "no documentation page at " + endpoint, Hint: "find pages with `whagons docs search <words>`", Status: 404, Exit: output.ExitNotFound}
	}
	if resp.StatusCode >= 300 {
		return nil, &output.Error{Code: "docs_error", Message: fmt.Sprintf("docs returned HTTP %d", resp.StatusCode), Status: resp.StatusCode, Exit: output.ExitServer}
	}
	return data, nil
}
