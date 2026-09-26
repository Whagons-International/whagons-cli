package cli

import (
	"encoding/json"
	"strings"
	"testing"
)

func TestMCPServer(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "whg_live_good")
	t.Setenv("WHAGONS_AGENT", "")
	input := strings.Join([]string{
		`{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","clientInfo":{"name":"Claude Desktop","version":"1.0"}}}`,
		`{"jsonrpc":"2.0","method":"notifications/initialized"}`,
		`{"jsonrpc":"2.0","id":2,"method":"tools/list"}`,
		`{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_task","arguments":{"task":"3465"}}}`,
		`{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"call_function","arguments":{"path":"tasks.remove","args":{"numericId":3465}}}}`,
		`{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"search_tasks","arguments":{"status":"en progreso","limit":5}}}`,
		`{"jsonrpc":"2.0","id":6,"method":"nope"}`,
	}, "\n")
	code, out, errText := run(t, input, "mcp")
	if code != 0 {
		t.Fatalf("mcp exit %d: %s", code, errText)
	}
	responses := map[float64]map[string]any{}
	for _, line := range strings.Split(strings.TrimSpace(out), "\n") {
		var msg map[string]any
		if err := json.Unmarshal([]byte(line), &msg); err != nil {
			t.Fatalf("stdout must only carry JSON-RPC: %q", line)
		}
		responses[msg["id"].(float64)] = msg
	}
	if len(responses) != 6 {
		t.Fatalf("want 6 responses (notifications get none), got %d: %s", len(responses), out)
	}
	init := responses[1]["result"].(map[string]any)
	if init["protocolVersion"] != "2025-06-18" || init["serverInfo"].(map[string]any)["name"] != "whagons" {
		t.Fatalf("initialize: %v", init)
	}
	tools := responses[2]["result"].(map[string]any)["tools"].([]any)
	if len(tools) < 12 {
		t.Fatalf("expected the full tool set, got %d", len(tools))
	}
	get := responses[3]["result"].(map[string]any)
	if get["isError"] != false || !strings.Contains(get["content"].([]any)[0].(map[string]any)["text"].(string), `"Fix AC"`) {
		t.Fatalf("get_task: %v", get)
	}
	// Attribution: the MCP client's name becomes the agent label.
	if agent := g.last("GET", "/api/v1/tasks").Header.Get("X-Whagons-Agent"); agent != "Claude Desktop" {
		t.Fatalf("agent header %q", agent)
	}
	destructive := responses[4]["result"].(map[string]any)
	if destructive["isError"] != true || !strings.Contains(destructive["content"].([]any)[0].(map[string]any)["text"].(string), "confirmation_required") {
		t.Fatalf("destructive call without confirm must fail: %v", destructive)
	}
	if search := responses[5]["result"].(map[string]any); search["isError"] != false {
		t.Fatalf("search_tasks: %v", search)
	}
	if responses[6]["error"].(map[string]any)["code"].(float64) != -32601 {
		t.Fatalf("unknown method: %v", responses[6])
	}
}
