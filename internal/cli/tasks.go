package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"regexp"
	"strconv"
	"strings"
	"time"

	"github.com/spf13/cobra"

	"github.com/Whagons-International/whagons-cli/internal/client"
	"github.com/Whagons-International/whagons-cli/internal/output"
)

var taskColumns = []output.Column{
	{Header: "#", Path: "id"},
	{Header: "name", Path: "name", Max: 60},
	{Header: "status", Path: "_status", Max: 22},
	{Header: "priority", Path: "_priority", Max: 14},
	{Header: "workspace", Path: "_workspace", Max: 24},
	{Header: "due", Path: "_due"},
}

func (a *App) tasksCmd() *cobra.Command {
	cmd := &cobra.Command{
		Use:     "tasks",
		Aliases: []string{"task", "t"},
		Short:   "List, create, update and comment on tasks",
		Long: `Everyday task commands. A <task> is the number shown on the board (3465) or
the task id. Workspaces, statuses, priorities, teams, spots, templates, tags
and users can be given by id or by name ("En progreso", "Desarrollo", me).`,
	}
	cmd.AddCommand(
		a.tasksListCmd(), a.tasksGetCmd(), a.tasksCreateCmd(), a.tasksUpdateCmd(), a.tasksDeleteCmd(),
		a.tasksCommentCmd(), a.tasksCommentsCmd(), a.tasksAssignCmd(), a.tasksTagCmd(), a.tasksLogsCmd(),
		a.tasksApproveCmd(), a.tasksAcknowledgeCmd(), a.tasksFieldsCmd(), a.tasksOpenCmd(),
	)
	return cmd
}

type taskFilters struct {
	workspace, status, priority, category, team, spot, template, assignedTo, search, cursor string
	mine, all                                                                               bool
	limit                                                                                   int
}

func (a *App) tasksListCmd() *cobra.Command {
	var f taskFilters
	cmd := &cobra.Command{
		Use:     "list",
		Aliases: []string{"ls", "search"},
		Short:   "List tasks you can see",
		Example: `  whagons tasks list --mine
  whagons tasks list --workspace Desarrollo --status "en progreso"
  whagons tasks list --search "aire acondicionado" --limit 20
  whagons tasks list --all --json --jq '.[] | {id, name}'`,
		Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			ctx := cmd.Context()
			c, _, err := a.client()
			if err != nil {
				return err
			}
			r := newResolver(c)
			query := url.Values{}
			set := func(key, kind, value string, scope url.Values) error {
				if value == "" {
					return nil
				}
				id, err := r.resolve(ctx, kind, value, scope)
				if err != nil {
					return err
				}
				query.Set(key, id)
				return nil
			}
			if err := set("workspaceId", "workspace", f.workspace, nil); err != nil {
				return err
			}
			if err := set("categoryId", "category", f.category, nil); err != nil {
				return err
			}
			scope := url.Values{}
			if id := query.Get("categoryId"); id != "" {
				scope.Set("categoryId", id)
			}
			for _, item := range []struct{ key, kind, value string }{
				{"statusId", "status", f.status}, {"priorityId", "priority", f.priority},
			} {
				if err := set(item.key, item.kind, item.value, scope); err != nil {
					return err
				}
			}
			for _, item := range []struct{ key, kind, value string }{
				{"teamId", "team", f.team}, {"spotId", "spot", f.spot}, {"templateId", "template", f.template}, {"assignedTo", "user", f.assignedTo},
			} {
				if err := set(item.key, item.kind, item.value, nil); err != nil {
					return err
				}
			}
			if f.mine {
				query.Set("assignedToMe", "true")
			}
			if f.search != "" {
				query.Set("search", f.search)
			}
			if f.limit > 0 {
				query.Set("limit", strconv.Itoa(f.limit))
			}
			if f.cursor != "" {
				query.Set("cursor", f.cursor)
			}
			req := client.Request{Method: http.MethodGet, Path: "/api/v1/tasks", Query: query}
			var rows []json.RawMessage
			if f.all {
				rows, err = paginate(ctx, c, req)
				if err != nil {
					return err
				}
			} else {
				resp, err := c.Do(ctx, req)
				if err != nil {
					return err
				}
				if err := json.Unmarshal(resp.Body, &rows); err != nil {
					return fmt.Errorf("unexpected tasks response: %w", err)
				}
				if next := resp.Header.Get("X-Next-Cursor"); next != "" {
					a.Printer.Info("More tasks: add --cursor %s, or use --all.", next)
				}
			}
			return a.printTasks(ctx, r, rows)
		},
	}
	fl := cmd.Flags()
	fl.StringVarP(&f.workspace, "workspace", "w", "", "workspace id or name")
	fl.StringVar(&f.status, "status", "", "status id or name")
	fl.StringVar(&f.priority, "priority", "", "priority id or name")
	fl.StringVar(&f.category, "category", "", "category id or name")
	fl.StringVar(&f.team, "team", "", "team id or name")
	fl.StringVar(&f.spot, "spot", "", "spot id or name")
	fl.StringVar(&f.template, "template", "", "template id or name")
	fl.StringVar(&f.assignedTo, "assigned-to", "", "user id, name, email, or me")
	fl.BoolVar(&f.mine, "mine", false, "only tasks assigned to you")
	fl.StringVarP(&f.search, "search", "s", "", "text search; 3465 $or 3466 matches several numbers")
	fl.IntVarP(&f.limit, "limit", "n", 0, "page size (server default 100, max 500)")
	fl.StringVar(&f.cursor, "cursor", "", "continue from a previous page")
	fl.BoolVar(&f.all, "all", false, "fetch every page")
	return cmd
}

