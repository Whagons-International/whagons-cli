package cli

import (
	"bytes"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"

	"github.com/Whagons-International/whagons-cli/internal/client"
	"github.com/Whagons-International/whagons-cli/internal/output"
)

type recorded struct {
	Method, Path string
	Query        map[string][]string
	Header       http.Header
	Body         map[string]any
}

// fakeGateway implements enough of /api/v1 1.1 to drive every command.
type fakeGateway struct {
	t        *testing.T
	mu       sync.Mutex
	requests []recorded
	polls    int
	server   *httptest.Server
}

func newFakeGateway(t *testing.T) *fakeGateway {
	g := &fakeGateway{t: t}
	g.server = httptest.NewServer(http.HandlerFunc(g.serve))
	t.Cleanup(g.server.Close)
	return g
}

func (g *fakeGateway) last(method, path string) *recorded {
	g.mu.Lock()
	defer g.mu.Unlock()
	for i := len(g.requests) - 1; i >= 0; i-- {
		if g.requests[i].Method == method && g.requests[i].Path == path {
			return &g.requests[i]
		}
	}
	return nil
}

func write(w http.ResponseWriter, status int, value any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	json.NewEncoder(w).Encode(value)
}

const catalog = `[
 {"path":"tasks.getByNumericId","kind":"query","runtimeKind":"query","description":"Get a task by number","confirmation":"none","args":{"kind":"object","fields":{"id":{"kind":"number"}}}},
 {"path":"tasks.remove","kind":"mutation","runtimeKind":"reducer","description":"Remove.","confirmation":"destructive","args":{"kind":"object","fields":{"numericId":{"kind":"optional","value":{"kind":"any"}}}}},
 {"path":"workspaces.list","kind":"query","runtimeKind":"query","description":"List workspaces","confirmation":"none","args":{"kind":"object","fields":{}}}
]`

