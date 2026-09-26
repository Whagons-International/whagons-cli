package client

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/url"
	"sort"
	"strings"

	"github.com/Whagons-International/whagons-cli/internal/output"
)

// Meta is GET /api/v1/meta: versions and features, no auth required.
type Meta struct {
	APIVersion     string   `json:"apiVersion"`
	GatewayVersion string   `json:"gatewayVersion,omitempty"`
	Environment    string   `json:"environment,omitempty"`
	Features       []string `json:"features,omitempty"`
	CLI            struct {
		Minimum     string `json:"minimum,omitempty"`
		Recommended string `json:"recommended,omitempty"`
		Latest      string `json:"latest,omitempty"`
	} `json:"cli"`
	AppURL  string `json:"appUrl,omitempty"`
	DocsURL string `json:"docsUrl,omitempty"`
}

// HasFeature reports whether the server advertises a feature.
func (m *Meta) HasFeature(name string) bool {
	for _, feature := range m.Features {
		if feature == name {
			return true
		}
	}
	return false
}

// Meta fetches server metadata. Servers without /meta (the legacy Go
// runtime) return a 404, reported as a nil Meta and no error.
func (c *Client) Meta(ctx context.Context) (*Meta, error) {
	resp, err := c.Do(ctx, Request{Method: http.MethodGet, Path: "/api/v1/meta", NoAuth: true})
	if err != nil {
		var e *output.Error
		if errors.As(err, &e) && (e.Status == http.StatusNotFound || e.Status == http.StatusMethodNotAllowed) {
			return nil, nil
		}
		return nil, err
	}
	var meta Meta
	if err := resp.JSON(&meta); err != nil {
		return nil, err
	}
	return &meta, nil
}

// Identity is one entry of GET /api/v1/me/tenants: who the key acts as.
type Identity struct {
	TenantID  string   `json:"tenantId"`
	UserID    string   `json:"userId"`
	Name      string   `json:"name"`
	Email     string   `json:"email"`
	Scopes    []string `json:"scopes"`
	KeyID     string   `json:"keyId,omitempty"`
	KeyName   string   `json:"keyName,omitempty"`
	KeyHint   string   `json:"keyHint,omitempty"`
	ExpiresAt any      `json:"expiresAt,omitempty"`
	AccountID string   `json:"accountId,omitempty"`
	// Permissions is the key's permission subset; empty means the creator's
	// full permissions.
	Permissions []string `json:"permissions,omitempty"`
}

// Identity verifies the key and returns who it acts as.
func (c *Client) Identity(ctx context.Context) (*Identity, error) {
	resp, err := c.Do(ctx, Request{Method: http.MethodGet, Path: "/api/v1/me/tenants"})
	if err != nil {
		return nil, err
	}
	var list []Identity
	if err := resp.JSON(&list); err != nil {
		// Some servers answer with a single object.
		var single Identity
		if json.Unmarshal(resp.Body, &single) == nil && single.TenantID != "" {
			return &single, nil
		}
		return nil, err
	}
	if len(list) == 0 {
		return nil, &output.Error{Code: "no_identity", Message: "the server returned no identity for this key", Exit: output.ExitAuth}
	}
	return &list[0], nil
}

// Function is one entry of the function catalog.
type Function struct {
	Path string `json:"path"`
	// Kind is query, mutation or action. Staging's runtime calls mutations
	// "reducers"; the gateway reports "mutation" for v1 compatibility and
	// the runtime's own name in RuntimeKind.
	Kind         string          `json:"kind"`
	RuntimeKind  string          `json:"runtimeKind,omitempty"`
	Description  string          `json:"description,omitempty"`
	Module       string          `json:"module,omitempty"`
	Confirmation string          `json:"confirmation,omitempty"`
	Tags         []string        `json:"tags,omitempty"`
	Args         json.RawMessage `json:"args,omitempty"`
	Returns      json.RawMessage `json:"returns,omitempty"`
}

// ReadOnly reports whether calling the function cannot change data.
func (f Function) ReadOnly() bool { return strings.EqualFold(f.Kind, "query") }

// FunctionQuery filters the catalog.
type FunctionQuery struct {
	Search        string
	Kind          string
	IncludeSchema bool
}

