package update

import (
	"archive/tar"
	"bytes"
	"compress/gzip"
	"context"
	"net/http"
	"net/http/httptest"
	"runtime"
	"testing"
)

func TestCompare(t *testing.T) {
	cases := []struct {
		a, b string
		want int
	}{
		{"0.1.0", "0.1.0", 0},
		{"0.1.0", "0.1.1", -1},
		{"1.0.0", "0.9.9", 1},
		{"v1.2.3", "1.2.3", 0},
		{"1.0.0-rc.1", "1.0.0", -1},
		{"1.0.0", "1.0.0-rc.1", 1},
		{"0.10.0", "0.9.0", 1},
		{"dev", "1.0.0", 0},
	}
	for _, tc := range cases {
		if got := Compare(tc.a, tc.b); got != tc.want {
			t.Errorf("Compare(%s, %s) = %d, want %d", tc.a, tc.b, got, tc.want)
		}
	}
}

func TestLatest(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/whagons/latest" {
			http.NotFound(w, r)
			return
		}
		w.Write([]byte(`{"name":"whagons","version":"0.4.2","_npmVersion":"11.0.0"}`))
	}))
	defer server.Close()
	old := Registry
	Registry = server.URL
	defer func() { Registry = old }()
	version, err := Latest(context.Background())
	if err != nil || version != "0.4.2" {
		t.Fatalf("Latest = %q, %v", version, err)
	}
}

func TestExtract(t *testing.T) {
	name := "package/bin/whagons"
	if runtime.GOOS == "windows" {
		name += ".exe"
	}
	var buf bytes.Buffer
	gz := gzip.NewWriter(&buf)
	tw := tar.NewWriter(gz)
	for _, file := range []struct{ name, body string }{{"package/package.json", "{}"}, {name, "BINARY"}} {
		tw.WriteHeader(&tar.Header{Name: file.name, Mode: 0o755, Size: int64(len(file.body))})
		tw.Write([]byte(file.body))
	}
	tw.Close()
	gz.Close()
	got, err := extract(buf.Bytes())
	if err != nil || string(got) != "BINARY" {
		t.Fatalf("extract = %q, %v", got, err)
	}
}
