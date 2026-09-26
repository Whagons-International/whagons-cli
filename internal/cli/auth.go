package cli

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"os/exec"
	"runtime"
	"strings"
	"time"

	"github.com/spf13/cobra"

	"github.com/Whagons-International/whagons-cli/internal/buildinfo"
	"github.com/Whagons-International/whagons-cli/internal/client"
	"github.com/Whagons-International/whagons-cli/internal/config"
	"github.com/Whagons-International/whagons-cli/internal/output"
)

func (a *App) authCmd() *cobra.Command {
	cmd := &cobra.Command{
		Use:   "auth",
		Short: "Log in, check who you are, switch or remove logins",
	}
	cmd.AddCommand(a.authLoginCmd(), a.authWaitCmd(), a.authStatusCmd(), a.authLogoutCmd(), a.authTokenCmd(), a.authSwitchCmd(), a.authListCmd())
	return cmd
}

// pendingLogin is a device login waiting for browser approval, saved so an
// agent can print the link, hand it to a person, and resume with `auth wait`.
type pendingLogin struct {
	Profile     string    `json:"profile"`
	Environment string    `json:"environment"`
	APIURL      string    `json:"apiUrl"`
	DeviceCode  string    `json:"deviceCode"`
	UserCode    string    `json:"userCode"`
	URL         string    `json:"verificationUriComplete"`
	Interval    int       `json:"interval"`
	ExpiresAt   time.Time `json:"expiresAt"`
	Agent       string    `json:"agent"`
}

func (a *App) authLoginCmd() *cobra.Command {
	var withToken, noWait, noBrowser bool
	cmd := &cobra.Command{
		Use:   "login",
		Short: "Log in through the browser, or with an API key",
		Long: `Log in to Whagons.

Browser login (default): the CLI shows a code and opens Whagons in your
browser. Sign in, pick the tenant, check that the code matches, and approve.
Whagons then creates an API key for this CLI. The key acts as you, with your
permissions, and every action is recorded as "<agent> on behalf of <you>".

Agents without a browser: run with --no-wait, give the printed link to the
person, then run ` + "`whagons auth wait`" + `.

API key: create a key in Whagons (Settings → Integrations → API keys) and pipe
it in, so it stays out of shell history:

  printf '%s' "$KEY" | whagons auth login --with-token --tenant <tenant>`,
		Example: `  whagons auth login
  whagons auth login --env staging --profile work
  whagons auth login --no-wait --json && whagons auth wait
  printf '%s' "$WHAGONS_KEY" | whagons auth login --with-token --tenant whagons`,
		Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			if withToken {
				return a.loginWithToken(cmd.Context())
			}
			return a.loginWithBrowser(cmd.Context(), noWait, noBrowser)
		},
	}
	cmd.Flags().BoolVar(&withToken, "with-token", false, "read an API key from stdin")
	cmd.Flags().BoolVar(&noWait, "no-wait", false, "print the approval link and exit; finish with `whagons auth wait`")
	cmd.Flags().BoolVar(&noBrowser, "no-browser", false, "do not open a browser; print the link and wait")
	return cmd
}

func (a *App) loginWithToken(ctx context.Context) error {
	resolved, err := a.resolve()
	if err != nil {
		return err
	}
	key := strings.TrimSpace(a.Flags.APIKey)
	if key == "" {
		if output.Interactive() {
			fmt.Fprint(a.stderr, "Paste the API key and press Enter: ")
		}
		line, readErr := bufio.NewReader(a.stdin).ReadString('\n')
		if readErr != nil && !errors.Is(readErr, io.EOF) {
			return readErr
		}
		key = strings.TrimSpace(line)
	}
	if key == "" {
		return output.Usage("no API key on stdin")
	}
	if !strings.HasPrefix(key, "whg_") {
		return output.Usage("that does not look like a Whagons API key (expected whg_live_…)")
	}
	if resolved.Tenant == "" {
		return &output.Error{Code: "no_tenant", Message: "API keys belong to one tenant; pass --tenant <tenant>", Hint: "the tenant is the first part of your Whagons address, e.g. whagons for whagons.app.whagons.com", Exit: output.ExitUsage}
	}
	c := a.newClient(resolved)
	c.APIKey = key
	identity, err := c.Identity(ctx)
	if err != nil {
		return err
	}
	profile := a.profileFor(resolved)
	profile.APIKey = key
	profile.Tenant = firstNonEmpty(identity.TenantID, resolved.Tenant)
	profile.KeyID, profile.KeyName, profile.Scopes = identity.KeyID, identity.KeyName, identity.Scopes
	profile.User = config.User{ID: identity.UserID, Email: identity.Email, Name: identity.Name}
	profile.Agent = ""
	profile.LoggedInAt = time.Now().UTC()
	if err := a.saveProfile(resolved.ProfileName, profile); err != nil {
		return err
	}
	a.Printer.Success("Logged in to %s as %s (%s)", profile.Tenant, displayUser(profile.User), config.RedactKey(key))
	return a.print(loginSummary(resolved.ProfileName, profile))
}

