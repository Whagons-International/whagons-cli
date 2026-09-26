package cli

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"strconv"
	"strings"
	"sync"

	"github.com/spf13/cobra"

	"github.com/Whagons-International/whagons-cli/internal/buildinfo"
)

// The MCP server is a thin adapter: every tool runs the matching CLI command
// in-process, so permissions, attribution, errors and output are identical to
// the terminal. Transport: newline-delimited JSON-RPC 2.0 on stdin/stdout.

var mcpProtocolVersions = []string{"2025-06-18", "2025-03-26", "2024-11-05"}

type mcpTool struct {
	Name        string         `json:"name"`
	Title       string         `json:"title,omitempty"`
	Description string         `json:"description"`
	InputSchema map[string]any `json:"inputSchema"`
	Annotations map[string]any `json:"annotations,omitempty"`
	build       func(args map[string]any) ([]string, error)
}

func prop(kind, description string) map[string]any {
	return map[string]any{"type": kind, "description": description}
}

func object(required []string, properties map[string]any) map[string]any {
	schema := map[string]any{"type": "object", "properties": properties, "additionalProperties": false}
	if len(required) > 0 {
		schema["required"] = required
	}
	return schema
}

func str(args map[string]any, key string) string {
	switch v := args[key].(type) {
	case string:
		return strings.TrimSpace(v)
	case float64:
		return strconv.FormatFloat(v, 'f', -1, 64)
	case nil:
		return ""
	}
	return fmt.Sprint(args[key])
}

func flagIf(argv []string, flag, value string) []string {
	if value == "" {
		return argv
	}
	return append(argv, flag, value)
}

func stringList(args map[string]any, key string) []string {
	out := []string{}
	switch v := args[key].(type) {
	case []any:
		for _, item := range v {
			if s := strings.TrimSpace(fmt.Sprint(item)); s != "" {
				out = append(out, s)
			}
		}
	case string:
		if s := strings.TrimSpace(v); s != "" {
			out = append(out, s)
		}
	}
	return out
}

var readOnly = map[string]any{"readOnlyHint": true, "openWorldHint": false}