// printTasks shows tables with names instead of ids; JSON stays untouched.
func (a *App) printTasks(ctx context.Context, r *resolver, rows []json.RawMessage) error {
	if a.Printer.WantsJSON() {
		return a.print(rows)
	}
	decoded := make([]map[string]any, 0, len(rows))
	for _, raw := range rows {
		var row map[string]any
		if json.Unmarshal(raw, &row) == nil {
			decoded = append(decoded, row)
		}
	}
	names := func(kind string) map[string]string {
		out := map[string]string{}
		list, err := r.rows(ctx, refKinds[kind], nil)
		if err != nil {
			return out
		}
		for _, item := range list {
			out[text(item[refKinds[kind].IDField])] = text(item["name"])
		}
		return out
	}
	workspaces, statuses, priorities := names("workspace"), names("status"), names("priority")
	for _, row := range decoded {
		row["_workspace"] = firstNonEmpty(workspaces[text(row["workspaceId"])], text(row["workspaceId"]))
		row["_status"] = firstNonEmpty(statuses[text(row["statusId"])], text(row["statusId"]))
		row["_priority"] = firstNonEmpty(priorities[text(row["priorityId"])], text(row["priorityId"]))
		if due, ok := row["dueDate"].(float64); ok && due > 0 {
			row["_due"] = time.UnixMilli(int64(due)).Local().Format("2006-01-02 15:04")
		}
	}
	return a.print(decoded, taskColumns...)
}

var numericRef = regexp.MustCompile(`^#?\d+$`)

// taskQuery returns the lookup parameter for a task reference.
func taskQuery(ref string) (url.Values, error) {
	ref = strings.TrimSpace(ref)
	if ref == "" {
		return nil, output.Usage("missing task number or id")
	}
	if numericRef.MatchString(ref) {
		return url.Values{"id": {strings.TrimPrefix(ref, "#")}}, nil
	}
	return url.Values{"taskId": {ref}}, nil
}

func (a *App) getTask(ctx context.Context, c *client.Client, ref string) (map[string]any, json.RawMessage, error) {
	query, err := taskQuery(ref)
	if err != nil {
		return nil, nil, err
	}
	raw, err := c.Get(ctx, "/api/v1/tasks", query)
	if err != nil {
		return nil, nil, err
	}
	var task map[string]any
	if err := json.Unmarshal(raw, &task); err != nil {
		var list []map[string]any
		if json.Unmarshal(raw, &list) == nil && len(list) > 0 {
			task = list[0]
			data, _ := json.Marshal(task)
			raw = data
		} else {
			return nil, nil, fmt.Errorf("unexpected task response")
		}
	}
	if task == nil || text(task["_id"]) == "" {
		return nil, nil, &output.Error{Code: "not_found", Message: "task " + ref + " not found", Exit: output.ExitNotFound}
	}
	return task, raw, nil
}

