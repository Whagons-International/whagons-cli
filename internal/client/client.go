// Package client talks to the Whagons External API (/api/v1). It is the
// reusable core of the CLI: commands, and later an MCP server, sit on top.
package client

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"net"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/Whagons-International/whagons-cli/internal/agentenv"
	"github.com/Whagons-International/whagons-cli/internal/buildinfo"
	"github.com/Whagons-International/whagons-cli/internal/output"
)

// Header names shared with the gateway. Changing them breaks deployed CLIs.
const (
	HeaderTenant      = "X-Gonvex-Tenant-Id"
	HeaderProject     = "X-Gonvex-Project-Id"
	HeaderAgent       = "X-Whagons-Agent"
	HeaderClient      = "X-Whagons-Client"
	HeaderIdempotency = "Idempotency-Key"
	HeaderRequestID   = "X-Request-Id"
	HeaderAPIVersion  = "X-Whagons-Api-Version"
	HeaderCLIMinimum  = "X-Whagons-Cli-Minimum"
	HeaderCLILatest   = "X-Whagons-Cli-Latest"
	HeaderDeprecation = "Deprecation"
	HeaderSunset      = "Sunset"
	defaultTimeout    = 60 * time.Second
	maxResponseBytes  = 64 << 20
	maxAttempts       = 3
)

// Client is safe for concurrent use.
type Client struct {
	BaseURL   string
	APIKey    string
	Tenant    string
	ProjectID string
	Agent     agentenv.Agent
	HTTP      *http.Client
	// Debug receives one line per request (method, URL, status, timing).
	// Keys are never written.
	Debug io.Writer
	// OnNotice receives server notices such as deprecations, once each.
	OnNotice func(string)

	noticeMu sync.Mutex
	noticed  map[string]bool
}

// New builds a client with sane defaults.
func New(baseURL, apiKey, tenant string) *Client {
	return &Client{
		BaseURL: strings.TrimRight(baseURL, "/"),
		APIKey:  strings.TrimSpace(apiKey),
		Tenant:  strings.TrimSpace(tenant),
		HTTP:    &http.Client{Timeout: defaultTimeout},
	}
}

// Request describes one API call.
type Request struct {
	Method string
	Path   string
	Query  url.Values
	Body   any
	// RawBody is sent as-is instead of encoding Body.
	RawBody []byte
	// NoAuth skips the key and tenant headers (public endpoints).
	NoAuth bool
	// Headers are extra request headers.
	Headers http.Header
}

// Response is a completed call.
type Response struct {
	Status    int
	Header    http.Header
	Body      []byte
	RequestID string
}

// JSON decodes the body into out.
func (r *Response) JSON(out any) error {
	if out == nil || len(bytes.TrimSpace(r.Body)) == 0 {
		return nil
	}
	if raw, ok := out.(*json.RawMessage); ok {
		*raw = append((*raw)[:0], r.Body...)
		return nil
	}
	if err := json.Unmarshal(r.Body, out); err != nil {
		return fmt.Errorf("decode response: %w", err)
	}
	return nil
}

// Do performs the request, retrying safe failures, and returns an
// *output.Error for any non-2xx status.
func (c *Client) Do(ctx context.Context, req Request) (*Response, error) {
	if c.BaseURL == "" {
		return nil, &output.Error{Code: "no_api_url", Message: "no API URL configured", Hint: "run `whagons auth login` or pass --api-url", Exit: output.ExitUsage}
	}
	if !req.NoAuth {
		if c.APIKey == "" {
			return nil, &output.Error{Code: "not_logged_in", Message: "not logged in", Hint: "run `whagons auth login`, or set WHAGONS_API_KEY and WHAGONS_TENANT", Exit: output.ExitAuth}
		}
		if c.Tenant == "" {
			return nil, &output.Error{Code: "no_tenant", Message: "no tenant selected", Hint: "pass --tenant <tenant> or run `whagons auth login`", Exit: output.ExitUsage}
		}
	}
	method := strings.ToUpper(firstNonEmpty(req.Method, http.MethodGet))
	target, err := c.url(req.Path, req.Query)
	if err != nil {
		return nil, err
	}
	var body []byte
	switch {
	case req.RawBody != nil:
		body = req.RawBody
	case req.Body != nil:
		if body, err = json.Marshal(req.Body); err != nil {
			return nil, fmt.Errorf("encode request: %w", err)
		}
	}
	// One key per logical call so a retried write is applied at most once by
	// servers that honour Idempotency-Key.
	idempotencyKey := ""
	if method != http.MethodGet && method != http.MethodHead {
		idempotencyKey = randomKey()
	}
	var lastErr error
	for attempt := 1; attempt <= maxAttempts; attempt++ {
		resp, retryAfter, err := c.attempt(ctx, method, target, body, req, idempotencyKey)
		if err == nil {
			return resp, nil
		}
		lastErr = err
		if !c.retryable(method, resp, err) || attempt == maxAttempts {
			break
		}
		wait := retryAfter
		if wait <= 0 {
			wait = time.Duration(math.Pow(2, float64(attempt-1))) * 400 * time.Millisecond
		}
		if wait > 20*time.Second {
			break
		}
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-time.After(wait):
		}
	}
	return nil, lastErr
}