func (a *App) loginWithBrowser(ctx context.Context, noWait, noBrowser bool) error {
	resolved, err := a.resolve()
	if err != nil {
		return err
	}
	c := a.newClient(resolved)
	meta, err := c.Meta(ctx)
	if err != nil {
		return err
	}
	if meta == nil || !meta.HasFeature("device-login") {
		return &output.Error{
			Code:    "browser_login_unavailable",
			Message: fmt.Sprintf("%s does not support browser login", resolved.APIURL),
			Hint:    "create an API key in Whagons (Settings → Integrations → API keys) and run `whagons auth login --with-token --tenant <tenant>`",
			Exit:    output.ExitUsage,
		}
	}
	agent := c.Agent
	hostname, _ := os.Hostname()
	start, err := c.StartLogin(ctx, client.LoginRequest{
		Client:        "whagons-cli",
		ClientVersion: buildinfo.Version,
		Agent:         agent.Label(),
		AgentID:       agent.ID,
		Hostname:      hostname,
		OS:            runtime.GOOS + "/" + runtime.GOARCH,
		Tenant:        resolved.Tenant,
	})
	if err != nil {
		return err
	}
	pending := pendingLogin{
		Profile:     resolved.ProfileName,
		Environment: resolved.Environment.Name,
		APIURL:      resolved.APIURL,
		DeviceCode:  start.DeviceCode,
		UserCode:    start.UserCode,
		URL:         firstNonEmpty(start.VerificationURIComplete, start.VerificationURI),
		Interval:    start.Interval,
		ExpiresAt:   time.Now().Add(time.Duration(start.ExpiresIn) * time.Second).UTC(),
		Agent:       agent.Label(),
	}
	if err := savePending(pending); err != nil {
		return err
	}
	opened := false
	if !noWait && !noBrowser && canOpenBrowser() {
		opened = openBrowser(pending.URL) == nil
	}
	fmt.Fprintf(a.stderr, "\nApprove this login in your browser:\n\n  %s\n\n  Code: %s   (expires in %d min)\n\n", pending.URL, pending.UserCode, start.ExpiresIn/60)
	if noWait || (!opened && !noBrowser && !output.Interactive()) {
		// Nobody is watching a browser here: hand the link to the caller
		// instead of blocking an agent that only sees output after exit.
		fmt.Fprintln(a.stderr, "After approving, run: whagons auth wait")
		return a.print(map[string]any{
			"status":                  "pending",
			"verificationUriComplete": pending.URL,
			"userCode":                pending.UserCode,
			"expiresAt":               pending.ExpiresAt.Format(time.RFC3339),
			"next":                    "whagons auth wait",
		})
	}
	if opened {
		fmt.Fprintln(a.stderr, "Opened your browser. Waiting for approval… (Ctrl+C to cancel)")
	} else {
		fmt.Fprintln(a.stderr, "Waiting for approval… (Ctrl+C to cancel)")
	}
	return a.finishLogin(ctx, pending)
}

func (a *App) authWaitCmd() *cobra.Command {
	var timeout time.Duration
	cmd := &cobra.Command{
		Use:   "wait",
		Short: "Finish a browser login started with --no-wait",
		Args:  cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			pending, err := loadPending()
			if err != nil {
				return err
			}
			if pending == nil {
				return &output.Error{Code: "no_pending_login", Message: "no browser login is waiting", Hint: "run `whagons auth login --no-wait` first", Exit: output.ExitUsage}
			}
			ctx := cmd.Context()
			if timeout > 0 {
				var cancel context.CancelFunc
				ctx, cancel = context.WithTimeout(ctx, timeout)
				defer cancel()
			}
			fmt.Fprintf(a.stderr, "Waiting for approval of code %s at %s …\n", pending.UserCode, pending.URL)
			err = a.finishLogin(ctx, *pending)
			if errors.Is(err, context.DeadlineExceeded) {
				return &output.Error{Code: "still_pending", Message: "the login is still waiting for approval", Hint: "approve it in the browser, then run `whagons auth wait` again", Exit: output.ExitAuth}
			}
			return err
		},
	}
	cmd.Flags().DurationVar(&timeout, "timeout", 0, "give up after this long (the code itself expires after 10 minutes)")
	return cmd
}

