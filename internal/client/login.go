package client

import (
	"context"
	"errors"
	"net/http"
	"time"

	"github.com/Whagons-International/whagons-cli/internal/output"
)

// LoginRequest starts a browser (device) login. The approval page shows
// these fields so the user can recognise the request.
type LoginRequest struct {
	Client        string `json:"client"`
	ClientVersion string `json:"clientVersion"`
	Agent         string `json:"agent"`
	AgentID       string `json:"agentId"`
	Hostname      string `json:"hostname"`
	OS            string `json:"os"`
	// Tenant is an optional hint; the user picks the tenant in the browser.
	Tenant string `json:"tenant,omitempty"`
}

// LoginStart is the server's answer: show UserCode, open VerificationURIComplete.
type LoginStart struct {
	DeviceCode              string `json:"deviceCode"`
	UserCode                string `json:"userCode"`
	VerificationURI         string `json:"verificationUri"`
	VerificationURIComplete string `json:"verificationUriComplete"`
	ExpiresIn               int    `json:"expiresIn"`
	Interval                int    `json:"interval"`
}

// LoginResult is delivered once the user approves.
type LoginResult struct {
	APIKey   string `json:"apiKey"`
	TenantID string `json:"tenantId"`
	// TenantDomain is the organization's host label, e.g. "whagons".
	TenantDomain string   `json:"tenantDomain,omitempty"`
	ProjectID    string   `json:"projectId,omitempty"`
	KeyID        string   `json:"keyId,omitempty"`
	KeyName      string   `json:"keyName,omitempty"`
	Scopes       []string `json:"scopes,omitempty"`
	ExpiresAt    any      `json:"expiresAt,omitempty"`
	User         struct {
		ID    string `json:"id,omitempty"`
		Email string `json:"email,omitempty"`
		Name  string `json:"name,omitempty"`
	} `json:"user"`
	AppURL string `json:"appUrl,omitempty"`
}

// StartLogin opens a device login on the gateway.
func (c *Client) StartLogin(ctx context.Context, req LoginRequest) (*LoginStart, error) {
	resp, err := c.Do(ctx, Request{Method: http.MethodPost, Path: "/api/v1/cli/login", Body: req, NoAuth: true})
	if err != nil {
		var e *output.Error
		if errors.As(err, &e) && (e.Status == http.StatusNotFound || e.Status == http.StatusMethodNotAllowed) {
			e.Message = "this server does not support browser login"
			e.Hint = "create an API key in Whagons (Settings → Integrations → API keys) and run `whagons auth login --with-token`"
			e.Exit = output.ExitUsage
		}
		return nil, err
	}
	var start LoginStart
	if err := resp.JSON(&start); err != nil {
		return nil, err
	}
	if start.DeviceCode == "" || start.UserCode == "" {
		return nil, &output.Error{Code: "invalid_login", Message: "the server returned an incomplete login", Exit: output.ExitServer}
	}
	if start.Interval <= 0 {
		start.Interval = 2
	}
	if start.ExpiresIn <= 0 {
		start.ExpiresIn = 600
	}
	return &start, nil
}

// WaitForLogin polls until the user approves, denies, or the code expires.
func (c *Client) WaitForLogin(ctx context.Context, start *LoginStart) (*LoginResult, error) {
	interval := time.Duration(start.Interval) * time.Second
	deadline := time.Now().Add(time.Duration(start.ExpiresIn) * time.Second)
	for {
		if time.Now().After(deadline) {
			return nil, &output.Error{Code: "expired_token", Message: "the login code expired before it was approved", Hint: "run `whagons auth login` again", Exit: output.ExitAuth}
		}
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-time.After(interval):
		}
		resp, err := c.Do(ctx, Request{Method: http.MethodPost, Path: "/api/v1/cli/login/token", Body: map[string]string{"deviceCode": start.DeviceCode}, NoAuth: true})
		if err == nil {
			var result LoginResult
			if err := resp.JSON(&result); err != nil {
				return nil, err
			}
			if result.APIKey == "" || result.TenantID == "" {
				return nil, &output.Error{Code: "invalid_login", Message: "the server approved the login but sent no key", Exit: output.ExitServer}
			}
			return &result, nil
		}
		var e *output.Error
		if !errors.As(err, &e) {
			return nil, err
		}
		switch e.Code {
		case "authorization_pending":
			continue
		case "slow_down":
			interval += 2 * time.Second
			continue
		case "access_denied":
			return nil, &output.Error{Code: "access_denied", Message: "the login was denied in the browser", Exit: output.ExitAuth}
		case "expired_token":
			return nil, &output.Error{Code: "expired_token", Message: "the login code expired", Hint: "run `whagons auth login` again", Exit: output.ExitAuth}
		}
		if e.Code == "network_error" || e.Status >= 500 {
			// Transient: keep polling until the deadline.
			continue
		}
		return nil, err
	}
}