func (c *Client) attempt(ctx context.Context, method, target string, body []byte, req Request, idempotencyKey string) (*Response, time.Duration, error) {
	var reader io.Reader
	if body != nil {
		reader = bytes.NewReader(body)
	}
	httpReq, err := http.NewRequestWithContext(ctx, method, target, reader)
	if err != nil {
		return nil, 0, err
	}
	httpReq.Header.Set("Accept", "application/json")
	httpReq.Header.Set("User-Agent", buildinfo.UserAgent())
	httpReq.Header.Set(HeaderClient, "whagons-cli/"+buildinfo.Version)
	if body != nil {
		httpReq.Header.Set("Content-Type", "application/json")
	}
	if idempotencyKey != "" {
		httpReq.Header.Set(HeaderIdempotency, idempotencyKey)
	}
	if label := c.Agent.Label(); label != "" {
		httpReq.Header.Set(HeaderAgent, sanitizeHeader(label))
	}
	if !req.NoAuth {
		httpReq.Header.Set("Authorization", "Bearer "+c.APIKey)
		httpReq.Header.Set(HeaderTenant, c.Tenant)
	}
	if c.ProjectID != "" {
		httpReq.Header.Set(HeaderProject, c.ProjectID)
	}
	for key, values := range req.Headers {
		for _, value := range values {
			httpReq.Header.Add(key, value)
		}
	}
	started := time.Now()
	httpResp, err := c.HTTP.Do(httpReq)
	if err != nil {
		c.debugf("%s %s -> error after %s: %v", method, redactURL(target), time.Since(started).Round(time.Millisecond), err)
		return nil, 0, networkError(err)
	}
	defer httpResp.Body.Close()
	data, err := io.ReadAll(io.LimitReader(httpResp.Body, maxResponseBytes))
	if err != nil {
		return nil, 0, networkError(err)
	}
	resp := &Response{Status: httpResp.StatusCode, Header: httpResp.Header, Body: data, RequestID: httpResp.Header.Get(HeaderRequestID)}
	c.debugf("%s %s -> %d in %s (request id %s)", method, redactURL(target), resp.Status, time.Since(started).Round(time.Millisecond), firstNonEmpty(resp.RequestID, "-"))
	c.noticeHeaders(resp.Header)
	if resp.Status >= 200 && resp.Status < 300 {
		return resp, 0, nil
	}
	return resp, retryAfter(httpResp.Header), decodeError(resp)
}

func (c *Client) retryable(method string, resp *Response, err error) bool {
	if resp == nil {
		// Network failure: only reads are safe to repeat blindly; writes
		// carry an Idempotency-Key, which the gateway deduplicates.
		var e *output.Error
		return errors.As(err, &e) && e.Code == "network_error"
	}
	switch resp.Status {
	case http.StatusTooManyRequests:
		return true
	case http.StatusBadGateway, http.StatusServiceUnavailable, http.StatusGatewayTimeout:
		return method == http.MethodGet || method == http.MethodHead
	}
	return false
}

func (c *Client) url(path string, query url.Values) (string, error) {
	base, err := url.Parse(c.BaseURL)
	if err != nil || base.Scheme == "" || base.Host == "" {
		return "", &output.Error{Code: "invalid_api_url", Message: fmt.Sprintf("invalid API URL %q", c.BaseURL), Exit: output.ExitUsage}
	}
	rel, err := url.Parse(path)
	if err != nil {
		return "", err
	}
	resolved := base.ResolveReference(&url.URL{Path: strings.TrimRight(base.Path, "/") + "/" + strings.TrimLeft(rel.Path, "/")})
	values := rel.Query()
	for key, list := range query {
		for _, value := range list {
			values.Add(key, value)
		}
	}
	resolved.RawQuery = values.Encode()
	return resolved.String(), nil
}

func (c *Client) debugf(format string, args ...any) {
	if c.Debug != nil {
		fmt.Fprintf(c.Debug, "debug: "+format+"\n", args...)
	}
}

func (c *Client) noticeHeaders(header http.Header) {
	if c.OnNotice == nil {
		return
	}
	notices := []string{}
	if header.Get(HeaderDeprecation) != "" {
		message := "this API endpoint is deprecated"
		if sunset := header.Get(HeaderSunset); sunset != "" {
			message += " and will be removed after " + sunset
		}
		notices = append(notices, message+"; update the whagons CLI (`whagons update`)")
	}
	c.noticeMu.Lock()
	defer c.noticeMu.Unlock()
	if c.noticed == nil {
		c.noticed = map[string]bool{}
	}
	for _, notice := range notices {
		if !c.noticed[notice] {
			c.noticed[notice] = true
			c.OnNotice(notice)
		}
	}
}

