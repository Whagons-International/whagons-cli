package config

import (
	"os"
	"path/filepath"
	"runtime"
	"testing"
)

func isolate(t *testing.T) string {
	t.Helper()
	dir := t.TempDir()
	t.Setenv("WHAGONS_CONFIG_DIR", dir)
	for _, name := range []string{"WHAGONS_PROFILE", "WHAGONS_ENV", "WHAGONS_API_URL", "WHAGONS_APP_URL", "WHAGONS_DOCS_URL", "WHAGONS_TENANT", "WHAGONS_PROJECT_ID", "WHAGONS_API_KEY", "WHAGONS_AGENT"} {
		t.Setenv(name, "")
	}
	return dir
}

func TestResolveDefaultsToStaging(t *testing.T) {
	isolate(t)
	f, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	r, err := f.Resolve(Overrides{})
	if err != nil {
		t.Fatal(err)
	}
	if r.Environment.Name != "staging" || r.APIURL != "https://api.staging.whagons.com" || r.ProfileName != "default" {
		t.Fatalf("unexpected defaults: %+v", r)
	}
	if r.APIKey != "" || r.APIKeySource != "" {
		t.Fatalf("no key expected, got %q from %q", r.APIKey, r.APIKeySource)
	}
}

func TestResolvePrecedence(t *testing.T) {
	isolate(t)
	f := &File{Profiles: map[string]*Profile{
		"default": {Tenant: "profile-tenant", APIKey: "whg_live_profile", APIURL: "https://profile.example", Agent: "Saved"},
	}}
	r, _ := f.Resolve(Overrides{})
	if r.Tenant != "profile-tenant" || r.APIKey != "whg_live_profile" || r.APIKeySource != "profile" || r.APIURL != "https://profile.example" {
		t.Fatalf("profile values not used: %+v", r)
	}
	t.Setenv("WHAGONS_TENANT", "env-tenant")
	t.Setenv("WHAGONS_API_KEY", "whg_live_env")
	r, _ = f.Resolve(Overrides{})
	if r.Tenant != "env-tenant" || r.APIKey != "whg_live_env" || r.APIKeySource != "env" {
		t.Fatalf("env should beat profile: %+v", r)
	}
	r, _ = f.Resolve(Overrides{Tenant: "flag-tenant", APIKey: "whg_live_flag", APIURL: "https://flag.example/"})
	if r.Tenant != "flag-tenant" || r.APIKey != "whg_live_flag" || r.APIKeySource != "flag" || r.APIURL != "https://flag.example" {
		t.Fatalf("flags should win and trailing slash trimmed: %+v", r)
	}
}

func TestEnvironmentSwitchIgnoresProfileURLs(t *testing.T) {
	isolate(t)
	f := &File{Profiles: map[string]*Profile{"default": {Environment: "staging", APIURL: "https://custom-staging.example"}}}
	r, err := f.Resolve(Overrides{Environment: "production"})
	if err != nil {
		t.Fatal(err)
	}
	if r.APIURL != Environments["production"].APIURL {
		t.Fatalf("switching environment must not reuse the staging profile URL, got %s", r.APIURL)
	}
	if _, err := f.Resolve(Overrides{Environment: "moon"}); err == nil {
		t.Fatal("unknown environment should fail")
	}
}

func TestSaveLoadRoundTripIsPrivate(t *testing.T) {
	dir := isolate(t)
	f, _ := Load()
	f.CurrentProfile = "work"
	f.Profiles["work"] = &Profile{Tenant: "whagons", APIKey: "whg_live_secret"}
	if err := f.Save(); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(dir, "config.json")
	info, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if runtime.GOOS != "windows" && info.Mode().Perm() != 0o600 {
		t.Fatalf("config must be 0600, got %v", info.Mode().Perm())
	}
	again, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	if again.CurrentProfile != "work" || again.Profiles["work"].APIKey != "whg_live_secret" {
		t.Fatalf("round trip lost data: %+v", again)
	}
}

func TestNewerConfigIsNotOverwritten(t *testing.T) {
	isolate(t)
	f := &File{Version: CurrentVersion + 1}
	if err := f.Save(); err == nil {
		t.Fatal("an older CLI must refuse to rewrite a newer config")
	}
}

func TestRedactKey(t *testing.T) {
	cases := map[string]string{
		"": "",
		"whg_live_0123456789abcdef0123456789abcd": "whg_live_…abcd",
		"short": "…",
	}
	for in, want := range cases {
		if got := RedactKey(in); got != want {
			t.Errorf("RedactKey(%q) = %q, want %q", in, got, want)
		}
	}
}
