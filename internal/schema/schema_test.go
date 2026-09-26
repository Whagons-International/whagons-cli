package schema

import (
	"encoding/json"
	"reflect"
	"testing"
)

// A real catalog shape (Gonvex portable schema).
const sample = `{"kind":"object","fields":{
  "taskId":{"kind":"id","entity":"tasks"},
  "note":{"kind":"string","maxLength":5000},
  "count":{"kind":"optional","value":{"kind":"number","integer":true}},
  "ratio":{"kind":"optional","value":{"kind":"number"}},
  "urgent":{"kind":"optional","value":{"kind":"boolean"}},
  "tags":{"kind":"optional","value":{"kind":"array","items":{"kind":"string"}}},
  "mode":{"kind":"optional","value":{"kind":"literal","value":"add"}},
  "filter":{"kind":"optional","value":{"kind":"object","fields":{"status":{"kind":"string"},"limit":{"kind":"number"}}}}
}}`

func mustParse(t *testing.T) *Schema {
	t.Helper()
	s, err := Parse(json.RawMessage(sample))
	if err != nil {
		t.Fatal(err)
	}
	return s
}

func TestCoerce(t *testing.T) {
	s := mustParse(t)
	cases := []struct {
		path string
		raw  string
		want any
	}{
		{"taskId", "123", "123"},
		{"note", "true", "true"},
		{"count", "42", int64(42)},
		{"ratio", "0.5", 0.5},
		{"urgent", "yes", true},
		{"tags", "a, b", []any{"a", "b"}},
		{"tags", `["x"]`, []any{"x"}},
		{"filter.status", "open", "open"},
		{"filter.limit", "10", float64(10)},
		{"unknown", "7", float64(7)},
		{"unknown", "hello", "hello"},
	}
	for _, tc := range cases {
		field := s.Field(splitDots(tc.path))
		got, err := Coerce(field, tc.raw)
		if err != nil {
			t.Fatalf("%s=%s: %v", tc.path, tc.raw, err)
		}
		if !reflect.DeepEqual(got, tc.want) {
			t.Fatalf("%s=%s: got %#v want %#v", tc.path, tc.raw, got, tc.want)
		}
	}
	if _, err := Coerce(s.Field([]string{"count"}), "many"); err == nil {
		t.Fatal("non-integer for an integer field must fail")
	}
	if _, err := Coerce(s.Field([]string{"urgent"}), "maybe"); err == nil {
		t.Fatal("non-boolean must fail")
	}
}

func splitDots(path string) []string {
	var out []string
	start := 0
	for i := 0; i < len(path); i++ {
		if path[i] == '.' {
			out = append(out, path[start:i])
			start = i + 1
		}
	}
	return append(out, path[start:])
}

func TestSignatureParametersExample(t *testing.T) {
	s := mustParse(t)
	sig := Signature(s)
	want := `{note: string, taskId: id<tasks>, count?: integer, filter?: {limit: number, status: string}, mode?: "add", ratio?: number, tags?: [string], urgent?: boolean}`
	if sig != want {
		t.Fatalf("signature\n got %s\nwant %s", sig, want)
	}
	params := Parameters(s)
	if len(params) != 8 || params[0].Name != "note" || !params[0].Required || params[2].Required {
		t.Fatalf("parameters: %+v", params)
	}
	example := Example(s).(map[string]any)
	if len(example) != 2 || example["taskId"] != "<tasks id>" || example["note"] != "…" {
		t.Fatalf("example should hold required fields only: %#v", example)
	}
}

func TestParseEmpty(t *testing.T) {
	s, err := Parse(nil)
	if err != nil || s != nil {
		t.Fatalf("empty schema: %v %v", s, err)
	}
	if Signature(nil) != "any" {
		t.Fatal("nil signature should be any")
	}
}