func (g *fakeGateway) serve(w http.ResponseWriter, r *http.Request) {
	rec := recorded{Method: r.Method, Path: r.URL.Path, Query: r.URL.Query(), Header: r.Header.Clone()}
	if data, _ := io.ReadAll(r.Body); len(data) > 0 {
		json.Unmarshal(data, &rec.Body)
	}
	g.mu.Lock()
	g.requests = append(g.requests, rec)
	g.mu.Unlock()
	// Every endpoint a command uses must be in the consumer contract.
	if _, ok := client.MatchOperation(r.Method, r.URL.Path); !ok {
		g.t.Errorf("%s %s is not registered in client.Operations (the CLI's gateway contract)", r.Method, r.URL.Path)
	}

	public := r.URL.Path == "/api/v1/meta" || strings.HasPrefix(r.URL.Path, "/api/v1/cli/login")
	if !public && (r.Header.Get("Authorization") != "Bearer whg_live_good" || r.Header.Get("X-Gonvex-Tenant-Id") != "whagons") {
		write(w, 401, map[string]any{"error": map[string]any{"code": "unauthorized", "message": "Unauthorized"}})
		return
	}
	switch {
	case r.URL.Path == "/api/v1/meta":
		write(w, 200, map[string]any{"apiVersion": "1.1.0", "features": []string{"functions", "device-login"}, "cli": map[string]any{"minimum": "0.0.1"}})
	case r.URL.Path == "/api/v1/me/tenants":
		write(w, 200, []map[string]any{{"tenantId": "whagons", "userId": "member-1", "name": "Ana Ruiz", "email": "ana@hotel.com", "scopes": []string{"*"}, "keyId": "k1", "keyName": "Claude Code on laptop (Whagons CLI)"}})
	case r.URL.Path == "/api/v1/me/key" && r.Method == "DELETE":
		write(w, 200, map[string]any{"ok": true, "keyId": "k1"})
	case r.URL.Path == "/api/v1/functions" && r.Method == "GET":
		w.Write([]byte(catalog))
	case strings.HasPrefix(r.URL.Path, "/api/v1/functions/"):
		var list []map[string]any
		json.Unmarshal([]byte(catalog), &list)
		for _, fn := range list {
			if fn["path"] == strings.TrimPrefix(r.URL.Path, "/api/v1/functions/") {
				write(w, 200, fn)
				return
			}
		}
		write(w, 404, map[string]any{"error": map[string]any{"code": "not_found", "message": "function is not available to API keys"}})
	case r.URL.Path == "/api/v1/functions" && r.Method == "POST":
		write(w, 200, map[string]any{"value": map[string]any{"called": rec.Body["path"], "args": rec.Body["args"]}})
	case r.URL.Path == "/api/v1/workspaces":
		write(w, 200, []map[string]any{{"_id": "ws-dev-0000000000000001", "name": "Desarrollo"}, {"_id": "ws-ops-0000000000000002", "name": "Operaciones"}})
	case r.URL.Path == "/api/v1/statuses":
		write(w, 200, []map[string]any{{"_id": "st-open", "name": "Por hacer", "categoryId": "cat-1"}, {"_id": "st-prog", "name": "En progreso", "categoryId": "cat-1"}, {"_id": "st-rev", "name": "En revisión", "categoryId": "cat-1"}})
	case r.URL.Path == "/api/v1/priorities":
		write(w, 200, []map[string]any{{"_id": "pr-high", "name": "Alta"}})
	case r.URL.Path == "/api/v1/users":
		write(w, 200, []map[string]any{{"id": "member-1", "name": "Ana Ruiz", "email": "ana@hotel.com"}, {"id": "member-2", "name": "Luis Pérez", "email": "luis@hotel.com"}})
	case r.URL.Path == "/api/v1/tasks" && r.Method == "GET":
		if id := r.URL.Query().Get("id"); id != "" {
			if id != "3465" {
				write(w, 404, map[string]any{"error": map[string]any{"code": "not_found", "message": "Task not found"}})
				return
			}
			write(w, 200, map[string]any{"_id": "task-uuid-3465", "id": 3465, "name": "Fix AC", "categoryId": "cat-1", "statusId": "st-open"})
			return
		}
		if r.URL.Query().Get("cursor") == "" {
			w.Header().Set("X-Next-Cursor", "Mg")
			write(w, 200, []map[string]any{{"_id": "t1", "id": 1, "name": "One"}, {"_id": "t2", "id": 2, "name": "Two"}})
			return
		}
		write(w, 200, []map[string]any{{"_id": "t3", "id": 3, "name": "Three"}})
	case r.URL.Path == "/api/v1/tasks" && r.Method == "POST":
		write(w, 200, map[string]any{"taskId": "task-new", "id": 4000})
	case r.URL.Path == "/api/v1/tasks" && r.Method == "PATCH":
		write(w, 200, map[string]any{"taskId": rec.Body["taskId"], "id": 3465})
	case r.URL.Path == "/api/v1/task-comments" && r.Method == "POST":
		write(w, 200, map[string]any{"_id": "note-1", "id": "note-1"})
	case r.URL.Path == "/api/v1/cli/login" && r.Method == "POST":
		write(w, 200, map[string]any{"deviceCode": "dc-1", "userCode": "BCDF-GHJK", "verificationUri": "https://staging.whagons.com/cli/authorize", "verificationUriComplete": "https://staging.whagons.com/cli/authorize?code=BCDF-GHJK", "expiresIn": 60, "interval": 1})
	case r.URL.Path == "/api/v1/cli/login/token":
		g.mu.Lock()
		g.polls++
		n := g.polls
		g.mu.Unlock()
		if n == 1 {
			write(w, 400, map[string]any{"error": map[string]any{"code": "authorization_pending", "message": "waiting"}})
			return
		}
		write(w, 200, map[string]any{"apiKey": "whg_live_good", "tenantId": "whagons", "keyId": "k1", "keyName": "Test on host (Whagons CLI)", "scopes": []string{"*"}, "user": map[string]any{"id": "member-1", "email": "ana@hotel.com", "name": "Ana Ruiz"}, "appUrl": "https://whagons.staging.whagons.com"})
	default:
		write(w, 404, map[string]any{"error": map[string]any{"code": "not_found", "message": "no route " + r.Method + " " + r.URL.Path}})
	}
}

