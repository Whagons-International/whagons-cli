// Package config stores CLI profiles in a private JSON file and resolves the
// effective settings from flags, environment variables and the active profile.
package config

import (
	"encoding/json"
	"errors"
	"fmt"
	"net/url"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"
)

// CurrentVersion is the config file schema version. Older files are migrated
// on load; newer files are read best-effort and never rewritten by an older CLI.
const CurrentVersion = 1

// DefaultEnvironment is where a fresh install points. The CLI targets the
// Gonvex v2 staging stack until the production cutover.
const DefaultEnvironment = "staging"

// Environment is a named set of service URLs.
type Environment struct {
	Name    string `json:"name"`
	APIURL  string `json:"apiUrl"`
	AppURL  string `json:"appUrl"`
	DocsURL string `json:"docsUrl"`
	// DeviceLogin reports whether the environment's gateway serves the
	// browser login flow. Production still runs the legacy Go /api/v1, which
	// accepts API keys but has no device endpoints.
	DeviceLogin bool `json:"deviceLogin"`
}

// Environments are the built-in targets. Custom URLs are set per profile.
var Environments = map[string]Environment{
	"staging": {
		Name:        "staging",
		APIURL:      "https://api.staging.whagons.com",
		AppURL:      "https://staging.whagons.com",
		DocsURL:     "https://docs.staging.whagons.com",
		DeviceLogin: true,
	},
	"production": {
		Name:        "production",
		APIURL:      "https://gonvex.whagons.com",
		AppURL:      "https://app.whagons.com",
		DocsURL:     "https://docs.whagons.com",
		DeviceLogin: false,
	},
}

// EnvironmentNames lists the built-in environment names, sorted.
func EnvironmentNames() []string {
	names := make([]string, 0, len(Environments))
	for name := range Environments {
		names = append(names, name)
	}
	sort.Strings(names)
	return names
}

// User is the Whagons member an API key acts as.
type User struct {
	ID    string `json:"id,omitempty"`
	Email string `json:"email,omitempty"`
	Name  string `json:"name,omitempty"`
}

// Profile is one saved login.
type Profile struct {
	Environment string `json:"environment,omitempty"`
	APIURL      string `json:"apiUrl,omitempty"`
	AppURL      string `json:"appUrl,omitempty"`
	DocsURL     string `json:"docsUrl,omitempty"`
	Tenant      string `json:"tenant,omitempty"`
	// TenantDomain is the organization's readable host label (display only).
	TenantDomain string    `json:"tenantDomain,omitempty"`
	ProjectID    string    `json:"projectId,omitempty"`
	APIKey       string    `json:"apiKey,omitempty"`
	KeyID        string    `json:"keyId,omitempty"`
	KeyName      string    `json:"keyName,omitempty"`
	Scopes       []string  `json:"scopes,omitempty"`
	User         User      `json:"user,omitempty"`
	Agent        string    `json:"agent,omitempty"`
	LoggedInAt   time.Time `json:"loggedInAt,omitempty"`
	ExpiresAt    string    `json:"expiresAt,omitempty"`
}

// File is the on-disk config.
type File struct {
	Version        int                 `json:"version"`
	CurrentProfile string              `json:"currentProfile,omitempty"`
	Profiles       map[string]*Profile `json:"profiles,omitempty"`
	// UpdateCheckedAt and LatestVersion cache the daily release check.
	UpdateCheckedAt time.Time `json:"updateCheckedAt,omitempty"`
	LatestVersion   string    `json:"latestVersion,omitempty"`
	// MinimumVersion is the oldest CLI the gateway at MinimumVersionAPI
	// still supports (from GET /api/v1/meta).
	MinimumVersion    string `json:"minimumVersion,omitempty"`
	MinimumVersionAPI string `json:"minimumVersionApi,omitempty"`

	path string
}

// Dir returns the config directory: $WHAGONS_CONFIG_DIR, else the OS user
// config dir plus "whagons" (~/.config/whagons on Linux).
func Dir() (string, error) {
	if dir := strings.TrimSpace(os.Getenv("WHAGONS_CONFIG_DIR")); dir != "" {
		return dir, nil
	}
	base, err := os.UserConfigDir()
	if err != nil {
		home, homeErr := os.UserHomeDir()
		if homeErr != nil {
			return "", fmt.Errorf("locate config directory: %w", err)
		}
		base = filepath.Join(home, ".config")
	}
	return filepath.Join(base, "whagons"), nil
}

