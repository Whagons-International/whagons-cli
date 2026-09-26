package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"strings"

	"github.com/spf13/cobra"

	"github.com/Whagons-International/whagons-cli/internal/client"
	"github.com/Whagons-International/whagons-cli/internal/output"
)

func (a *App) apiCmd() *cobra.Command {
	var (
		data    string
		pairs   []string
		query   []string
		headers []string
		all     bool
		include bool
	)
	cmd := &cobra.Command{
		Use:   "api <METHOD> <path>",
		Short: "Call any /api/v1 endpoint directly",
		Long: `Send a raw request to the Whagons External API with your key and tenant.
Paths without a leading /api/ are relative to /api/v1/. See the reference at
https://docs.staging.whagons.com/docs/external-api/reference.`,
		Example: `  whagons api GET tasks -q assignedToMe=true -q limit=20
  whagons api GET task-comments -q taskId=abc123 --all
  whagons api POST task-comments -a taskId=abc123 -a note="Ready for review"
  whagons api PATCH tasks -d '{"taskId":"abc123","updates":{"name":"New name"}}'
  whagons api GET meta`,
		Args: cobra.ExactArgs(2),
		RunE: func(cmd *cobra.Command, args []string) error {
			method := strings.ToUpper(strings.TrimSpace(args[0]))
			switch method {
			case http.MethodGet, http.MethodPost, http.MethodPatch, http.MethodPut, http.MethodDelete, http.MethodHead:
			default:
				return output.Usage("unsupported method %q", args[0])
			}
			path := apiPath(args[1])
			c, _, err := a.client()
			if err != nil {
				return err
			}
			values := url.Values{}
			for _, pair := range query {
				key, value, ok := strings.Cut(pair, "=")
				if !ok || key == "" {
					return output.Usage("-q expects key=value, got %q", pair)
				}
				values.Add(key, value)
			}
			req := client.Request{Method: method, Path: path, Query: values, Headers: http.Header{}}
			for _, header := range headers {
				key, value, ok := strings.Cut(header, ":")
				if !ok {
					return output.Usage("-H expects 'Name: value', got %q", header)
				}
				req.Headers.Add(strings.TrimSpace(key), strings.TrimSpace(value))
			}
			// Public endpoints work without a login.
			if strings.HasPrefix(path, "/api/v1/meta") || strings.HasPrefix(path, "/api/v1/cli/login") {
				req.NoAuth = c.APIKey == ""
			}
			body, err := apiBody(data, pairs, a.stdin)
			if err != nil {
				return err
			}
			if body != nil {
				req.RawBody = body
			}
			if all && method == http.MethodGet {
				items, err := paginate(cmd.Context(), c, req)
				if err != nil {
					return err
				}
				return a.print(items)
			}
			resp, err := c.Do(cmd.Context(), req)
			if err != nil {
				return err
			}
			if include {
				fmt.Fprintf(a.stderr, "HTTP %d\n", resp.Status)
				for key, values := range resp.Header {
					fmt.Fprintf(a.stderr, "%s: %s\n", key, strings.Join(values, ", "))
				}
				fmt.Fprintln(a.stderr)
			}
			if len(resp.Body) == 0 {
				return a.print(map[string]any{"status": resp.Status})
			}
			if !json.Valid(resp.Body) {
				_, err := a.stdout.Write(resp.Body)
				return err
			}
			return a.print(json.RawMessage(resp.Body))
		},
	}
	cmd.Flags().StringVarP(&data, "data", "d", "", "JSON body, @file, or - for stdin")
	cmd.Flags().StringArrayVarP(&pairs, "arg", "a", nil, "body field key=value (string) or key:=json (repeatable)")
	cmd.Flags().StringArrayVarP(&query, "query", "Q", nil, "query parameter key=value (repeatable)")
	cmd.Flags().StringArrayVarP(&headers, "header", "H", nil, "extra header 'Name: value' (repeatable)")
	cmd.Flags().BoolVar(&all, "all", false, "follow X-Next-Cursor and return every page (GET)")
	cmd.Flags().BoolVarP(&include, "include", "i", false, "print status and response headers to stderr")
	// -q is taken by --quiet globally; accept --query/-Q and a hidden -q-style alias.
	return cmd
}

func apiPath(raw string) string {
	path := strings.TrimSpace(raw)
	if strings.HasPrefix(path, "http://") || strings.HasPrefix(path, "https://") {
		if parsed, err := url.Parse(path); err == nil {
			path = parsed.RequestURI()
		}
	}
	if !strings.HasPrefix(path, "/") {
		path = "/" + path
	}
	if !strings.HasPrefix(path, "/api/") && path != "/healthz" && path != "/readyz" {
		path = "/api/v1" + path
	}
	return path
}

func apiBody(data string, pairs []string, stdin io.Reader) ([]byte, error) {
	var body map[string]any
	if data != "" {
		var raw []byte
		var err error
		switch {
		case data == "-":
			raw, err = io.ReadAll(io.LimitReader(stdin, 16<<20))
		case strings.HasPrefix(data, "@"):
			raw, err = os.ReadFile(strings.TrimPrefix(data, "@"))
		default:
			raw = []byte(data)
		}
		if err != nil {
			return nil, output.Usage("read body: %v", err)
		}
		if len(pairs) == 0 {
			if !json.Valid(raw) {
				return nil, output.Usage("--data must be valid JSON")
			}
			return raw, nil
		}
		if err := json.Unmarshal(raw, &body); err != nil {
			return nil, output.Usage("--data must be a JSON object when combined with -a: %v", err)
		}
	}
	if len(pairs) == 0 {
		return nil, nil
	}
	if body == nil {
		body = map[string]any{}
	}
	for _, pair := range pairs {
		key, value, raw, err := splitPair(pair)
		if err != nil {
			return nil, err
		}
		var typed any = value
		if raw {
			if err := json.Unmarshal([]byte(value), &typed); err != nil {
				return nil, output.Usage("-a %s:=… must be valid JSON: %v", key, err)
			}
		}
		if err := setPath(body, strings.Split(key, "."), typed); err != nil {
			return nil, output.Usage("-a %s: %v", key, err)
		}
	}
	return json.Marshal(body)
}

// paginate follows X-Next-Cursor until the last page (at most 200 pages).
func paginate(ctx context.Context, c *client.Client, req client.Request) ([]json.RawMessage, error) {
	items := []json.RawMessage{}
	query := url.Values{}
	for key, values := range req.Query {
		query[key] = append([]string(nil), values...)
	}
	for page := 0; page < 200; page++ {
		req.Query = query
		resp, err := c.Do(ctx, req)
		if err != nil {
			return nil, err
		}
		var batch []json.RawMessage
		if err := json.Unmarshal(resp.Body, &batch); err != nil {
			// Not a list: return the single document.
			return []json.RawMessage{json.RawMessage(resp.Body)}, nil
		}
		items = append(items, batch...)
		next := resp.Header.Get("X-Next-Cursor")
		if next == "" {
			return items, nil
		}
		query.Set("cursor", next)
	}
	return items, nil
}