// apiErrorBody accepts the gateway's error shapes:
// {"error":{"code","message"}}, {"error":"...","code":"..."} and {"message":"..."}.
type apiErrorBody struct {
	Error     json.RawMessage `json:"error"`
	Code      string          `json:"code"`
	Message   string          `json:"message"`
	Details   any             `json:"details"`
	RequestID string          `json:"requestId"`
}

func decodeError(resp *Response) error {
	e := &output.Error{Status: resp.Status, RequestID: resp.RequestID, Exit: exitForStatus(resp.Status)}
	var body apiErrorBody
	if json.Unmarshal(resp.Body, &body) == nil {
		e.Code, e.Message, e.Details = body.Code, body.Message, body.Details
		if e.RequestID == "" {
			e.RequestID = body.RequestID
		}
		if len(body.Error) > 0 {
			var nested struct {
				Code    string `json:"code"`
				Message string `json:"message"`
				Details any    `json:"details"`
			}
			var text string
			if json.Unmarshal(body.Error, &nested) == nil && (nested.Code != "" || nested.Message != "") {
				e.Code = firstNonEmpty(nested.Code, e.Code)
				e.Message = firstNonEmpty(nested.Message, e.Message)
				if nested.Details != nil {
					e.Details = nested.Details
				}
			} else if json.Unmarshal(body.Error, &text) == nil {
				e.Message = firstNonEmpty(text, e.Message)
			}
		}
	}
	if e.Code == "" {
		e.Code = strings.ToLower(strings.ReplaceAll(http.StatusText(resp.Status), " ", "_"))
	}
	if e.Message == "" {
		snippet := strings.TrimSpace(string(resp.Body))
		if len(snippet) > 200 || strings.HasPrefix(snippet, "<") {
			snippet = ""
		}
		e.Message = firstNonEmpty(snippet, fmt.Sprintf("HTTP %d %s", resp.Status, http.StatusText(resp.Status)))
	}
	switch resp.Status {
	case http.StatusUnauthorized:
		e.Hint = "the API key is missing, expired, revoked, or belongs to another tenant; run `whagons auth login`"
	case http.StatusForbidden:
		e.Hint = "the key's user or permission set does not allow this"
	case http.StatusTooManyRequests:
		e.Hint = "rate limited; wait and retry"
	case http.StatusUpgradeRequired:
		e.Hint = "run `whagons update`"
	}
	return e
}

func exitForStatus(status int) int {
	switch {
	case status == http.StatusUnauthorized:
		return output.ExitAuth
	case status == http.StatusForbidden:
		return output.ExitForbidden
	case status == http.StatusNotFound:
		return output.ExitNotFound
	case status == http.StatusTooManyRequests:
		return output.ExitRateLimited
	case status == http.StatusUpgradeRequired:
		return output.ExitUpdateRequired
	case status == http.StatusBadRequest || status == http.StatusConflict || status == http.StatusUnprocessableEntity || status == http.StatusRequestEntityTooLarge:
		return output.ExitInvalid
	case status >= 500:
		return output.ExitServer
	}
	return output.ExitGeneral
}

func networkError(err error) error {
	message := err.Error()
	var netErr net.Error
	if errors.As(err, &netErr) && netErr.Timeout() {
		message = "request timed out"
	}
	if errors.Is(err, context.Canceled) {
		return &output.Error{Code: "canceled", Message: "canceled", Exit: output.ExitGeneral}
	}
	return &output.Error{Code: "network_error", Message: message, Hint: "check your connection and the API URL (`whagons auth status`)", Exit: output.ExitServer}
}

func retryAfter(header http.Header) time.Duration {
	value := strings.TrimSpace(header.Get("Retry-After"))
	if value == "" {
		return 0
	}
	if seconds, err := strconv.Atoi(value); err == nil {
		return time.Duration(seconds) * time.Second
	}
	if at, err := http.ParseTime(value); err == nil {
		return time.Until(at)
	}
	return 0
}

func redactURL(raw string) string {
	parsed, err := url.Parse(raw)
	if err != nil {
		return raw
	}
	query := parsed.Query()
	for key := range query {
		lower := strings.ToLower(key)
		if strings.Contains(lower, "key") || strings.Contains(lower, "token") || strings.Contains(lower, "secret") || strings.Contains(lower, "code") {
			query.Set(key, "REDACTED")
		}
	}
	parsed.RawQuery = query.Encode()
	return parsed.String()
}

func sanitizeHeader(value string) string {
	var b strings.Builder
	for _, r := range value {
		if r >= 0x20 && r < 0x7f {
			b.WriteRune(r)
		}
	}
	out := strings.TrimSpace(b.String())
	if len(out) > 120 {
		out = out[:120]
	}
	return out
}

func randomKey() string {
	var buf [16]byte
	if _, err := rand.Read(buf[:]); err != nil {
		return strconv.FormatInt(time.Now().UnixNano(), 36)
	}
	return hex.EncodeToString(buf[:])
}

func firstNonEmpty(values ...string) string {
	for _, value := range values {
		if strings.TrimSpace(value) != "" {
			return value
		}
	}
	return ""
}
