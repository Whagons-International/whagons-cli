// Package buildinfo carries the version stamped into release binaries.
package buildinfo

import (
	"fmt"
	"runtime"
	"runtime/debug"
	"strings"
)

// Set with -ldflags "-X github.com/Whagons-International/whagons-cli/internal/buildinfo.Version=…".
var (
	Version = "dev"
	Commit  = ""
	Date    = ""
)

func init() {
	if Version != "dev" {
		return
	}
	// `go install …@vX.Y.Z` builds carry the module version but no ldflags.
	if info, ok := debug.ReadBuildInfo(); ok {
		// Local builds carry a VCS pseudo-version (0.0.0-<date>-<commit>);
		// only real tags count as releases.
		if v := strings.TrimPrefix(info.Main.Version, "v"); v != "" && v != "(devel)" && !strings.HasPrefix(v, "0.0.0-") {
			Version = v
		}
		for _, setting := range info.Settings {
			if setting.Key == "vcs.revision" && Commit == "" {
				Commit = setting.Value
			}
		}
	}
}

// ShortCommit returns the first 12 characters of the commit, if known.
func ShortCommit() string {
	if len(Commit) > 12 {
		return Commit[:12]
	}
	return Commit
}

// UserAgent identifies the CLI to the gateway, e.g. "whagons-cli/0.1.0 (linux; amd64)".
func UserAgent() string {
	return fmt.Sprintf("whagons-cli/%s (%s; %s)", Version, runtime.GOOS, runtime.GOARCH)
}

// Platform is the npm-style platform key of this binary, e.g. "linux-x64".
func Platform() string {
	arch := runtime.GOARCH
	switch arch {
	case "amd64":
		arch = "x64"
	case "386":
		arch = "ia32"
	}
	osName := runtime.GOOS
	if osName == "windows" {
		osName = "win32"
	}
	return osName + "-" + arch
}