func mcpTools() []mcpTool {
	taskRef := prop("string", "Task id (preferred when changing a task: taskId from create_task, _id from search_tasks) or board number (e.g. 3465)")
	return []mcpTool{
		{Name: "whoami", Title: "Who am I", Description: "Show the Whagons user, tenant and agent label this server acts as.",
			InputSchema: object(nil, map[string]any{}), Annotations: readOnly,
			build: func(map[string]any) ([]string, error) { return []string{"whoami"}, nil }},
		{Name: "search_tasks", Title: "Search tasks", Description: "List tasks the user can see. Filters accept ids or names (accent and case insensitive). Returns task objects with ids; use get_task for one task.",
			InputSchema: object(nil, map[string]any{
				"search": prop("string", "Text to search; '3465 $or 3466' matches several numbers"), "workspace": prop("string", "Workspace id or name"),
				"status": prop("string", "Status id or name"), "priority": prop("string", "Priority id or name"), "assignedTo": prop("string", "User id, name, email or 'me'"),
				"mine": prop("boolean", "Only tasks assigned to the user"), "limit": prop("integer", "Maximum tasks (1-500, default 50)"),
			}), Annotations: readOnly,
			build: func(a map[string]any) ([]string, error) {
				argv := []string{"tasks", "list"}
				argv = flagIf(argv, "--search", str(a, "search"))
				argv = flagIf(argv, "--workspace", str(a, "workspace"))
				argv = flagIf(argv, "--status", str(a, "status"))
				argv = flagIf(argv, "--priority", str(a, "priority"))
				argv = flagIf(argv, "--assigned-to", str(a, "assignedTo"))
				if a["mine"] == true {
					argv = append(argv, "--mine")
				}
				limit := str(a, "limit")
				if limit == "" {
					limit = "50"
				}
				return append(argv, "--limit", limit), nil
			}},
		{Name: "get_task", Title: "Get task", Description: "Get one task by board number or id.",
			InputSchema: object([]string{"task"}, map[string]any{"task": taskRef}), Annotations: readOnly,
			build: func(a map[string]any) ([]string, error) { return []string{"tasks", "get", str(a, "task")}, nil }},
		{Name: "create_task", Title: "Create task", Description: "Create a task as the user. References accept ids or names.",
			InputSchema: object([]string{"name", "workspace"}, map[string]any{
				"name": prop("string", "Task name"), "workspace": prop("string", "Workspace id or name"), "description": prop("string", "Description"),
				"category": prop("string", "Category id or name"), "priority": prop("string", "Priority id or name"), "team": prop("string", "Team id or name"),
				"spot": prop("string", "Spot (location) id or name"), "template": prop("string", "Template id or name"),
				"due":    prop("string", "Due date: 2026-10-01, '2026-10-01 14:30', tomorrow, +3d"),
				"assign": map[string]any{"type": "array", "items": map[string]any{"type": "string"}, "description": "Assignees: ids, names, emails or 'me'"},
				"tags":   map[string]any{"type": "array", "items": map[string]any{"type": "string"}, "description": "Tag ids or names"},
			}), Annotations: map[string]any{"readOnlyHint": false, "destructiveHint": false},
			build: func(a map[string]any) ([]string, error) {
				argv := []string{"tasks", "create", "--name", str(a, "name"), "--workspace", str(a, "workspace")}
				for _, pair := range [][2]string{{"--description", "description"}, {"--category", "category"}, {"--priority", "priority"}, {"--team", "team"}, {"--spot", "spot"}, {"--template", "template"}, {"--due", "due"}} {
					argv = flagIf(argv, pair[0], str(a, pair[1]))
				}
				for _, user := range stringList(a, "assign") {
					argv = append(argv, "--assign", user)
				}
				for _, tag := range stringList(a, "tags") {
					argv = append(argv, "--tag", tag)
				}
				return argv, nil
			}},
		{Name: "update_task", Title: "Update task", Description: "Change a task's name, description, status, priority, team, spot, category or dates.",
			InputSchema: object([]string{"task"}, map[string]any{
				"task": taskRef, "name": prop("string", "New name"), "description": prop("string", "New description"),
				"status": prop("string", "Status id or name"), "priority": prop("string", "Priority id or name"), "team": prop("string", "Team id or name"),
				"spot": prop("string", "Spot id or name"), "category": prop("string", "Category id or name"), "due": prop("string", "Due date"), "start": prop("string", "Start date"),
			}), Annotations: map[string]any{"readOnlyHint": false, "destructiveHint": false},
			build: func(a map[string]any) ([]string, error) {
				argv := []string{"tasks", "update", str(a, "task")}
				for _, pair := range [][2]string{{"--name", "name"}, {"--description", "description"}, {"--status", "status"}, {"--priority", "priority"}, {"--team", "team"}, {"--spot", "spot"}, {"--category", "category"}, {"--due", "due"}, {"--start", "start"}} {
					argv = flagIf(argv, pair[0], str(a, pair[1]))
				}
				return argv, nil
			}},
		{Name: "comment_on_task", Title: "Comment on task", Description: "Add a comment to a task. Whagons shows it as written by this agent on behalf of the user.",
			InputSchema: object([]string{"task", "text"}, map[string]any{"task": taskRef, "text": prop("string", "Comment text")}),
			Annotations: map[string]any{"readOnlyHint": false, "destructiveHint": false},
			build: func(a map[string]any) ([]string, error) {
				return []string{"tasks", "comment", str(a, "task"), str(a, "text")}, nil
			}},
		{Name: "list_comments", Title: "List comments", Description: "List a task's comments.",
			InputSchema: object([]string{"task"}, map[string]any{"task": taskRef}), Annotations: readOnly,
			build: func(a map[string]any) ([]string, error) {
				return []string{"tasks", "comments", str(a, "task"), "--all"}, nil
			}},
		{Name: "assign_task", Title: "Assign task", Description: "Assign or unassign users on a task.",
			InputSchema: object([]string{"task", "users"}, map[string]any{
				"task":   taskRef,
				"users":  map[string]any{"type": "array", "items": map[string]any{"type": "string"}, "description": "User ids, names, emails or 'me'"},
				"remove": prop("boolean", "Unassign instead of assign"),
			}), Annotations: map[string]any{"readOnlyHint": false, "destructiveHint": false},
			build: func(a map[string]any) ([]string, error) {
				users := stringList(a, "users")
				if len(users) == 0 {
					return nil, fmt.Errorf("users is required")
				}
				argv := append([]string{"tasks", "assign", str(a, "task")}, users...)
				if a["remove"] == true {
					argv = append(argv, "--remove")
				}
				return argv, nil
			}},
		{Name: "task_history", Title: "Task history", Description: "Show who changed what on a task, including agent actions.",
			InputSchema: object([]string{"task"}, map[string]any{"task": taskRef}), Annotations: readOnly,
			build: func(a map[string]any) ([]string, error) {
				return []string{"tasks", "logs", str(a, "task"), "--all"}, nil
			}},
		{Name: "list_reference_data", Title: "List reference data", Description: "List workspaces, statuses, priorities, categories, teams, users, spots, tags, templates or custom fields (ids and names).",
			InputSchema: object([]string{"kind"}, map[string]any{
				"kind":   map[string]any{"type": "string", "enum": []string{"workspaces", "statuses", "priorities", "categories", "teams", "users", "spots", "tags", "templates", "custom-fields"}},
				"search": prop("string", "Only rows whose name contains this text"), "category": prop("string", "Category id or name (statuses, priorities, templates, custom-fields)"),
				"workspace": prop("string", "Workspace id or name (categories, templates)"),
			}), Annotations: readOnly,
			build: func(a map[string]any) ([]string, error) {
				argv := []string{str(a, "kind")}
				argv = flagIf(argv, "--search", str(a, "search"))
				if c := str(a, "category"); c != "" && strings.Contains("statuses priorities templates custom-fields", argv[0]) {
					argv = append(argv, "--category", c)
				}
				if w := str(a, "workspace"); w != "" && strings.Contains("categories templates", argv[0]) {
					argv = append(argv, "--workspace", w)
				}
				return argv, nil
			}},
		{Name: "search_functions", Title: "Search functions", Description: "Search the catalog of every Whagons function (queries, mutations, actions) the user can run. Use describe_function next.",
			InputSchema: object([]string{"query"}, map[string]any{"query": prop("string", "Words to find in path, description or tags"), "kind": map[string]any{"type": "string", "enum": []string{"query", "mutation", "action"}}}),
			Annotations: readOnly,
			build: func(a map[string]any) ([]string, error) {
				return flagIf([]string{"functions", "search", str(a, "query")}, "--kind", str(a, "kind")), nil
			}},
		{Name: "describe_function", Title: "Describe function", Description: "Show a function's arguments, result and whether it is destructive.",
			InputSchema: object([]string{"path"}, map[string]any{"path": prop("string", "Function path, e.g. tasks.updateByNumericId")}), Annotations: readOnly,
			build: func(a map[string]any) ([]string, error) {
				return []string{"functions", "describe", str(a, "path")}, nil
			}},
		{Name: "call_function", Title: "Call function", Description: "Run any Whagons function as the user. Destructive functions need confirm=true, after the user agreed.",
			InputSchema: object([]string{"path"}, map[string]any{
				"path":    prop("string", "Function path from search_functions"),
				"args":    map[string]any{"type": "object", "description": "Arguments object (see describe_function)"},
				"confirm": prop("boolean", "Required for destructive functions; set only after the user confirmed"),
			}), Annotations: map[string]any{"readOnlyHint": false, "destructiveHint": true, "openWorldHint": false},
			build: func(a map[string]any) ([]string, error) {
				args := a["args"]
				if args == nil {
					args = map[string]any{}
				}
				data, err := json.Marshal(args)
				if err != nil {
					return nil, err
				}
				argv := []string{"call", str(a, "path"), string(data)}
				if a["confirm"] == true {
					argv = append(argv, "--yes")
				}
				return argv, nil
			}},
		{Name: "search_docs", Title: "Search docs", Description: "Search the Whagons documentation.",
			InputSchema: object([]string{"query"}, map[string]any{"query": prop("string", "Search words"), "limit": prop("integer", "Maximum results (default 10)")}), Annotations: readOnly,
			build: func(a map[string]any) ([]string, error) {
				return flagIf([]string{"docs", "search", str(a, "query")}, "--limit", str(a, "limit")), nil
			}},
		{Name: "read_doc", Title: "Read doc", Description: "Read a documentation page as Markdown, e.g. external-api/tasks.",
			InputSchema: object([]string{"path"}, map[string]any{"path": prop("string", "Page path from search_docs")}), Annotations: readOnly,
			build: func(a map[string]any) ([]string, error) { return []string{"docs", "read", str(a, "path")}, nil }},
	}
}

