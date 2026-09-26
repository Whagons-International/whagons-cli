package cli

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
	"time"

	"github.com/spf13/cobra"

	"github.com/Whagons-International/whagons-cli/internal/buildinfo"
	"github.com/Whagons-International/whagons-cli/internal/config"
	"github.com/Whagons-International/whagons-cli/internal/output"
	"github.com/Whagons-International/whagons-cli/internal/update"
)

func (a *App) versionCmd() *cobra.Command {
	return &cobra.Command{
		Use:   "version",
		Short: "Print the CLI version",
		Args:  cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			info := map[string]any{
				"version":  buildinfo.Version,
				"commit":   buildinfo.ShortCommit(),
				"date":     buildinfo.Date,
				"platform": buildinfo.Platform(),
				"go":       runtime.Version(),
			}
			if !a.Printer.WantsJSON() {
				fmt.Fprintf(a.stdout, "whagons %s (%s", buildinfo.Version, buildinfo.Platform())
				if commit := buildinfo.ShortCommit(); commit != "" {
					fmt.Fprintf(a.stdout, ", %s", commit)
				}
				fmt.Fprintln(a.stdout, ")")
				return nil
			}
			return a.print(info)
		},
	}
}

func (a *App) updateCmd() *cobra.Command {
	var check bool
	cmd := &cobra.Command{
		Use:     "update",
		Aliases: []string{"upgrade", "self-update"},
		Short:   "Update the CLI to the latest release",
		Args:    cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			ctx := cmd.Context()
			latest, err := update.Latest(ctx)
			if err != nil {
				return &output.Error{Code: "update_check_failed", Message: "could not check for updates: " + err.Error(), Exit: output.ExitServer}
			}
			a.Config.LatestVersion, a.Config.UpdateCheckedAt = latest, time.Now().UTC()
			_ = a.Config.Save()
			current := buildinfo.Version
			result := map[string]any{"current": current, "latest": latest, "updateAvailable": update.Compare(current, latest) < 0}
			if check || update.Compare(current, latest) >= 0 && current != "dev" {
				if !check {
					a.Printer.Success("whagons %s is the latest version", current)
				}
				return a.print(result)
			}
			if update.NPMManaged() {
				a.Printer.Info("Installed with npm; running: npm install -g %s@%s", update.MainPackage, latest)
				npm := exec.CommandContext(ctx, "npm", "install", "-g", update.MainPackage+"@"+latest)
				npm.Stdout, npm.Stderr = a.stderr, a.stderr
				if err := npm.Run(); err != nil {
					return &output.Error{Code: "update_failed", Message: "npm install failed: " + err.Error(), Hint: "run `npm install -g whagons@latest` yourself", Exit: output.ExitGeneral}
				}
			} else {
				path, err := update.Install(ctx, latest)
				if err != nil {
					return &output.Error{Code: "update_failed", Message: err.Error(), Hint: "reinstall: curl -fsSL https://docs.staging.whagons.com/install.sh | sh", Exit: output.ExitGeneral}
				}
				result["path"] = path
			}
			result["updated"] = true
			a.Printer.Success("Updated whagons %s → %s", current, latest)
			return a.print(result)
		},
	}
	cmd.Flags().BoolVar(&check, "check", false, "only report whether an update exists")
	return cmd
}

