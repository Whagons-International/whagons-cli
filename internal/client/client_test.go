package client

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/Whagons-International/whagons-cli/internal/agentenv"
	"github.com/Whagons-International/whagons-cli/internal/output"
)

func newTestClient(t *testing.T, handler http.HandlerFunc) *Client {
	t.Helper()
	server := httptest.NewServer(handler)
	t.Cleanup(server.Close)
	c := New(server.URL, "whg_live_test", "whagons")
	c.Agent = agentenv.Agent{Name: "Claude Code", Version: "2.1.282", ID: "claude-code"}
	return c
}

func TestHeaders(t *testing.T) {
	var seen http.Header
	c := newTestClient(t, func(w http.ResponseWriter, r *http.Request) {
		seen = r.Header.Clone()
		w.Write([]byte(`{"ok":true}`))
	})
	if _, err := c.Do(context.Background(), Request{Method: "POST", Path: "/api/v1/tasks", Body: map[string]any{"a": 1}}); err != nil {
		t.Fatal(err)
	}
	checks := map[string]string{
		"Authorization":      "Bearer whg_live_test",
		"X-Gonvex-Tenant-Id": "whagons",
		"X-Whagons-Agent":    "Claude Code 2.1.282",
		"Content-Type":       "application/json",
	}
	for key, want := range checks {
		if got := seen.Get(key); got != want {
			t.Errorf("%s = %q, want %q", key, got, want)
		}
	}
	if !strings.HasPrefix(seen.Get("X-Whagons-Client"), "whagons-cli/") || !strings.HasPrefix(seen.Get("User-Agent"), "whagons-cli/") {
		t.Errorf("client identification missing: %v", seen)
	}
	if len(seen.Get("Idempotency-Key")) != 32 {
		t.Errorf("writes need an Idempotency-Key, got %q", seen.Get("Idempotency-Key"))
	}
}

func TestNoAuthSkipsKey(t *testing.T) {
	c := newTestClient(t, func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "" || r.Header.Get("X-Gonvex-Tenant-Id") != "" {
			t.Errorf("public request leaked credentials")
		}
		w.Write([]byte(`{"apiVersion":"1.1.0","features":["device-login"]}`))
	})
	c.APIKey, c.Tenant = "", ""
	meta, err := c.Meta(context.Background())
	if err != nil || meta == nil || !meta.HasFeature("device-login") {
		t.Fatalf("meta = %+v, %v", meta, err)
	}
}

func TestMissingCredentials(t *testing.T) {
	c := New("https://example.invalid", "", "whagons")
	_, err := c.Do(context.Background(), Request{Path: "/api/v1/tasks"})
	var e *output.Error
	if !errors.As(err, &e) || e.Exit != output.ExitAuth {
		t.Fatalf("missing key must be an auth error, got %v", err)
	}
}

func TestRetriesRateLimitsAndSafeReads(t *testing.T) {
	var calls int32
	c := newTestClient(t, func(w http.ResponseWriter, r *http.Request) {
		n := atomic.AddInt32(&calls, 1)
		if n == 1 {
			w.Header().Set("Retry-After", "0")
			w.WriteHeader(http.StatusTooManyRequests)
			return
		}
		if n == 2 {
			w.WriteHeader(http.StatusServiceUnavailable)
			return
		}
		w.Write([]byte(`[]`))
	})
	start := time.Now()
	if _, err := c.Do(context.Background(), Request{Path: "/api/v1/tasks"}); err != nil {
		t.Fatal(err)
	}
	if calls != 3 {
		t.Fatalf("expected 3 attempts, got %d", calls)
	}
	if time.Since(start) > 5*time.Second {
		t.Fatal("retries took too long")
	}
}

func TestWritesAreNotRetriedOn5xx(t *testing.T) {
	var calls int32
	c := newTestClient(t, func(w http.ResponseWriter, r *http.Request) {
		atomic.AddInt32(&calls, 1)
		w.WriteHeader(http.StatusServiceUnavailable)
	})
	_, err := c.Do(context.Background(), Request{Method: "POST", Path: "/api/v1/tasks", Body: map[string]any{}})
	var e *output.Error
	if !errors.As(err, &e) || e.Exit != output.ExitServer {
		t.Fatalf("want server error, got %v", err)
	}
	if calls != 1 {
		t.Fatalf("a failed write must not be repeated, got %d calls", calls)
	}
}