// taskID resolves a board number to the task id; ids pass through.
func (a *App) taskID(ctx context.Context, c *client.Client, ref string) (string, map[string]any, error) {
	if !numericRef.MatchString(strings.TrimSpace(ref)) {
		return strings.TrimSpace(ref), nil, nil
	}
	task, _, err := a.getTask(ctx, c, ref)
	if err != nil {
		return "", nil, err
	}
	return text(task["_id"]), task, nil
}

func (a *App) tasksGetCmd() *cobra.Command {
	return &cobra.Command{
		Use:     "get <task>",
		Aliases: []string{"show", "view"},
		Short:   "Show one task",
		Args:    cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			c, _, err := a.client()
			if err != nil {
				return err
			}
			_, raw, err := a.getTask(cmd.Context(), c, args[0])
			if err != nil {
				return err
			}
			return a.print(raw)
		},
	}
}

type taskFields struct {
	name, description, workspace, category, status, priority, team, spot, template, due, start string
	assign, tags, fields                                                                       []string
}

func (a *App) tasksCreateCmd() *cobra.Command {
	var f taskFields
	cmd := &cobra.Command{
		Use:     "create",
		Aliases: []string{"new", "add"},
		Short:   "Create a task",
		Example: `  whagons tasks create --name "Revisar aire acondicionado" --workspace Mantenimiento
  whagons tasks create --name "Deploy" --workspace Desarrollo --priority Alta --assign me --due tomorrow
  whagons tasks create --name "Checklist" --workspace Ops --field "Habitación=204"`,
		Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			if strings.TrimSpace(f.name) == "" || strings.TrimSpace(f.workspace) == "" {
				return output.Usage("--name and --workspace are required")
			}
			ctx := cmd.Context()
			c, _, err := a.client()
			if err != nil {
				return err
			}
			r := newResolver(c)
			body := map[string]any{"name": strings.TrimSpace(f.name)}
			if f.description != "" {
				body["description"] = f.description
			}
			workspaceID, err := r.resolve(ctx, "workspace", f.workspace, nil)
			if err != nil {
				return err
			}
			body["workspaceId"] = workspaceID
			if err := a.fillTaskRefs(ctx, r, body, f, ""); err != nil {
				return err
			}
			if len(f.assign) > 0 {
				ids, err := r.resolveMany(ctx, "user", f.assign, nil)
				if err != nil {
					return err
				}
				body["userIds"] = ids
			}
			if len(f.tags) > 0 {
				ids, err := r.resolveMany(ctx, "tag", f.tags, nil)
				if err != nil {
					return err
				}
				body["tagIds"] = ids
			}
			if len(f.fields) > 0 {
				values, err := a.customFieldValues(ctx, c, f.fields, text(body["categoryId"]))
				if err != nil {
					return err
				}
				body["customFieldValues"] = values
			}
			raw, err := c.Send(ctx, http.MethodPost, "/api/v1/tasks", nil, body)
			if err != nil {
				return err
			}
			var created map[string]any
			_ = json.Unmarshal(raw, &created)
			a.Printer.Success("Created task #%s", text(created["id"]))
			return a.print(raw)
		},
	}
	fl := cmd.Flags()
	fl.StringVar(&f.name, "name", "", "task name (required)")
	fl.StringVarP(&f.workspace, "workspace", "w", "", "workspace id or name (required)")
	fl.StringVarP(&f.description, "description", "d", "", "description")
	fl.StringVar(&f.category, "category", "", "category id or name")
	fl.StringVar(&f.priority, "priority", "", "priority id or name")
	fl.StringVar(&f.team, "team", "", "team id or name")
	fl.StringVar(&f.spot, "spot", "", "spot id or name")
	fl.StringVar(&f.template, "template", "", "template id or name")
	fl.StringVar(&f.due, "due", "", "due date: 2026-10-01, \"2026-10-01 14:30\", tomorrow, +3d")
	fl.StringVar(&f.start, "start", "", "start date, same formats as --due")
	fl.StringArrayVar(&f.assign, "assign", nil, "assignee id, name, email, or me (repeatable, or comma-separated)")
	fl.StringArrayVar(&f.tags, "tag", nil, "tag id or name (repeatable)")
	fl.StringArrayVar(&f.fields, "field", nil, "custom field NAME=VALUE (repeatable)")
	return cmd
}