// maybeNotifyUpdate refreshes the daily release and compatibility check in
// the background and queues a one-line notice for the end of the command.
func (a *App) maybeNotifyUpdate() {
	a.notice = make(chan string, 2)
	if buildinfo.Version == "dev" || os.Getenv("WHAGONS_NO_UPDATE_CHECK") != "" || os.Getenv("CI") != "" {
		return
	}
	cfg := a.Config
	fresh := time.Since(cfg.UpdateCheckedAt) < 24*time.Hour
	if fresh {
		a.queueUpdateNotice(cfg.LatestVersion)
		return
	}
	resolved, _ := cfg.Resolve(a.overrides())
	go func() {
		ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
		defer cancel()
		latest, err := update.Latest(ctx)
		if err != nil {
			return
		}
		minimum := ""
		apiURL := ""
		if resolved != nil {
			apiURL = resolved.APIURL
			if meta, err := a.newClient(resolved).Meta(ctx); err == nil && meta != nil {
				minimum = meta.CLI.Minimum
			}
		}
		// Re-read before writing: another process may have logged in meanwhile.
		if latestCfg, err := config.Load(); err == nil {
			latestCfg.LatestVersion, latestCfg.UpdateCheckedAt = latest, time.Now().UTC()
			if apiURL != "" {
				latestCfg.MinimumVersion, latestCfg.MinimumVersionAPI = minimum, apiURL
			}
			_ = latestCfg.Save()
		}
		a.queueUpdateNotice(latest)
	}()
}

func (a *App) queueUpdateNotice(latest string) {
	if latest == "" || update.Compare(buildinfo.Version, latest) >= 0 {
		return
	}
	command := "whagons update"
	if update.NPMManaged() {
		command = "npm install -g whagons@latest"
	}
	select {
	case a.notice <- fmt.Sprintf("A new whagons CLI is available: %s → %s. Run `%s`.", buildinfo.Version, latest, command):
	default:
	}
}

// flushNotice prints a queued notice without delaying the command.
func (a *App) flushNotice() {
	if a.notice == nil || a.Flags.Quiet {
		return
	}
	select {
	case message := <-a.notice:
		if a.Printer != nil && (isTTY(os.Stderr) || os.Getenv("WHAGONS_UPDATE_NOTICE") == "always") {
			fmt.Fprintln(a.stderr, message)
		}
	default:
	}
}

// enforceMinimum refuses to talk to a gateway that no longer supports this CLI.
func (a *App) enforceMinimum(resolved *config.Resolved) error {
	cfg := a.Config
	if buildinfo.Version == "dev" || cfg.MinimumVersion == "" || resolved == nil || cfg.MinimumVersionAPI != resolved.APIURL {
		return nil
	}
	if update.Compare(buildinfo.Version, cfg.MinimumVersion) < 0 {
		return &output.Error{
			Code:    "update_required",
			Message: fmt.Sprintf("%s needs whagons %s or newer (this is %s)", resolved.APIURL, cfg.MinimumVersion, buildinfo.Version),
			Hint:    "run `whagons update`",
			Exit:    output.ExitUpdateRequired,
		}
	}
	return nil
}

func isTTY(file *os.File) bool {
	info, err := file.Stat()
	return err == nil && info.Mode()&os.ModeCharDevice != 0
}