func (a *App) finishLogin(ctx context.Context, pending pendingLogin) error {
	resolved, err := a.Config.Resolve(config.Overrides{Profile: pending.Profile, Environment: pending.Environment, APIURL: pending.APIURL})
	if err != nil {
		return output.Usage("%s", err.Error())
	}
	c := a.newClient(resolved)
	interval := pending.Interval
	expiresIn := int(time.Until(pending.ExpiresAt).Seconds())
	if expiresIn <= 0 {
		clearPending()
		return &output.Error{Code: "expired_token", Message: "the login code expired", Hint: "run `whagons auth login` again", Exit: output.ExitAuth}
	}
	result, err := c.WaitForLogin(ctx, &client.LoginStart{DeviceCode: pending.DeviceCode, UserCode: pending.UserCode, Interval: interval, ExpiresIn: expiresIn})
	if err != nil {
		var e *output.Error
		if errors.As(err, &e) && (e.Code == "expired_token" || e.Code == "access_denied") {
			clearPending()
		}
		return err
	}
	clearPending()
	profile := a.profileFor(resolved)
	profile.APIKey = result.APIKey
	profile.Tenant = result.TenantID
	profile.TenantDomain = result.TenantDomain
	if result.ProjectID != "" {
		profile.ProjectID = result.ProjectID
	}
	profile.KeyID, profile.KeyName, profile.Scopes = result.KeyID, result.KeyName, result.Scopes
	profile.User = config.User{ID: result.User.ID, Email: result.User.Email, Name: result.User.Name}
	profile.Agent = pending.Agent
	if result.AppURL != "" {
		profile.AppURL = result.AppURL
	}
	profile.LoggedInAt = time.Now().UTC()
	if s, ok := result.ExpiresAt.(string); ok {
		profile.ExpiresAt = s
	}
	if err := a.saveProfile(pending.Profile, profile); err != nil {
		return err
	}
	a.Printer.Success("Logged in to %s as %s", firstNonEmpty(profile.TenantDomain, profile.Tenant), displayUser(profile.User))
	return a.print(loginSummary(pending.Profile, profile))
}

func (a *App) profileFor(resolved *config.Resolved) *config.Profile {
	profile := &config.Profile{}
	if resolved.Profile != nil {
		copy := *resolved.Profile
		profile = &copy
	}
	profile.Environment = resolved.Environment.Name
	// Only persist URLs that differ from the environment's defaults, so a
	// future change of the defaults reaches existing installs.
	profile.APIURL = customURL(resolved.APIURL, resolved.Environment.APIURL)
	profile.AppURL = customURL(resolved.AppURL, resolved.Environment.AppURL)
	profile.ProjectID = resolved.ProjectID
	return profile
}

func customURL(value, def string) string {
	if strings.TrimRight(value, "/") == strings.TrimRight(def, "/") {
		return ""
	}
	return value
}

func (a *App) saveProfile(name string, profile *config.Profile) error {
	if a.Config.Profiles == nil {
		a.Config.Profiles = map[string]*config.Profile{}
	}
	a.Config.Profiles[name] = profile
	a.Config.CurrentProfile = name
	return a.Config.Save()
}

func loginSummary(name string, profile *config.Profile) map[string]any {
	return map[string]any{
		"profile":     name,
		"environment": profile.Environment,
		"tenant":      profile.Tenant,
		"tenantName":  profile.TenantDomain,
		"user":        profile.User,
		"key":         config.RedactKey(profile.APIKey),
		"keyName":     profile.KeyName,
		"scopes":      profile.Scopes,
	}
}

func displayUser(user config.User) string {
	switch {
	case user.Name != "" && user.Email != "":
		return fmt.Sprintf("%s <%s>", user.Name, user.Email)
	case user.Email != "":
		return user.Email
	case user.Name != "":
		return user.Name
	}
	return firstNonEmpty(user.ID, "unknown user")
}