// fillTaskRefs resolves the optional references shared by create and update.
func (a *App) fillTaskRefs(ctx context.Context, r *resolver, body map[string]any, f taskFields, categoryID string) error {
	set := func(key, kind, value string, scope url.Values) error {
		if value == "" {
			return nil
		}
		id, err := r.resolve(ctx, kind, value, scope)
		if err != nil {
			return err
		}
		body[key] = id
		return nil
	}
	if err := set("categoryId", "category", f.category, nil); err != nil {
		return err
	}
	if id := text(body["categoryId"]); id != "" {
		categoryID = id
	}
	scope := url.Values{}
	if categoryID != "" {
		scope.Set("categoryId", categoryID)
	}
	if err := set("statusId", "status", f.status, scope); err != nil {
		return err
	}
	if err := set("priorityId", "priority", f.priority, scope); err != nil {
		return err
	}
	for _, item := range []struct{ key, kind, value string }{{"teamId", "team", f.team}, {"spotId", "spot", f.spot}, {"templateId", "template", f.template}} {
		if err := set(item.key, item.kind, item.value, nil); err != nil {
			return err
		}
	}
	now := time.Now()
	if f.due != "" {
		ms, err := parseWhen(f.due, now)
		if err != nil {
			return err
		}
		body["dueDate"] = ms
	}
	if f.start != "" {
		ms, err := parseWhen(f.start, now)
		if err != nil {
			return err
		}
		body["startDate"] = ms
	}
	return nil
}

func (a *App) tasksUpdateCmd() *cobra.Command {
	var f taskFields
	cmd := &cobra.Command{
		Use:     "update <task>",
		Aliases: []string{"edit", "set"},
		Short:   "Change a task's name, status, priority, dates and more",
		Example: `  whagons tasks update 3465 --status "en revisión"
  whagons tasks update 3465 --name "Nuevo nombre" --priority Alta --due +2d`,
		Args: cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			ctx := cmd.Context()
			c, _, err := a.client()
			if err != nil {
				return err
			}
			task, _, err := a.getTask(ctx, c, args[0])
			if err != nil {
				return err
			}
			r := newResolver(c)
			updates := map[string]any{}
			if f.name != "" {
				updates["name"] = f.name
			}
			if cmd.Flags().Changed("description") {
				updates["description"] = f.description
			}
			if err := a.fillTaskRefs(ctx, r, updates, f, text(task["categoryId"])); err != nil {
				return err
			}
			if len(updates) == 0 {
				return output.Usage("nothing to update; pass at least one flag (see --help)")
			}
			raw, err := c.Send(ctx, http.MethodPatch, "/api/v1/tasks", nil, map[string]any{"taskId": text(task["_id"]), "updates": updates})
			if err != nil {
				return err
			}
			a.Printer.Success("Updated task #%s", text(task["id"]))
			return a.print(raw)
		},
	}
	fl := cmd.Flags()
	fl.StringVar(&f.name, "name", "", "new name")
	fl.StringVarP(&f.description, "description", "d", "", "new description")
	fl.StringVar(&f.status, "status", "", "status id or name")
	fl.StringVar(&f.priority, "priority", "", "priority id or name")
	fl.StringVar(&f.category, "category", "", "category id or name")
	fl.StringVar(&f.team, "team", "", "team id or name")
	fl.StringVar(&f.spot, "spot", "", "spot id or name")
	fl.StringVar(&f.template, "template", "", "template id or name")
	fl.StringVar(&f.due, "due", "", "due date")
	fl.StringVar(&f.start, "start", "", "start date")
	return cmd
}