// env isolates config and points the CLI at the fake gateway.
func env(t *testing.T, g *fakeGateway, key string) {
	t.Helper()
	t.Setenv("WHAGONS_CONFIG_DIR", t.TempDir())
	t.Setenv("WHAGONS_API_URL", g.server.URL)
	t.Setenv("WHAGONS_API_KEY", key)
	t.Setenv("WHAGONS_TENANT", "whagons")
	t.Setenv("WHAGONS_NO_UPDATE_CHECK", "1")
	t.Setenv("WHAGONS_AGENT", "Test Agent")
	t.Setenv("WHAGONS_NO_BROWSER", "1")
	for _, name := range []string{"WHAGONS_PROFILE", "WHAGONS_ENV", "WHAGONS_APP_URL"} {
		t.Setenv(name, "")
	}
}

func run(t *testing.T, stdin string, args ...string) (int, string, string) {
	t.Helper()
	var out, errBuf bytes.Buffer
	code := Run(args, strings.NewReader(stdin), &out, &errBuf)
	return code, out.String(), errBuf.String()
}

func decode(t *testing.T, text string) any {
	t.Helper()
	var value any
	if err := json.Unmarshal([]byte(text), &value); err != nil {
		t.Fatalf("not JSON: %q (%v)", text, err)
	}
	return value
}

func TestWhoami(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "whg_live_good")
	code, out, errText := run(t, "", "whoami")
	if code != 0 {
		t.Fatalf("exit %d: %s", code, errText)
	}
	result := decode(t, out).(map[string]any)
	if result["verified"] != true || result["actsAs"] != "Test Agent on behalf of Ana Ruiz <ana@hotel.com>" {
		t.Fatalf("unexpected whoami: %v", result)
	}
	if got := g.last("GET", "/api/v1/me/tenants").Header.Get("X-Whagons-Agent"); got != "Test Agent" {
		t.Fatalf("agent header %q", got)
	}
}

func TestBadKeyExitCode(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "whg_live_bad")
	code, _, errText := run(t, "", "tasks", "list")
	if code != output.ExitAuth {
		t.Fatalf("exit %d, want %d", code, output.ExitAuth)
	}
	body := decode(t, errText).(map[string]any)["error"].(map[string]any)
	if body["code"] != "unauthorized" || body["hint"] == "" {
		t.Fatalf("error body %v", body)
	}
}

func TestNotLoggedIn(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "")
	code, out, _ := run(t, "", "whoami")
	if code != output.ExitAuth {
		t.Fatalf("whoami without a key must exit %d, got %d", output.ExitAuth, code)
	}
	if decode(t, out).(map[string]any)["loggedIn"] != false {
		t.Fatalf("status should still print: %s", out)
	}
}

func TestTasksListResolvesNamesAndPaginates(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "whg_live_good")
	code, out, errText := run(t, "", "tasks", "list", "--workspace", "desarrollo", "--status", "en progreso", "--assigned-to", "luis", "--all")
	if code != 0 {
		t.Fatalf("exit %d: %s", code, errText)
	}
	if n := len(decode(t, out).([]any)); n != 3 {
		t.Fatalf("--all should merge pages, got %d rows", n)
	}
	req := g.last("GET", "/api/v1/tasks")
	for key, want := range map[string]string{"workspaceId": "ws-dev-0000000000000001", "statusId": "st-prog", "assignedTo": "member-2", "cursor": "Mg"} {
		if got := req.Query[key]; len(got) != 1 || got[0] != want {
			t.Errorf("%s = %v, want %s", key, got, want)
		}
	}
}