func (a *App) authStatusCmd() *cobra.Command {
	var offline bool
	cmd := &cobra.Command{
		Use:     "status",
		Aliases: []string{"whoami"},
		Short:   "Show the active login and verify it with the server",
		Args:    cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			return a.status(cmd.Context(), offline)
		},
	}
	cmd.Flags().BoolVar(&offline, "offline", false, "do not contact the server")
	return cmd
}

func (a *App) whoamiCmd() *cobra.Command {
	return &cobra.Command{
		Use:   "whoami",
		Short: "Show who the CLI acts as (user, tenant, agent)",
		Args:  cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			return a.status(cmd.Context(), false)
		},
	}
}

func (a *App) status(ctx context.Context, offline bool) error {
	resolved, err := a.resolve()
	if err != nil {
		return err
	}
	agent := a.agent(resolved)
	result := map[string]any{
		"profile":     resolved.ProfileName,
		"environment": resolved.Environment.Name,
		"apiUrl":      resolved.APIURL,
		"appUrl":      resolved.TenantAppURL(),
		"tenant":      resolved.Tenant,
		"agent":       agent.Label(),
		"agentSource": agent.Source,
		"key":         config.RedactKey(resolved.APIKey),
		"keySource":   resolved.APIKeySource,
		"loggedIn":    resolved.APIKey != "",
		"cliVersion":  buildinfo.Version,
		"configFile":  a.Config.FilePath(),
	}
	if resolved.Profile != nil {
		result["user"] = resolved.Profile.User
		result["keyName"] = resolved.Profile.KeyName
		if resolved.Profile.TenantDomain != "" && resolved.Tenant == resolved.Profile.Tenant {
			result["tenantName"] = resolved.Profile.TenantDomain
		}
	}
	if resolved.APIKey == "" {
		result["hint"] = "run `whagons auth login`"
		if err := a.print(result); err != nil {
			return err
		}
		return &output.Error{Code: "not_logged_in", Message: "not logged in", Hint: "run `whagons auth login` (agents: `whagons auth login --no-wait`)", Exit: output.ExitAuth}
	}
	if !offline {
		c := a.newClient(resolved)
		identity, err := c.Identity(ctx)
		if err != nil {
			e := output.AsError(err)
			result["verified"] = false
			result["error"] = e
			if err := a.print(result); err != nil {
				return err
			}
			return e
		}
		result["verified"] = true
		result["user"] = config.User{ID: identity.UserID, Email: identity.Email, Name: identity.Name}
		result["scopes"] = identity.Scopes
		if identity.KeyName != "" {
			result["keyName"] = identity.KeyName
		}
		if identity.ExpiresAt != nil {
			result["keyExpiresAt"] = identity.ExpiresAt
		}
		if len(identity.Permissions) > 0 {
			result["permissions"] = identity.Permissions
		}
		result["actsAs"] = fmt.Sprintf("%s on behalf of %s", agent.Label(), displayUser(config.User{Email: identity.Email, Name: identity.Name}))
	}
	return a.print(result)
}

func (a *App) authLogoutCmd() *cobra.Command {
	var keep bool
	cmd := &cobra.Command{
		Use:   "logout",
		Short: "Revoke this CLI's API key and forget it",
		Args:  cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			resolved, err := a.resolve()
			if err != nil {
				return err
			}
			if resolved.Profile == nil || resolved.Profile.APIKey == "" {
				a.Printer.Info("Not logged in (profile %s).", resolved.ProfileName)
				return nil
			}
			revoked := false
			if !keep {
				c := a.newClient(resolved)
				c.APIKey = resolved.Profile.APIKey
				c.Tenant = resolved.Profile.Tenant
				_, err := c.Do(cmd.Context(), client.Request{Method: http.MethodDelete, Path: "/api/v1/me/key"})
				if err == nil {
					revoked = true
				} else {
					var e *output.Error
					if errors.As(err, &e) && (e.Status == http.StatusUnauthorized) {
						revoked = true // already invalid
					} else {
						a.Printer.Info("Could not revoke the key on the server (%v). Revoke it in Whagons under Settings → Integrations → API keys.", err)
					}
				}
			}
			delete(a.Config.Profiles, resolved.ProfileName)
			if a.Config.CurrentProfile == resolved.ProfileName {
				a.Config.CurrentProfile = ""
				for _, name := range a.Config.ProfileNames() {
					a.Config.CurrentProfile = name
					break
				}
			}
			if err := a.Config.Save(); err != nil {
				return err
			}
			a.Printer.Success("Logged out of %s", resolved.ProfileName)
			return a.print(map[string]any{"profile": resolved.ProfileName, "revoked": revoked})
		},
	}
	cmd.Flags().BoolVar(&keep, "keep-key", false, "forget the key locally without revoking it")
	return cmd
}