// Path returns the config file path.
func Path() (string, error) {
	dir, err := Dir()
	if err != nil {
		return "", err
	}
	return filepath.Join(dir, "config.json"), nil
}

// Load reads the config file. A missing file yields an empty config.
func Load() (*File, error) {
	path, err := Path()
	if err != nil {
		return nil, err
	}
	file := &File{Version: CurrentVersion, Profiles: map[string]*Profile{}, path: path}
	data, err := os.ReadFile(path)
	if errors.Is(err, os.ErrNotExist) {
		return file, nil
	}
	if err != nil {
		return nil, fmt.Errorf("read %s: %w", path, err)
	}
	if err := json.Unmarshal(data, file); err != nil {
		return nil, fmt.Errorf("parse %s: %w (fix or delete the file)", path, err)
	}
	file.path = path
	if file.Profiles == nil {
		file.Profiles = map[string]*Profile{}
	}
	if file.Version == 0 {
		file.Version = CurrentVersion
	}
	return file, nil
}

// Save writes the config atomically with mode 0600 in a 0700 directory.
func (f *File) Save() error {
	if f.Version > CurrentVersion {
		return fmt.Errorf("config %s was written by a newer whagons CLI (schema %d); update the CLI instead of overwriting it", f.path, f.Version)
	}
	if f.path == "" {
		path, err := Path()
		if err != nil {
			return err
		}
		f.path = path
	}
	f.Version = CurrentVersion
	dir := filepath.Dir(f.path)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return fmt.Errorf("create %s: %w", dir, err)
	}
	data, err := json.MarshalIndent(f, "", "  ")
	if err != nil {
		return err
	}
	temp, err := os.CreateTemp(dir, ".config-*.json")
	if err != nil {
		return err
	}
	tempPath := temp.Name()
	defer os.Remove(tempPath)
	if err := temp.Chmod(0o600); err != nil {
		temp.Close()
		return err
	}
	if _, err := temp.Write(append(data, '\n')); err != nil {
		temp.Close()
		return err
	}
	if err := temp.Close(); err != nil {
		return err
	}
	return os.Rename(tempPath, f.path)
}

// FilePath returns where the config lives.
func (f *File) FilePath() string { return f.path }

// ProfileNames lists saved profiles, sorted.
func (f *File) ProfileNames() []string {
	names := make([]string, 0, len(f.Profiles))
	for name := range f.Profiles {
		names = append(names, name)
	}
	sort.Strings(names)
	return names
}

// Overrides are values supplied by flags; empty strings mean "not set".
type Overrides struct {
	Profile     string
	Environment string
	APIURL      string
	AppURL      string
	Tenant      string
	ProjectID   string
	APIKey      string
	Agent       string
}

// Resolved is the effective configuration for one command.
type Resolved struct {
	ProfileName  string
	Profile      *Profile // nil when the profile does not exist yet
	Environment  Environment
	APIURL       string
	AppURL       string
	DocsURL      string
	Tenant       string
	ProjectID    string
	APIKey       string
	APIKeySource string // "flag", "env", "profile" or ""
	Agent        string
}