func (a *App) configCmd() *cobra.Command {
	cmd := &cobra.Command{
		Use:   "config",
		Short: "Show or change settings of the active profile",
	}
	keys := []string{"environment", "apiUrl", "appUrl", "docsUrl", "tenant", "projectId", "agent"}
	get := func(p *config.Profile, key string) string {
		switch key {
		case "environment":
			return p.Environment
		case "apiUrl":
			return p.APIURL
		case "appUrl":
			return p.AppURL
		case "docsUrl":
			return p.DocsURL
		case "tenant":
			return p.Tenant
		case "projectId":
			return p.ProjectID
		case "agent":
			return p.Agent
		}
		return ""
	}
	setValue := func(p *config.Profile, key, value string) error {
		switch key {
		case "environment":
			if _, ok := config.Environments[value]; !ok && value != "" {
				return output.Usage("unknown environment %q (known: %s)", value, strings.Join(config.EnvironmentNames(), ", "))
			}
			p.Environment = value
		case "apiUrl":
			p.APIURL = strings.TrimRight(value, "/")
		case "appUrl":
			p.AppURL = strings.TrimRight(value, "/")
		case "docsUrl":
			p.DocsURL = strings.TrimRight(value, "/")
		case "tenant":
			p.Tenant = value
		case "projectId":
			p.ProjectID = value
		case "agent":
			p.Agent = value
		default:
			return output.Usage("unknown key %q (known: %s)", key, strings.Join(keys, ", "))
		}
		return nil
	}
	cmd.AddCommand(&cobra.Command{
		Use:   "list",
		Short: "Show the effective settings",
		Args:  cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			resolved, err := a.resolve()
			if err != nil {
				return err
			}
			return a.print(map[string]any{
				"profile":     resolved.ProfileName,
				"environment": resolved.Environment.Name,
				"apiUrl":      resolved.APIURL,
				"appUrl":      resolved.AppURL,
				"docsUrl":     resolved.DocsURL,
				"tenant":      resolved.Tenant,
				"projectId":   resolved.ProjectID,
				"agent":       a.agent(resolved).Label(),
				"key":         config.RedactKey(resolved.APIKey),
				"configFile":  a.Config.FilePath(),
				"profiles":    a.Config.ProfileNames(),
			})
		},
	}, &cobra.Command{
		Use:   "get <key>",
		Short: "Print one setting of the active profile",
		Args:  cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			resolved, err := a.resolve()
			if err != nil {
				return err
			}
			profile := resolved.Profile
			if profile == nil {
				profile = &config.Profile{}
			}
			found := false
			for _, key := range keys {
				found = found || key == args[0]
			}
			if !found {
				return output.Usage("unknown key %q (known: %s)", args[0], strings.Join(keys, ", "))
			}
			_, err = fmt.Fprintln(a.stdout, get(profile, args[0]))
			return err
		},
	}, &cobra.Command{
		Use:   "set <key> <value>",
		Short: "Change a setting of the active profile (" + strings.Join(keys, ", ") + ")",
		Args:  cobra.ExactArgs(2),
		RunE: func(cmd *cobra.Command, args []string) error {
			resolved, err := a.resolve()
			if err != nil {
				return err
			}
			profile := resolved.Profile
			if profile == nil {
				profile = &config.Profile{}
			}
			if err := setValue(profile, args[0], args[1]); err != nil {
				return err
			}
			if err := a.saveProfile(resolved.ProfileName, profile); err != nil {
				return err
			}
			a.Printer.Success("Set %s for profile %s", args[0], resolved.ProfileName)
			return nil
		},
	}, &cobra.Command{
		Use:   "path",
		Short: "Print the config file path",
		Args:  cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			_, err := fmt.Fprintln(a.stdout, a.Config.FilePath())
			return err
		},
	}, &cobra.Command{
		Use:    "keys",
		Short:  "List settable keys",
		Hidden: true,
		Args:   cobra.NoArgs,
		RunE: func(cmd *cobra.Command, args []string) error {
			sorted := append([]string(nil), keys...)
			sort.Strings(sorted)
			return a.print(sorted)
		},
	})
	return cmd
}

// Pending browser logins survive between `auth login --no-wait` and `auth wait`.

func pendingPath() (string, error) {
	dir, err := config.Dir()
	if err != nil {
		return "", err
	}
	return filepath.Join(dir, "pending-login.json"), nil
}

func savePending(p pendingLogin) error {
	path, err := pendingPath()
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return err
	}
	data, err := json.MarshalIndent(p, "", "  ")
	if err != nil {
		return err
	}
	return os.WriteFile(path, data, 0o600)
}

func loadPending() (*pendingLogin, error) {
	path, err := pendingPath()
	if err != nil {
		return nil, err
	}
	data, err := os.ReadFile(path)
	if errors.Is(err, os.ErrNotExist) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	var p pendingLogin
	if err := json.Unmarshal(data, &p); err != nil {
		_ = os.Remove(path)
		return nil, nil
	}
	if time.Now().After(p.ExpiresAt) {
		_ = os.Remove(path)
		return nil, &output.Error{Code: "expired_token", Message: "the pending login expired", Hint: "run `whagons auth login` again", Exit: output.ExitAuth}
	}
	return &p, nil
}

func clearPending() {
	if path, err := pendingPath(); err == nil {
		_ = os.Remove(path)
	}
}