func (a *App) authTokenCmd() *cobra.Command {
	return &cobra.Command{
		Use:   "token",
		Short: "Print the active API key (for scripts; treat it like a password)",
		Args:  cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			resolved, err := a.resolve()
			if err != nil {
				return err
			}
			if resolved.APIKey == "" {
				return &output.Error{Code: "not_logged_in", Message: "not logged in", Hint: "run `whagons auth login`", Exit: output.ExitAuth}
			}
			_, err = fmt.Fprintln(a.stdout, resolved.APIKey)
			return err
		},
	}
}

func (a *App) authSwitchCmd() *cobra.Command {
	return &cobra.Command{
		Use:   "switch <profile>",
		Short: "Make a saved login the default",
		Args:  cobra.ExactArgs(1),
		ValidArgsFunction: func(cmd *cobra.Command, args []string, toComplete string) ([]string, cobra.ShellCompDirective) {
			cfg, err := config.Load()
			if err != nil {
				return nil, cobra.ShellCompDirectiveNoFileComp
			}
			return cfg.ProfileNames(), cobra.ShellCompDirectiveNoFileComp
		},
		RunE: func(cmd *cobra.Command, args []string) error {
			if _, ok := a.Config.Profiles[args[0]]; !ok {
				return &output.Error{Code: "unknown_profile", Message: fmt.Sprintf("no saved login named %q", args[0]), Hint: "see `whagons auth list`", Exit: output.ExitUsage}
			}
			a.Config.CurrentProfile = args[0]
			if err := a.Config.Save(); err != nil {
				return err
			}
			a.Printer.Success("Now using %s", args[0])
			return a.print(map[string]any{"profile": args[0]})
		},
	}
}

func (a *App) authListCmd() *cobra.Command {
	return &cobra.Command{
		Use:     "list",
		Aliases: []string{"profiles", "ls"},
		Short:   "List saved logins",
		Args:    cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			rows := []map[string]any{}
			for _, name := range a.Config.ProfileNames() {
				profile := a.Config.Profiles[name]
				rows = append(rows, map[string]any{
					"profile":     name,
					"current":     name == a.Config.CurrentProfile,
					"environment": firstNonEmpty(profile.Environment, config.DefaultEnvironment),
					"tenant":      firstNonEmpty(profile.TenantDomain, profile.Tenant),
					"user":        displayUser(profile.User),
					"key":         config.RedactKey(profile.APIKey),
				})
			}
			return a.print(rows,
				output.Column{Header: "profile", Path: "profile"},
				output.Column{Header: "current", Path: "current"},
				output.Column{Header: "environment", Path: "environment"},
				output.Column{Header: "tenant", Path: "tenant"},
				output.Column{Header: "user", Path: "user"},
				output.Column{Header: "key", Path: "key"},
			)
		},
	}
}

// canOpenBrowser avoids launching a browser where nobody can see it.
func canOpenBrowser() bool {
	if os.Getenv("SSH_CONNECTION") != "" || os.Getenv("SSH_TTY") != "" {
		return false
	}
	if os.Getenv("WHAGONS_NO_BROWSER") != "" {
		return false
	}
	switch runtime.GOOS {
	case "darwin", "windows":
		return true
	default:
		return os.Getenv("DISPLAY") != "" || os.Getenv("WAYLAND_DISPLAY") != ""
	}
}

func openBrowser(url string) error {
	var cmd *exec.Cmd
	switch runtime.GOOS {
	case "darwin":
		cmd = exec.Command("open", url)
	case "windows":
		cmd = exec.Command("rundll32", "url.dll,FileProtocolHandler", url)
	default:
		cmd = exec.Command("xdg-open", url)
	}
	cmd.Stdout, cmd.Stderr = nil, nil
	if err := cmd.Start(); err != nil {
		return err
	}
	go func() { _ = cmd.Wait() }()
	return nil
}