func TestAmbiguousName(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "whg_live_good")
	code, _, errText := run(t, "", "tasks", "list", "--status", "en")
	if code != output.ExitInvalid || !strings.Contains(errText, "ambiguous") {
		t.Fatalf("exit %d: %s", code, errText)
	}
}

func TestTasksCreateAndUpdate(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "whg_live_good")
	code, out, errText := run(t, "", "tasks", "create", "--name", "Fix AC", "--workspace", "Operaciones", "--assign", "me,Luis Pérez", "--priority", "alta", "--due", "2030-01-02")
	if code != 0 {
		t.Fatalf("create exit %d: %s", code, errText)
	}
	if decode(t, out).(map[string]any)["id"].(float64) != 4000 {
		t.Fatalf("create output %s", out)
	}
	body := g.last("POST", "/api/v1/tasks").Body
	if body["workspaceId"] != "ws-ops-0000000000000002" || body["priorityId"] != "pr-high" {
		t.Fatalf("create body %v", body)
	}
	if ids := body["userIds"].([]any); len(ids) != 2 || ids[0] != "member-1" || ids[1] != "member-2" {
		t.Fatalf("assignees %v", body["userIds"])
	}
	if _, ok := body["dueDate"].(float64); !ok {
		t.Fatalf("due date missing: %v", body)
	}

	code, _, errText = run(t, "", "tasks", "update", "3465", "--status", "En Revision")
	if code != 0 {
		t.Fatalf("update exit %d: %s", code, errText)
	}
	patch := g.last("PATCH", "/api/v1/tasks").Body
	if patch["taskId"] != "task-uuid-3465" || patch["updates"].(map[string]any)["statusId"] != "st-rev" {
		t.Fatalf("patch body %v", patch)
	}
	if statuses := g.last("GET", "/api/v1/statuses"); statuses.Query["categoryId"][0] != "cat-1" {
		t.Fatalf("status lookup must be scoped to the task's category: %v", statuses.Query)
	}
}

func TestCommentFromStdin(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "whg_live_good")
	code, _, errText := run(t, "Deployed in build 42\n", "tasks", "comment", "3465", "-")
	if code != 0 {
		t.Fatalf("exit %d: %s", code, errText)
	}
	body := g.last("POST", "/api/v1/task-comments").Body
	if body["taskId"] != "task-uuid-3465" || body["note"] != "Deployed in build 42" {
		t.Fatalf("comment body %v", body)
	}
}

func TestTaskNotFound(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "whg_live_good")
	code, _, _ := run(t, "", "tasks", "get", "999")
	if code != output.ExitNotFound {
		t.Fatalf("exit %d, want %d", code, output.ExitNotFound)
	}
}

func TestCallCoercesAndGuardsDestructive(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "whg_live_good")
	code, out, errText := run(t, "", "call", "tasks.getByNumericId", "-a", "id=3465")
	if code != 0 {
		t.Fatalf("exit %d: %s", code, errText)
	}
	value := decode(t, out).(map[string]any)
	if value["args"].(map[string]any)["id"].(float64) != 3465 {
		t.Fatalf("id must be sent as a number: %v", value)
	}
	code, _, errText = run(t, "", "call", "tasks.remove", "-a", "numericId:=3465")
	if code != output.ExitUsage || !strings.Contains(errText, "confirmation_required") {
		t.Fatalf("destructive call without --yes: exit %d %s", code, errText)
	}
	if g.last("POST", "/api/v1/functions").Body["path"] == "tasks.remove" {
		t.Fatal("the destructive call must not reach the server")
	}
	code, _, errText = run(t, "", "call", "tasks.remove", "-a", "numericId:=3465", "--yes")
	if code != 0 {
		t.Fatalf("with --yes: exit %d %s", code, errText)
	}
	code, out, _ = run(t, `{"id": 7}`, "call", "tasks.getByNumericId", "-", "--dry-run")
	if code != 0 || decode(t, out).(map[string]any)["dryRun"] != true {
		t.Fatalf("dry run: %d %s", code, out)
	}
	code, _, _ = run(t, "", "call", "does.notExist")
	if code != output.ExitNotFound {
		t.Fatalf("unknown function exit %d", code)
	}
}

