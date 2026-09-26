package client

import "strings"

// Operation is one gateway endpoint the CLI depends on. This registry is the
// CLI's consumer contract: it is exported to contract/gateway-operations.json
// (see contract_test.go), and the gateway repository checks that file
// against its OpenAPI document so a server change cannot silently break
// released CLIs. The raw `whagons api` command is deliberately not covered.
type Operation struct {
	Method string `json:"method"`
	Path   string `json:"path"`
	// Since is the /api/v1 version that introduced the operation.
	Since string `json:"since"`
	// Optional operations degrade gracefully when missing (older servers).
	Optional bool   `json:"optional,omitempty"`
	Purpose  string `json:"purpose"`
}

// Operations lists every endpoint the CLI calls.
var Operations = []Operation{
	{"GET", "/api/v1/meta", "1.1.0", true, "version policy and feature detection"},
	{"GET", "/api/v1/me/tenants", "1.0.0", false, "whoami, key verification"},
	{"DELETE", "/api/v1/me/key", "1.1.0", true, "auth logout revokes the key"},
	{"GET", "/api/v1/functions", "1.0.0", false, "functions list/search, describe fallback"},
	{"GET", "/api/v1/functions/{path}", "1.1.0", true, "functions describe, call argument typing"},
	{"POST", "/api/v1/functions", "1.0.0", false, "call"},
	{"POST", "/api/v1/cli/login", "1.1.0", true, "auth login (browser)"},
	{"POST", "/api/v1/cli/login/token", "1.1.0", true, "auth login / auth wait polling"},
	{"GET", "/api/v1/tasks", "1.0.0", false, "tasks list/get, board number lookup"},
	{"POST", "/api/v1/tasks", "1.0.0", false, "tasks create"},
	{"PATCH", "/api/v1/tasks", "1.0.0", false, "tasks update"},
	{"DELETE", "/api/v1/tasks", "1.0.0", false, "tasks delete"},
	{"GET", "/api/v1/task-comments", "1.0.0", false, "tasks comments"},
	{"POST", "/api/v1/task-comments", "1.0.0", false, "tasks comment"},
	{"POST", "/api/v1/task-assignments", "1.0.0", false, "tasks assign"},
	{"POST", "/api/v1/task-tags", "1.0.0", false, "tasks tag"},
	{"GET", "/api/v1/task-logs", "1.0.0", false, "tasks logs"},
	{"POST", "/api/v1/task-approval", "1.0.0", false, "tasks approve"},
	{"POST", "/api/v1/task-acknowledgment", "1.0.0", false, "tasks acknowledge"},
	{"GET", "/api/v1/custom-fields", "1.0.0", false, "custom-fields, --field name lookup"},
	{"GET", "/api/v1/task-custom-field-values", "1.0.0", false, "tasks fields"},
	{"POST", "/api/v1/task-custom-field-values", "1.0.0", false, "tasks fields --set"},
	{"GET", "/api/v1/workspaces", "1.0.0", false, "workspaces, name lookup"},
	{"GET", "/api/v1/categories", "1.0.0", false, "categories, name lookup"},
	{"GET", "/api/v1/statuses", "1.0.0", false, "statuses, name lookup"},
	{"GET", "/api/v1/priorities", "1.0.0", false, "priorities, name lookup"},
	{"GET", "/api/v1/teams", "1.0.0", false, "teams, name lookup"},
	{"GET", "/api/v1/users", "1.0.0", false, "users, name lookup"},
	{"GET", "/api/v1/spots", "1.0.0", false, "spots, name lookup"},
	{"GET", "/api/v1/tags", "1.0.0", false, "tags, name lookup"},
	{"GET", "/api/v1/templates", "1.0.0", false, "templates, name lookup"},
	{"GET", "/api/v1/assistant-conversations", "1.0.0", false, "assistant conversations"},
	{"GET", "/api/v1/assistant-messages", "1.0.0", false, "assistant messages"},
}

// MatchOperation finds the registered operation for a concrete request.
// A "{name}" segment in the template matches any single path segment.
func MatchOperation(method, path string) (Operation, bool) {
	method = strings.ToUpper(method)
	want := strings.Split(strings.Trim(path, "/"), "/")
	for _, op := range Operations {
		if op.Method != method {
			continue
		}
		have := strings.Split(strings.Trim(op.Path, "/"), "/")
		if len(have) != len(want) {
			continue
		}
		matched := true
		for i := range have {
			if strings.HasPrefix(have[i], "{") && strings.HasSuffix(have[i], "}") {
				if want[i] == "" {
					matched = false
				}
				continue
			}
			if have[i] != want[i] {
				matched = false
				break
			}
		}
		if matched {
			return op, true
		}
	}
	return Operation{}, false
}