func (a *App) tasksDeleteCmd() *cobra.Command {
	return &cobra.Command{
		Use:     "delete <task>",
		Aliases: []string{"rm", "remove"},
		Short:   "Delete a task (asks first; --yes to skip)",
		Args:    cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			ctx := cmd.Context()
			c, _, err := a.client()
			if err != nil {
				return err
			}
			id, _, err := a.taskID(ctx, c, args[0])
			if err != nil {
				return err
			}
			if err := a.confirm(fmt.Sprintf("Delete task %s", args[0])); err != nil {
				return err
			}
			raw, err := c.Send(ctx, http.MethodDelete, "/api/v1/tasks", url.Values{"taskId": {id}}, map[string]any{"taskId": id})
			if err != nil {
				return err
			}
			a.Printer.Success("Deleted task %s", args[0])
			return a.print(raw)
		},
	}
}

func (a *App) tasksCommentCmd() *cobra.Command {
	return &cobra.Command{
		Use:   "comment <task> <text>...",
		Short: "Add a comment to a task (text \"-\" reads stdin)",
		Example: `  whagons tasks comment 3465 "Revisado en sitio, todo OK"
  git log -1 --format=%B | whagons tasks comment 3465 -`,
		Args: cobra.MinimumNArgs(2),
		RunE: func(cmd *cobra.Command, args []string) error {
			return a.addComment(cmd, args[0], args[1:])
		},
	}
}

func (a *App) addComment(cmd *cobra.Command, ref string, words []string) error {
	ctx := cmd.Context()
	note := strings.Join(words, " ")
	if note == "-" {
		data, err := io.ReadAll(io.LimitReader(a.stdin, 1<<20))
		if err != nil {
			return err
		}
		note = string(data)
	}
	note = strings.TrimSpace(note)
	if note == "" {
		return output.Usage("the comment is empty")
	}
	c, _, err := a.client()
	if err != nil {
		return err
	}
	id, _, err := a.taskID(ctx, c, ref)
	if err != nil {
		return err
	}
	raw, err := c.Send(ctx, http.MethodPost, "/api/v1/task-comments", nil, map[string]any{"taskId": id, "note": note})
	if err != nil {
		return err
	}
	a.Printer.Success("Commented on task %s", ref)
	return a.print(raw)
}

func (a *App) tasksCommentsCmd() *cobra.Command {
	var all bool
	cmd := &cobra.Command{
		Use:   "comments <task>",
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
	cmd.Flags().BoolVar(&all, "all", false, "fetch every page")
	return cmd
}

func (a *App) listTaskResource(cmd *cobra.Command, endpoint, ref string, all bool, columns []output.Column) error {
	ctx := cmd.Context()
	c, _, err := a.client()
	if err != nil {
		return err
	}
	id, _, err := a.taskID(ctx, c, ref)
	if err != nil {
		return err
	}
	req := client.Request{Method: http.MethodGet, Path: "/api/v1/" + endpoint, Query: url.Values{"taskId": {id}}}
	if all {
		rows, err := paginate(ctx, c, req)
		if err != nil {
			return err
		}
		return a.print(rows, columns...)
	}
	resp, err := c.Do(ctx, req)
	if err != nil {
		return err
	}
	if next := resp.Header.Get("X-Next-Cursor"); next != "" {
		a.Printer.Info("More results: use --all.")
	}
	return a.print(json.RawMessage(resp.Body), columns...)
}

func (a *App) tasksAssignCmd() *cobra.Command {
	var remove, replace bool
	cmd := &cobra.Command{
		Use:   "assign <task> <user>...",
		Short: "Assign users (id, name, email or me); --remove to unassign",
		Example: `  whagons tasks assign 3465 me
  whagons tasks assign 3465 ana@hotel.com "Luis Pérez"
  whagons tasks assign 3465 me --remove`,
		Args: cobra.MinimumNArgs(2),
		RunE: func(cmd *cobra.Command, args []string) error {
			return a.setTaskLinks(cmd, "task-assignments", "user", "userIds", args[0], args[1:], remove, replace)
		},
	}
	cmd.Flags().BoolVar(&remove, "remove", false, "unassign these users")
	cmd.Flags().BoolVar(&replace, "replace", false, "make these the only assignees")
	return cmd
}

func (a *App) tasksTagCmd() *cobra.Command {
	var remove, replace bool
	cmd := &cobra.Command{
		Use:   "tag <task> <tag>...",
		Short: "Add tags to a task; --remove to take them off",
		Args:  cobra.MinimumNArgs(2),
		RunE: func(cmd *cobra.Command, args []string) error {
			return a.setTaskLinks(cmd, "task-tags", "tag", "tagIds", args[0], args[1:], remove, replace)
		},
	}
	cmd.Flags().BoolVar(&remove, "remove", false, "remove these tags")
	cmd.Flags().BoolVar(&replace, "replace", false, "make these the only tags")
	return cmd
}

func (a *App) setTaskLinks(cmd *cobra.Command, endpoint, kind, field, ref string, values []string, remove, replace bool) error {
	if remove && replace {
		return output.Usage("--remove and --replace cannot be combined")
	}
	ctx := cmd.Context()
	c, _, err := a.client()
	if err != nil {
		return err
	}
	id, _, err := a.taskID(ctx, c, ref)
	if err != nil {
		return err
	}
	ids, err := newResolver(c).resolveMany(ctx, kind, values, nil)
	if err != nil {
		return err
	}
	mode := "add"
	switch {
	case remove:
		mode = "remove"
	case replace:
		mode = "set"
	}
	raw, err := c.Send(ctx, http.MethodPost, "/api/v1/"+endpoint, nil, map[string]any{"taskId": id, "mode": mode, field: ids})
	if err != nil {
		return err
	}
	return a.print(raw)
}

func (a *App) tasksLogsCmd() *cobra.Command {
	var all bool
	cmd := &cobra.Command{
		Use:     "logs <task>",
		Aliases: []string{"history", "activity"},
		Short:   "Show a task's history (who changed what, including agents)",
		Args:    cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			return a.listTaskResource(cmd, "task-logs", args[0], all, []output.Column{
				{Header: "action", Path: "action", Max: 22},
				{Header: "user", Path: "userId", Max: 16},
				{Header: "agent", Path: "newValues.agentName", Max: 24},
				{Header: "new", Path: "newValues", Max: 70},
			})
		},
	}
	cmd.Flags().BoolVar(&all, "all", false, "fetch every page")
	return cmd
}