func TestCallTakesDataLikeAPI(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "whg_live_good")
	code, out, errText := run(t, "", "call", "tasks.getByNumericId", "-d", `{"id": 12}`)
	if code != 0 {
		t.Fatalf("exit %d: %s", code, errText)
	}
	if id := decode(t, out).(map[string]any)["args"].(map[string]any)["id"]; id != float64(12) {
		t.Fatalf("-d JSON: id=%v", id)
	}
	file := filepath.Join(t.TempDir(), "args.json")
	if err := os.WriteFile(file, []byte(`{"id": 13}`), 0o600); err != nil {
		t.Fatal(err)
	}
	code, out, errText = run(t, "", "call", "tasks.getByNumericId", "-d", "@"+file, "-a", "id=14")
	if code != 0 {
		t.Fatalf("exit %d: %s", code, errText)
	}
	if id := decode(t, out).(map[string]any)["args"].(map[string]any)["id"]; id != float64(14) {
		t.Fatalf("-a must override -d @file: id=%v", id)
	}
	code, out, _ = run(t, `{"id": 15}`, "call", "tasks.getByNumericId", "-d", "-", "--dry-run")
	if code != 0 || decode(t, out).(map[string]any)["args"].(map[string]any)["id"] != float64(15) {
		t.Fatalf("-d - reads stdin: %d %s", code, out)
	}
	code, _, _ = run(t, "", "call", "tasks.getByNumericId", `{"id": 1}`, "-d", `{"id": 2}`)
	if code != output.ExitUsage {
		t.Fatalf("JSON twice must be a usage error, got exit %d", code)
	}
}

func TestFunctionsSearchAndDescribe(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "whg_live_good")
	code, out, _ := run(t, "", "functions", "search", "remove")
	if code != 0 || len(decode(t, out).([]any)) != 1 {
		t.Fatalf("search: %d %s", code, out)
	}
	code, out, _ = run(t, "", "functions", "describe", "tasks.remove")
	if code != 0 {
		t.Fatalf("describe exit %d", code)
	}
	described := decode(t, out).(map[string]any)
	if !strings.Contains(described["example"].(string), "--yes") || described["confirmation"] != "destructive" {
		t.Fatalf("describe: %v", described)
	}
}

func TestAPICommand(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "whg_live_good")
	code, out, errText := run(t, "", "api", "GET", "tasks", "-Q", "limit=2", "--jq", "length")
	if code != 0 || strings.TrimSpace(out) != "2" {
		t.Fatalf("api: %d %q %s", code, out, errText)
	}
	if g.last("GET", "/api/v1/tasks").Query["limit"][0] != "2" {
		t.Fatal("query param not sent")
	}
	code, _, _ = run(t, "", "api", "POST", "task-comments", "-a", "taskId=x", "-a", "note=hi")
	if code != 0 || g.last("POST", "/api/v1/task-comments").Body["note"] != "hi" {
		t.Fatalf("api post: %d", code)
	}
}