// Resolve merges flags, then environment variables, then the profile, then
// the environment defaults.
func (f *File) Resolve(o Overrides) (*Resolved, error) {
	name := firstNonEmpty(o.Profile, os.Getenv("WHAGONS_PROFILE"), f.CurrentProfile, "default")
	profile := f.Profiles[name]
	if o.Profile != "" && profile == nil && len(f.Profiles) > 0 && os.Getenv("WHAGONS_PROFILE") == "" {
		// An explicit unknown profile is allowed (login creates it), but it
		// must not silently pick up another profile's key.
		profile = nil
	}
	var p Profile
	if profile != nil {
		p = *profile
	}
	envName := firstNonEmpty(o.Environment, os.Getenv("WHAGONS_ENV"), p.Environment, DefaultEnvironment)
	env, ok := Environments[envName]
	if !ok {
		return nil, fmt.Errorf("unknown environment %q (known: %s)", envName, strings.Join(EnvironmentNames(), ", "))
	}
	// A flag/env environment switch must not reuse the profile's URLs.
	profileURLs := o.Environment == "" && os.Getenv("WHAGONS_ENV") == "" || envName == p.Environment
	pick := func(flag, envVar, profileValue, def string) string {
		if !profileURLs {
			profileValue = ""
		}
		return strings.TrimRight(firstNonEmpty(flag, os.Getenv(envVar), profileValue, def), "/")
	}
	resolved := &Resolved{
		ProfileName: name,
		Profile:     profile,
		Environment: env,
		APIURL:      pick(o.APIURL, "WHAGONS_API_URL", p.APIURL, env.APIURL),
		AppURL:      pick(o.AppURL, "WHAGONS_APP_URL", p.AppURL, env.AppURL),
		DocsURL:     pick("", "WHAGONS_DOCS_URL", p.DocsURL, env.DocsURL),
		Tenant:      firstNonEmpty(o.Tenant, os.Getenv("WHAGONS_TENANT"), p.Tenant),
		ProjectID:   firstNonEmpty(o.ProjectID, os.Getenv("WHAGONS_PROJECT_ID"), p.ProjectID),
		Agent:       firstNonEmpty(o.Agent, os.Getenv("WHAGONS_AGENT"), p.Agent),
	}
	switch {
	case o.APIKey != "":
		resolved.APIKey, resolved.APIKeySource = strings.TrimSpace(o.APIKey), "flag"
	case strings.TrimSpace(os.Getenv("WHAGONS_API_KEY")) != "":
		resolved.APIKey, resolved.APIKeySource = strings.TrimSpace(os.Getenv("WHAGONS_API_KEY")), "env"
	case p.APIKey != "":
		resolved.APIKey, resolved.APIKeySource = p.APIKey, "profile"
	}
	return resolved, nil
}

// TenantAppURL is the web app URL of the tenant this command acts on,
// <domain>.<app host>. Browser logins store the tenant's own URL and readable
// domain; API-key logins store the environment's app URL and often only the
// tenant id, which is not a host name, so the app URL is returned unchanged.
func (r *Resolved) TenantAppURL() string {
	base := strings.TrimRight(r.AppURL, "/")
	parsed, err := url.Parse(base)
	if err != nil || parsed.Host == "" {
		return base
	}
	host := parsed.Host
	domain := ""
	if r.Profile != nil && r.Profile.TenantDomain != "" {
		// Back to the environment host before choosing the tenant.
		host = strings.TrimPrefix(host, r.Profile.TenantDomain+".")
		if r.Tenant == r.Profile.Tenant || r.Tenant == r.Profile.TenantDomain {
			domain = r.Profile.TenantDomain
		}
	}
	if domain == "" && isHostLabel(r.Tenant) {
		domain = strings.ToLower(r.Tenant)
	}
	if domain != "" && !strings.HasPrefix(host, domain+".") {
		host = domain + "." + host
	}
	parsed.Host = host
	return strings.TrimRight(parsed.String(), "/")
}

// isHostLabel reports whether s can be a DNS label (tenant ids like
// "tenant_07ea…" cannot).
func isHostLabel(s string) bool {
	if s == "" || len(s) > 63 || s[0] == '-' || s[len(s)-1] == '-' {
		return false
	}
	for _, c := range s {
		if !(c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '-') {
			return false
		}
	}
	return true
}

func firstNonEmpty(values ...string) string {
	for _, value := range values {
		if trimmed := strings.TrimSpace(value); trimmed != "" {
			return trimmed
		}
	}
	return ""
}

// RedactKey keeps a key's prefix and last four characters.
func RedactKey(key string) string {
	key = strings.TrimSpace(key)
	if key == "" {
		return ""
	}
	prefix := ""
	if i := strings.LastIndex(key, "_"); i > 0 && i < 16 {
		prefix = key[:i+1]
	}
	if len(key) <= len(prefix)+8 {
		return prefix + "…"
	}
	return prefix + "…" + key[len(key)-4:]
}
