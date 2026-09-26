package output

import (
	"bytes"
	"encoding/json"
	"errors"
	"strings"
	"testing"
)

func printer(format Format, tty bool) (*Printer, *bytes.Buffer, *bytes.Buffer) {
	var out, errBuf bytes.Buffer
	p := &Printer{Out: &out, Err: &errBuf, Format: format}
	p.SetTTY(tty, false)
	return p, &out, &errBuf
}

func TestAutoFormat(t *testing.T) {
	p, out, _ := printer(FormatAuto, false)
	if err := p.Result([]map[string]any{{"id": 1, "name": "A"}}, nil); err != nil {
		t.Fatal(err)
	}
	if strings.TrimSpace(out.String()) != `[{"id":1,"name":"A"}]` {
		t.Fatalf("piped output must be compact JSON, got %q", out.String())
	}
	p, out, _ = printer(FormatAuto, true)
	_ = p.Result([]map[string]any{{"id": 1, "name": "A"}}, nil)
	if !strings.Contains(out.String(), "ID") || !strings.Contains(out.String(), "NAME") {
		t.Fatalf("terminal output must be a table, got %q", out.String())
	}
}

func TestTableColumnsAndTruncation(t *testing.T) {
	p, out, _ := printer(FormatTable, false)
	rows := []any{map[string]any{"id": 7, "status": map[string]any{"name": "Open"}, "text": strings.Repeat("x", 30)}}
	err := p.Result(rows, []Column{{Header: "id", Path: "id"}, {Header: "status", Path: "status.name"}, {Header: "text", Path: "text", Max: 10}})
	if err != nil {
		t.Fatal(err)
	}
	got := out.String()
	if !strings.Contains(got, "Open") || !strings.Contains(got, "xxxxxxxxx…") {
		t.Fatalf("unexpected table: %q", got)
	}
}

func TestJQ(t *testing.T) {
	p, out, _ := printer(FormatAuto, true)
	p.JQ = `.[] | select(.id > 1) | .name`
	_ = p.Result(json.RawMessage(`[{"id":1,"name":"a"},{"id":2,"name":"b"}]`), nil)
	if out.String() != "b\n" {
		t.Fatalf("jq strings print raw, got %q", out.String())
	}
	p, _, _ = printer(FormatAuto, false)
	p.JQ = `.[`
	err := p.Result([]int{1}, nil)
	var e *Error
	if !errors.As(err, &e) || e.Exit != ExitUsage {
		t.Fatalf("bad jq should be a usage error, got %v", err)
	}
}

func TestReportErrorJSON(t *testing.T) {
	p, _, errBuf := printer(FormatJSON, false)
	code := p.ReportError(&Error{Code: "not_found", Message: "task 1 not found", Status: 404, Exit: ExitNotFound})
	if code != ExitNotFound {
		t.Fatalf("exit %d", code)
	}
	var decoded map[string]map[string]any
	if err := json.Unmarshal(errBuf.Bytes(), &decoded); err != nil {
		t.Fatalf("error must be JSON: %q", errBuf.String())
	}
	if decoded["error"]["code"] != "not_found" || decoded["error"]["exitCode"].(float64) != ExitNotFound {
		t.Fatalf("unexpected error body: %v", decoded)
	}
	p, _, errBuf = printer(FormatTable, false)
	p.NoColor = true
	p.ReportError(errors.New("boom"))
	if !strings.HasPrefix(errBuf.String(), "error: boom") {
		t.Fatalf("human error: %q", errBuf.String())
	}
}

func TestInfoSilentInJSONMode(t *testing.T) {
	p, _, errBuf := printer(FormatJSON, false)
	p.Info("hello")
	if errBuf.Len() != 0 {
		t.Fatal("info must stay silent in JSON mode")
	}
	p, _, errBuf = printer(FormatTable, true)
	p.Info("hello")
	if errBuf.String() != "hello\n" {
		t.Fatalf("info on a terminal: %q", errBuf.String())
	}
}