// ListFunctions returns the callable functions, sorted by path. Filtering
// also happens locally so it works against servers that ignore the params.
func (c *Client) ListFunctions(ctx context.Context, q FunctionQuery) ([]Function, error) {
	query := url.Values{}
	if q.Search != "" {
		query.Set("q", q.Search)
	}
	if q.Kind != "" {
		query.Set("kind", normalizeKind(q.Kind))
	}
	if q.IncludeSchema {
		query.Set("include", "schema")
	}
	resp, err := c.Do(ctx, Request{Method: http.MethodGet, Path: "/api/v1/functions", Query: query})
	if err != nil {
		return nil, err
	}
	var functions []Function
	if err := resp.JSON(&functions); err != nil {
		var wrapped struct {
			Functions []Function `json:"functions"`
		}
		if json.Unmarshal(resp.Body, &wrapped) != nil {
			return nil, err
		}
		functions = wrapped.Functions
	}
	filtered := functions[:0]
	for _, function := range functions {
		function.Kind = normalizeKind(function.Kind)
		if q.Kind != "" && function.Kind != normalizeKind(q.Kind) {
			continue
		}
		if q.Search != "" && !matchesSearch(function, q.Search) {
			continue
		}
		filtered = append(filtered, function)
	}
	sort.Slice(filtered, func(i, j int) bool { return filtered[i].Path < filtered[j].Path })
	return filtered, nil
}

// GetFunction returns one function with its argument schema. Servers without
// the describe endpoint fall back to the catalog entry.
func (c *Client) GetFunction(ctx context.Context, path string) (*Function, error) {
	path = strings.TrimSpace(path)
	resp, err := c.Do(ctx, Request{Method: http.MethodGet, Path: "/api/v1/functions/" + url.PathEscape(path)})
	if err == nil {
		var function Function
		if err := resp.JSON(&function); err != nil {
			return nil, err
		}
		function.Kind = normalizeKind(function.Kind)
		return &function, nil
	}
	var e *output.Error
	if !errors.As(err, &e) || (e.Status != http.StatusNotFound && e.Status != http.StatusMethodNotAllowed) {
		return nil, err
	}
	functions, listErr := c.ListFunctions(ctx, FunctionQuery{IncludeSchema: true})
	if listErr != nil {
		return nil, listErr
	}
	for i := range functions {
		if functions[i].Path == path {
			return &functions[i], nil
		}
	}
	return nil, &output.Error{Code: "not_found", Message: "function " + path + " is not available to this key", Hint: "search with `whagons functions list --search <text>`", Status: http.StatusNotFound, Exit: output.ExitNotFound}
}

// CallFunction runs a function as the key's user and returns its value.
func (c *Client) CallFunction(ctx context.Context, path string, args any) (json.RawMessage, error) {
	if args == nil {
		args = map[string]any{}
	}
	resp, err := c.Do(ctx, Request{Method: http.MethodPost, Path: "/api/v1/functions", Body: map[string]any{"path": strings.TrimSpace(path), "args": args}})
	if err != nil {
		return nil, err
	}
	var envelope struct {
		Value json.RawMessage `json:"value"`
	}
	if err := resp.JSON(&envelope); err != nil {
		return nil, err
	}
	if envelope.Value == nil {
		return json.RawMessage("null"), nil
	}
	return envelope.Value, nil
}

func normalizeKind(kind string) string {
	switch strings.ToLower(strings.TrimSpace(kind)) {
	case "reducer", "mutation", "write":
		return "mutation"
	case "query", "read":
		return "query"
	case "action":
		return "action"
	}
	return strings.ToLower(strings.TrimSpace(kind))
}

func matchesSearch(function Function, search string) bool {
	haystack := strings.ToLower(function.Path + " " + function.Description + " " + function.Module + " " + strings.Join(function.Tags, " "))
	for _, term := range strings.Fields(strings.ToLower(search)) {
		if !strings.Contains(haystack, term) {
			return false
		}
	}
	return true
}

// Get is a GET on an /api/v1 path returning raw JSON.
func (c *Client) Get(ctx context.Context, path string, query url.Values) (json.RawMessage, error) {
	resp, err := c.Do(ctx, Request{Method: http.MethodGet, Path: path, Query: query})
	if err != nil {
		return nil, err
	}
	return json.RawMessage(resp.Body), nil
}

// Send performs a write on an /api/v1 path and returns raw JSON.
func (c *Client) Send(ctx context.Context, method, path string, query url.Values, body any) (json.RawMessage, error) {
	resp, err := c.Do(ctx, Request{Method: method, Path: path, Query: query, Body: body})
	if err != nil {
		return nil, err
	}
	if len(resp.Body) == 0 {
		return json.RawMessage("null"), nil
	}
	return json.RawMessage(resp.Body), nil
}