func (a *App) tasksApproveCmd() *cobra.Command {
	var reject bool
	var comment, context string
	cmd := &cobra.Command{
		Use:   "approve <task>",
		Short: "Approve (or --reject) a task waiting for your approval",
		Args:  cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			ctx := cmd.Context()
			c, _, err := a.client()
			if err != nil {
				return err
			}
			id, _, err := a.taskID(ctx, c, args[0])
			if err != nil {
				return err
			}
			body := map[string]any{"taskId": id, "decision": "approved"}
			if reject {
				body["decision"] = "rejected"
			}
			if comment != "" {
				body["comment"] = comment
			}
			if context != "" {
				body["contextId"] = context
			}
			raw, err := c.Send(ctx, http.MethodPost, "/api/v1/task-approval", nil, body)
			if err != nil {
				return err
			}
			return a.print(raw)
		},
	}
	cmd.Flags().BoolVar(&reject, "reject", false, "reject instead of approve")
	cmd.Flags().StringVarP(&comment, "comment", "m", "", "comment (some approvals require one to reject)")
	cmd.Flags().StringVar(&context, "context", "", "approval context id when a task has several")
	return cmd
}

func (a *App) tasksAcknowledgeCmd() *cobra.Command {
	var comment string
	cmd := &cobra.Command{
		Use:     "acknowledge <task>",
		Aliases: []string{"ack"},
		Short:   "Acknowledge a task sent to you",
		Args:    cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			ctx := cmd.Context()
			c, _, err := a.client()
			if err != nil {
				return err
			}
			id, _, err := a.taskID(ctx, c, args[0])
			if err != nil {
				return err
			}
			body := map[string]any{"taskId": id}
			if comment != "" {
				body["comment"] = comment
			}
			raw, err := c.Send(ctx, http.MethodPost, "/api/v1/task-acknowledgment", nil, body)
			if err != nil {
				return err
			}
			return a.print(raw)
		},
	}
	cmd.Flags().StringVarP(&comment, "comment", "m", "", "comment")
	return cmd
}