func TestErrorShapes(t *testing.T) {
	cases := []struct {
		status int
		body   string
		code   string
		exit   int
		msg    string
	}{
		{404, `{"error":{"code":"not_found","message":"function \"x\" is not available to API keys"}}`, "not_found", output.ExitNotFound, "function \"x\" is not available to API keys"},
		{400, `{"error":"invalid tenant","code":"tenant_mismatch"}`, "tenant_mismatch", output.ExitInvalid, "invalid tenant"},
		{401, `{"message":"Unauthorized"}`, "unauthorized", output.ExitAuth, "Unauthorized"},
		{403, ``, "forbidden", output.ExitForbidden, "HTTP 403 Forbidden"},
		{426, `{"error":{"code":"update_required","message":"too old"}}`, "update_required", output.ExitUpdateRequired, "too old"},
		{502, `<html>bad gateway</html>`, "bad_gateway", output.ExitServer, "HTTP 502 Bad Gateway"},
	}
	for _, tc := range cases {
		c := newTestClient(t, func(w http.ResponseWriter, r *http.Request) {
			w.Header().Set("X-Request-Id", "req-1")
			w.WriteHeader(tc.status)
			w.Write([]byte(tc.body))
		})
		_, err := c.Do(context.Background(), Request{Method: "POST", Path: "/api/v1/x"})
		var e *output.Error
		if !errors.As(err, &e) {
			t.Fatalf("%d: not an output.Error: %v", tc.status, err)
		}
		if e.Code != tc.code || e.Exit != tc.exit || e.Message != tc.msg || e.RequestID != "req-1" {
			t.Errorf("%d: got code=%s exit=%d msg=%q rid=%q", tc.status, e.Code, e.Exit, e.Message, e.RequestID)
		}
	}
}

func TestFunctionsCatalogAndLegacyFallback(t *testing.T) {
	c := newTestClient(t, func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == "GET" && r.URL.Path == "/api/v1/functions":
			// Legacy servers ignore filters and use the runtime's kind names.
			w.Write([]byte(`[{"path":"tasks.list","kind":"query"},{"path":"tasks.create","kind":"reducer","description":"Create a task"},{"path":"reports.run","kind":"action"}]`))
		case r.Method == "GET" && strings.HasPrefix(r.URL.Path, "/api/v1/functions/"):
			http.NotFound(w, r) // no describe endpoint on legacy servers
		case r.Method == "POST" && r.URL.Path == "/api/v1/functions":
			var body map[string]any
			json.NewDecoder(r.Body).Decode(&body)
			json.NewEncoder(w).Encode(map[string]any{"value": body})
		}
	})
	ctx := context.Background()
	all, err := c.ListFunctions(ctx, FunctionQuery{})
	if err != nil || len(all) != 3 || all[1].Path != "tasks.create" || all[1].Kind != "mutation" {
		t.Fatalf("list: %+v %v", all, err)
	}
	filtered, _ := c.ListFunctions(ctx, FunctionQuery{Search: "create task"})
	if len(filtered) != 1 || filtered[0].Path != "tasks.create" {
		t.Fatalf("search must match every word: %+v", filtered)
	}
	writes, _ := c.ListFunctions(ctx, FunctionQuery{Kind: "reducer"})
	if len(writes) != 1 {
		t.Fatalf("kind filter: %+v", writes)
	}
	fn, err := c.GetFunction(ctx, "tasks.create")
	if err != nil || fn.Path != "tasks.create" {
		t.Fatalf("describe fallback: %+v %v", fn, err)
	}
	if _, err := c.GetFunction(ctx, "nope.nothing"); err == nil {
		t.Fatal("unknown function must fail")
	}
	value, err := c.CallFunction(ctx, "tasks.create", map[string]any{"name": "x"})
	if err != nil || !strings.Contains(string(value), `"path":"tasks.create"`) {
		t.Fatalf("call: %s %v", value, err)
	}
}

func TestDeviceLoginPolling(t *testing.T) {
	var polls int32
	c := newTestClient(t, func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/api/v1/cli/login":
			w.Write([]byte(`{"deviceCode":"dc","userCode":"BCDF-GHJK","verificationUri":"https://app/cli/authorize","verificationUriComplete":"https://app/cli/authorize?code=BCDF-GHJK","expiresIn":60,"interval":1}`))
		case "/api/v1/cli/login/token":
			if atomic.AddInt32(&polls, 1) == 1 {
				w.WriteHeader(http.StatusBadRequest)
				w.Write([]byte(`{"error":{"code":"authorization_pending","message":"waiting"}}`))
				return
			}
			w.Write([]byte(`{"apiKey":"whg_live_new","tenantId":"whagons","keyId":"k1","user":{"id":"u1","email":"a@b.c","name":"Ana"}}`))
		}
	})
	start, err := c.StartLogin(context.Background(), LoginRequest{Client: "whagons-cli"})
	if err != nil || start.UserCode != "BCDF-GHJK" {
		t.Fatalf("start: %+v %v", start, err)
	}
	result, err := c.WaitForLogin(context.Background(), start)
	if err != nil || result.APIKey != "whg_live_new" || result.User.Name != "Ana" {
		t.Fatalf("wait: %+v %v", result, err)
	}
}

func TestDeviceLoginDenied(t *testing.T) {
	c := newTestClient(t, func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusBadRequest)
		w.Write([]byte(`{"error":{"code":"access_denied","message":"denied"}}`))
	})
	_, err := c.WaitForLogin(context.Background(), &LoginStart{DeviceCode: "dc", Interval: 1, ExpiresIn: 30})
	var e *output.Error
	if !errors.As(err, &e) || e.Code != "access_denied" || e.Exit != output.ExitAuth {
		t.Fatalf("want access_denied, got %v", err)
	}
}