const mcpInstructions = `Whagons tools act as the logged-in Whagons user, with that user's permissions; every change is recorded as this agent on behalf of the user. Prefer search_tasks/get_task/create_task/update_task/comment_on_task for tasks. For anything else, use search_functions, then describe_function, then call_function. Ask the user before destructive actions and pass confirm=true only after they agree.`

func (a *App) mcpCmd() *cobra.Command {
	return &cobra.Command{
		Use:   "mcp",
		Short: "Run an MCP server (stdio) exposing Whagons tools to AI apps",
		Long: `Serve the Model Context Protocol on stdin/stdout. Tools run the same code as
the CLI, as the logged-in user. Configure your AI app with:

  {"mcpServers": {"whagons": {"command": "whagons", "args": ["mcp"]}}}

Log in first with ` + "`whagons auth login`" + `. The connecting app's name is
recorded as the agent unless --agent is set.`,
		Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			return a.serveMCP(a.stdin, a.stdout)
		},
	}
}

type rpcMessage struct {
	JSONRPC string          `json:"jsonrpc"`
	ID      json.RawMessage `json:"id,omitempty"`
	Method  string          `json:"method,omitempty"`
	Params  json.RawMessage `json:"params,omitempty"`
}

type rpcError struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

func (a *App) serveMCP(in io.Reader, out io.Writer) error {
	tools := mcpTools()
	byName := map[string]mcpTool{}
	for _, tool := range tools {
		byName[tool.Name] = tool
	}
	var writeMu sync.Mutex
	send := func(id json.RawMessage, result any, rerr *rpcError) {
		response := map[string]any{"jsonrpc": "2.0", "id": id}
		if rerr != nil {
			response["error"] = rerr
		} else {
			response["result"] = result
		}
		data, _ := json.Marshal(response)
		writeMu.Lock()
		defer writeMu.Unlock()
		out.Write(append(data, '\n'))
	}
	clientName := ""
	scanner := bufio.NewScanner(in)
	scanner.Buffer(make([]byte, 1<<20), 32<<20)
	for scanner.Scan() {
		line := bytes.TrimSpace(scanner.Bytes())
		if len(line) == 0 {
			continue
		}
		var msg rpcMessage
		if err := json.Unmarshal(line, &msg); err != nil {
			send(json.RawMessage("null"), nil, &rpcError{Code: -32700, Message: "parse error"})
			continue
		}
		isRequest := len(msg.ID) > 0 && string(msg.ID) != "null"
		switch msg.Method {
		case "initialize":
			var params struct {
				ProtocolVersion string `json:"protocolVersion"`
				ClientInfo      struct {
					Name    string `json:"name"`
					Version string `json:"version"`
				} `json:"clientInfo"`
			}
			_ = json.Unmarshal(msg.Params, &params)
			clientName = strings.TrimSpace(params.ClientInfo.Name)
			version := mcpProtocolVersions[0]
			for _, supported := range mcpProtocolVersions {
				if params.ProtocolVersion == supported {
					version = supported
				}
			}
			send(msg.ID, map[string]any{
				"protocolVersion": version,
				"capabilities":    map[string]any{"tools": map[string]any{"listChanged": false}},
				"serverInfo":      map[string]any{"name": "whagons", "title": "Whagons", "version": buildinfo.Version},
				"instructions":    mcpInstructions,
			}, nil)
		case "ping":
			send(msg.ID, map[string]any{}, nil)
		case "tools/list":
			send(msg.ID, map[string]any{"tools": tools}, nil)
		case "tools/call":
			var params struct {
				Name      string         `json:"name"`
				Arguments map[string]any `json:"arguments"`
			}
			if err := json.Unmarshal(msg.Params, &params); err != nil {
				send(msg.ID, nil, &rpcError{Code: -32602, Message: "invalid params"})
				continue
			}
			tool, ok := byName[params.Name]
			if !ok {
				send(msg.ID, nil, &rpcError{Code: -32602, Message: "unknown tool " + params.Name})
				continue
			}
			if params.Arguments == nil {
				params.Arguments = map[string]any{}
			}
			send(msg.ID, a.runTool(tool, params.Arguments, clientName), nil)
		case "notifications/initialized", "notifications/cancelled":
			// Notifications need no answer.
		default:
			if isRequest {
				send(msg.ID, nil, &rpcError{Code: -32601, Message: "method not found: " + msg.Method})
			}
		}
	}
	return scanner.Err()
}

