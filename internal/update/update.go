// Package update finds new CLI releases on the npm registry and replaces
// standalone binaries in place. npm is the single public release channel:
// the npm package, the curl installer and the PowerShell installer all
// download the same per-platform package.
package update

import (
	"archive/tar"
	"bytes"
	"compress/gzip"
	"context"
	"crypto/sha512"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"time"

	"github.com/Whagons-International/whagons-cli/internal/buildinfo"
)

// Registry is the npm registry base URL (overridable for tests and mirrors).
var Registry = "https://registry.npmjs.org"

// MainPackage is the npm package users install.
const MainPackage = "whagons"

// PlatformPackage is the npm package holding this platform's binary. npm's
// spam filter refuses "whagons-cli-win32-*", so Windows uses "windows".
func PlatformPackage() string {
	return "whagons-cli-" + strings.Replace(buildinfo.Platform(), "win32-", "windows-", 1)
}

// Latest returns the newest published version.
func Latest(ctx context.Context) (string, error) {
	var meta struct {
		Version string `json:"version"`
	}
	if err := getJSON(ctx, Registry+"/"+MainPackage+"/latest", &meta); err != nil {
		return "", err
	}
	if meta.Version == "" {
		return "", errors.New("the registry returned no version")
	}
	return meta.Version, nil
}

// Compare compares two semantic versions: -1, 0 or 1. A prerelease sorts
// before its release; unparsable versions compare as equal.
func Compare(a, b string) int {
	pa, preA, okA := parse(a)
	pb, preB, okB := parse(b)
	if !okA || !okB {
		return 0
	}
	for i := 0; i < 3; i++ {
		if pa[i] != pb[i] {
			if pa[i] < pb[i] {
				return -1
			}
			return 1
		}
	}
	switch {
	case preA == preB:
		return 0
	case preA == "":
		return 1
	case preB == "":
		return -1
	case preA < preB:
		return -1
	}
	return 1
}

func parse(v string) ([3]int, string, bool) {
	var out [3]int
	v = strings.TrimPrefix(strings.TrimSpace(v), "v")
	v, _, _ = strings.Cut(v, "+")
	core, pre, _ := strings.Cut(v, "-")
	parts := strings.Split(core, ".")
	if len(parts) != 3 {
		return out, "", false
	}
	for i, part := range parts {
		n, err := strconv.Atoi(part)
		if err != nil {
			return out, "", false
		}
		out[i] = n
	}
	return out, pre, true
}

// NPMManaged reports whether the running binary was installed by npm.
func NPMManaged() bool {
	exe, err := os.Executable()
	if err != nil {
		return false
	}
	if resolved, err := filepath.EvalSymlinks(exe); err == nil {
		exe = resolved
	}
	return strings.Contains(filepath.ToSlash(exe), "/node_modules/")
}

// Install downloads version for this platform, verifies the npm integrity
// hash, and replaces the running executable.
func Install(ctx context.Context, version string) (string, error) {
	pkg := PlatformPackage()
	var meta struct {
		Dist struct {
			Tarball   string `json:"tarball"`
			Integrity string `json:"integrity"`
		} `json:"dist"`
	}
	if err := getJSON(ctx, Registry+"/"+pkg+"/"+version, &meta); err != nil {
		return "", fmt.Errorf("find %s@%s: %w", pkg, version, err)
	}
	if meta.Dist.Tarball == "" || !strings.HasPrefix(meta.Dist.Integrity, "sha512-") {
		return "", fmt.Errorf("%s@%s has no sha512 integrity; refusing to install", pkg, version)
	}
	want, err := base64.StdEncoding.DecodeString(strings.TrimPrefix(meta.Dist.Integrity, "sha512-"))
	if err != nil {
		return "", fmt.Errorf("bad integrity value: %w", err)
	}
	tarball, err := getBytes(ctx, meta.Dist.Tarball, 200<<20)
	if err != nil {
		return "", err
	}
	got := sha512.Sum512(tarball)
	if string(got[:]) != string(want) {
		return "", errors.New("downloaded package failed its integrity check")
	}
	binary, err := extract(tarball)
	if err != nil {
		return "", err
	}
	exe, err := os.Executable()
	if err != nil {
		return "", err
	}
	if resolved, err := filepath.EvalSymlinks(exe); err == nil {
		exe = resolved
	}
	if err := replace(exe, binary); err != nil {
		return "", err
	}
	return exe, nil
}

func extract(tarball []byte) ([]byte, error) {
	gz, err := gzip.NewReader(bytes.NewReader(tarball))
	if err != nil {
		return nil, err
	}
	defer gz.Close()
	name := "package/bin/whagons"
	if runtime.GOOS == "windows" {
		name += ".exe"
	}
	reader := tar.NewReader(gz)
	for {
		header, err := reader.Next()
		if errors.Is(err, io.EOF) {
			return nil, fmt.Errorf("%s not found in the package", name)
		}
		if err != nil {
			return nil, err
		}
		if header.Name == name {
			return io.ReadAll(io.LimitReader(reader, 200<<20))
		}
	}
}

// replace swaps the executable atomically. Windows cannot overwrite a
// running .exe, so the old one is renamed aside first.
func replace(exe string, binary []byte) error {
	dir := filepath.Dir(exe)
	temp, err := os.CreateTemp(dir, ".whagons-update-*")
	if err != nil {
		return fmt.Errorf("cannot write to %s (%w); reinstall with the installer or sudo", dir, err)
	}
	tempPath := temp.Name()
	defer os.Remove(tempPath)
	if _, err := temp.Write(binary); err != nil {
		temp.Close()
		return err
	}
	if err := temp.Close(); err != nil {
		return err
	}
	if err := os.Chmod(tempPath, 0o755); err != nil {
		return err
	}
	if runtime.GOOS == "windows" {
		old := exe + ".old"
		_ = os.Remove(old)
		if err := os.Rename(exe, old); err != nil {
			return err
		}
	}
	return os.Rename(tempPath, exe)
}

func getJSON(ctx context.Context, url string, out any) error {
	data, err := getBytes(ctx, url, 4<<20)
	if err != nil {
		return err
	}
	return json.Unmarshal(data, out)
}

func getBytes(ctx context.Context, url string, limit int64) ([]byte, error) {
	ctx, cancel := context.WithTimeout(ctx, 120*time.Second)
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, url, nil)
	if err != nil {
		return nil, err
	}
	req.Header.Set("User-Agent", buildinfo.UserAgent())
	req.Header.Set("Accept", "application/json, application/octet-stream")
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("GET %s: HTTP %d", url, resp.StatusCode)
	}
	return io.ReadAll(io.LimitReader(resp.Body, limit))
}