func (a *App) tasksFieldsCmd() *cobra.Command {
	var sets []string
	cmd := &cobra.Command{
		Use:   "fields <task>",
		Short: "Show custom field values, or change them with --set NAME=VALUE",
		Args:  cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			ctx := cmd.Context()
			c, _, err := a.client()
			if err != nil {
				return err
			}
			if len(sets) == 0 {
				return a.listTaskResource(cmd, "task-custom-field-values", args[0], true, []output.Column{
					{Header: "field", Path: "name", Max: 30},
					{Header: "type", Path: "type"},
					{Header: "value", Path: "value", Max: 60},
				})
			}
			task, _, err := a.getTask(ctx, c, args[0])
			if err != nil {
				return err
			}
			values, err := a.customFieldValues(ctx, c, sets, text(task["categoryId"]))
			if err != nil {
				return err
			}
			raw, err := c.Send(ctx, http.MethodPost, "/api/v1/task-custom-field-values", nil, map[string]any{"taskId": text(task["_id"]), "customFieldValues": values})
			if err != nil {
				return err
			}
			return a.print(raw)
		},
	}
	cmd.Flags().StringArrayVar(&sets, "set", nil, "NAME=VALUE (field name or id; repeatable)")
	return cmd
}

// customFieldValues maps NAME=VALUE pairs to the API's value objects using
// the field definitions (dates become valueDate, numbers valueNumeric).
func (a *App) customFieldValues(ctx context.Context, c *client.Client, pairs []string, categoryID string) ([]map[string]any, error) {
	query := url.Values{"limit": {"500"}}
	if categoryID != "" {
		query.Set("categoryId", categoryID)
	}
	raw, err := c.Get(ctx, "/api/v1/custom-fields", query)
	if err != nil {
		return nil, err
	}
	var fields []map[string]any
	if err := json.Unmarshal(raw, &fields); err != nil {
		return nil, fmt.Errorf("unexpected custom-fields response")
	}
	out := []map[string]any{}
	for _, pair := range pairs {
		name, value, ok := strings.Cut(pair, "=")
		if !ok || strings.TrimSpace(name) == "" {
			return nil, output.Usage("--field/--set expects NAME=VALUE, got %q", pair)
		}
		var match map[string]any
		for _, field := range fields {
			if text(field["fieldId"]) == strings.TrimSpace(name) || fold(text(field["name"])) == fold(name) {
				match = field
				break
			}
		}
		if match == nil {
			return nil, &output.Error{Code: "not_found", Message: fmt.Sprintf("no custom field named %q", name), Hint: "see `whagons custom-fields list`", Exit: output.ExitNotFound}
		}
		item := map[string]any{"fieldId": text(match["fieldId"]), "value": value}
		switch strings.ToLower(text(match["fieldType"])) {
		case "number", "numeric", "currency", "decimal", "integer":
			if n, err := strconv.ParseFloat(strings.TrimSpace(value), 64); err == nil {
				item["valueNumeric"] = n
			}
		case "date", "datetime":
			if ms, err := parseWhen(value, time.Now()); err == nil {
				item["valueDate"] = ms
				item["value"] = time.UnixMilli(ms).UTC().Format("2006-01-02")
			}
		}
		out = append(out, item)
	}
	return out, nil
}

func (a *App) tasksOpenCmd() *cobra.Command {
	var printOnly bool
	cmd := &cobra.Command{
		Use:   "open <task>",
		Short: "Open a task in the browser",
		Args:  cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			resolved, err := a.resolve()
			if err != nil {
				return err
			}
			ref := strings.TrimPrefix(strings.TrimSpace(args[0]), "#")
			if ref == "" {
				return output.Usage("missing task number or id")
			}
			// The workspace page opens a task's details for
			// ?task=<id>&taskOpen=details (the link push notifications use),
			// and for ?search=<number>&taskOpen=details.
			query := url.Values{"task": {ref}, "taskOpen": {"details"}}
			if numericRef.MatchString(ref) {
				query = url.Values{"search": {ref}, "taskOpen": {"details"}}
			}
			link := resolved.TenantAppURL() + "/workspace/all?" + query.Encode()
			if !printOnly && canOpenBrowser() {
				if err := openBrowser(link); err == nil {
					a.Printer.Info("Opened %s", link)
				}
			}
			return a.print(map[string]any{"url": link})
		},
	}
	cmd.Flags().BoolVar(&printOnly, "print", false, "print the link without opening it")
	return cmd
}