// runTool executes a tool as an in-process CLI invocation.
func (a *App) runTool(tool mcpTool, args map[string]any, clientName string) map[string]any {
	argv, err := tool.build(args)
	if err != nil {
		return toolResult(err.Error(), true)
	}
	global := []string{"--json", "--quiet"}
	for _, pair := range [][2]string{{"--profile", a.Flags.Profile}, {"--env", a.Flags.Env}, {"--api-url", a.Flags.APIURL}, {"--app-url", a.Flags.AppURL}, {"--tenant", a.Flags.Tenant}, {"--project", a.Flags.ProjectID}} {
		global = flagIf(global, pair[0], pair[1])
	}
	agent := a.Flags.Agent
	if agent == "" && clientName != "" {
		agent = clientName
	}
	global = flagIf(global, "--agent", agent)
	var stdout, stderr bytes.Buffer
	code := Run(append(argv, global...), strings.NewReader(""), &stdout, &stderr)
	if code != 0 {
		text := strings.TrimSpace(stderr.String())
		if text == "" {
			text = fmt.Sprintf("command failed with exit code %d", code)
		}
		return toolResult(text, true)
	}
	text := stdout.String()
	const max = 100_000
	if len(text) > max {
		text = text[:max] + "\n… (truncated; narrow the query or use a limit)"
	}
	return toolResult(text, false)
}

func toolResult(text string, isError bool) map[string]any {
	return map[string]any{"content": []map[string]any{{"type": "text", "text": text}}, "isError": isError}
}