func TestBrowserLoginSavesProfileAndLogoutRevokes(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "")
	code, out, errText := run(t, "", "auth", "login", "--no-browser")
	if code != 0 {
		t.Fatalf("login exit %d: %s", code, errText)
	}
	if !strings.Contains(errText, "BCDF-GHJK") {
		t.Fatalf("login must show the code: %s", errText)
	}
	summary := decode(t, out).(map[string]any)
	if summary["tenant"] != "whagons" || strings.Contains(summary["key"].(string), "good") || !strings.HasPrefix(summary["key"].(string), "whg_live_") {
		t.Fatalf("login summary %v", summary)
	}
	start := g.last("POST", "/api/v1/cli/login").Body
	if start["agent"] != "Test Agent" || start["client"] != "whagons-cli" {
		t.Fatalf("login start body %v", start)
	}
	data, err := os.ReadFile(filepath.Join(os.Getenv("WHAGONS_CONFIG_DIR"), "config.json"))
	if err != nil || !strings.Contains(string(data), "whg_live_good") {
		t.Fatalf("profile not saved: %v", err)
	}
	// The saved login works without WHAGONS_API_KEY.
	code, _, errText = run(t, "", "whoami")
	if code != 0 {
		t.Fatalf("whoami after login: %d %s", code, errText)
	}
	code, out, _ = run(t, "", "auth", "logout")
	if code != 0 || decode(t, out).(map[string]any)["revoked"] != true || g.last("DELETE", "/api/v1/me/key") == nil {
		t.Fatalf("logout: %d %s", code, out)
	}
	code, _, _ = run(t, "", "whoami")
	if code != output.ExitAuth {
		t.Fatalf("after logout whoami must fail with %d, got %d", output.ExitAuth, code)
	}
}

func TestLoginNoWaitThenWait(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "")
	code, out, _ := run(t, "", "auth", "login", "--no-wait")
	pending := decode(t, out).(map[string]any)
	if code != 0 || pending["status"] != "pending" || pending["userCode"] != "BCDF-GHJK" {
		t.Fatalf("no-wait: %d %v", code, pending)
	}
	code, out, errText := run(t, "", "auth", "wait")
	if code != 0 || decode(t, out).(map[string]any)["tenant"] != "whagons" {
		t.Fatalf("wait: %d %s %s", code, out, errText)
	}
}

func TestWithToken(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "")
	code, out, errText := run(t, "whg_live_good\n", "auth", "login", "--with-token")
	if code != 0 {
		t.Fatalf("with-token exit %d: %s", code, errText)
	}
	if decode(t, out).(map[string]any)["keyName"] != "Claude Code on laptop (Whagons CLI)" {
		t.Fatalf("summary %s", out)
	}
	code, _, _ = run(t, "not-a-key\n", "auth", "login", "--with-token")
	if code != output.ExitUsage {
		t.Fatalf("bad key format exit %d", code)
	}
}

func TestGuideAndVersion(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "")
	code, out, _ := run(t, "", "guide")
	if code != 0 || !strings.Contains(out, "whagons auth login --no-wait") {
		t.Fatalf("guide: %d", code)
	}
	code, out, _ = run(t, "", "version")
	if code != 0 || !strings.Contains(out, `"version"`) {
		t.Fatalf("version: %d %s", code, out)
	}
}

func TestUsageErrorsExit2(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "whg_live_good")
	for _, args := range [][]string{{"tasks", "get"}, {"nope"}, {"tasks", "list", "--bogus"}, {"call"}} {
		code, _, _ := run(t, "", args...)
		if code != output.ExitUsage {
			t.Errorf("%v: exit %d, want %d", args, code, output.ExitUsage)
		}
	}
}

func TestTasksOpenLinksToTheTaskDialog(t *testing.T) {
	g := newFakeGateway(t)
	env(t, g, "whg_live_good")
	code, out, errText := run(t, "", "tasks", "open", "#3465", "--print")
	if code != 0 {
		t.Fatalf("exit %d: %s", code, errText)
	}
	want := "https://whagons.staging.whagons.com/workspace/all?search=3465&taskOpen=details"
	if got := decode(t, out).(map[string]any)["url"]; got != want {
		t.Fatalf("number: got %v, want %s", got, want)
	}
	t.Setenv("WHAGONS_TENANT", "tenant_07ea17fe")
	code, out, _ = run(t, "", "tasks", "open", "019fdf4f-ddb4-7728-b808-9ba0b0bef86f", "--print")
	want = "https://staging.whagons.com/workspace/all?task=019fdf4f-ddb4-7728-b808-9ba0b0bef86f&taskOpen=details"
	if got := decode(t, out).(map[string]any)["url"]; code != 0 || got != want {
		t.Fatalf("id with a tenant id: got %v (exit %d), want %s", got, code, want)
	}
}
