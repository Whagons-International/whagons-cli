// Package schema reads Gonvex portable schemas (the argument and result
// shapes in the function catalog) to coerce command-line values, print
// signatures and build example arguments.
package schema

import (
	"encoding/json"
	"fmt"
	"sort"
	"strconv"
	"strings"
)

// Schema is one node of a Gonvex portable schema.
type Schema struct {
	Kind         string             `json:"kind"`
	Format       string             `json:"format,omitempty"`
	MinLength    *int               `json:"minLength,omitempty"`
	MaxLength    *int               `json:"maxLength,omitempty"`
	Integer      bool               `json:"integer,omitempty"`
	Minimum      *float64           `json:"minimum,omitempty"`
	Maximum      *float64           `json:"maximum,omitempty"`
	Entity       string             `json:"entity,omitempty"`
	Value        json.RawMessage    `json:"value,omitempty"`
	Items        *Schema            `json:"items,omitempty"`
	Fields       map[string]*Schema `json:"fields,omitempty"`
	AllowUnknown bool               `json:"allowUnknown,omitempty"`
	Values       *Schema            `json:"values,omitempty"`
	// Inner holds the wrapped schema of an "optional" node, whose JSON
	// field is also called "value".
	Inner *Schema `json:"-"`
}

// Parse decodes a schema. An empty input yields nil.
func Parse(raw json.RawMessage) (*Schema, error) {
	if len(raw) == 0 || string(raw) == "null" {
		return nil, nil
	}
	var node Schema
	if err := json.Unmarshal(raw, &node); err != nil {
		return nil, err
	}
	if err := node.resolve(); err != nil {
		return nil, err
	}
	return &node, nil
}

// resolve splits the overloaded "value" key: literal value vs optional inner schema.
func (s *Schema) resolve() error {
	if s == nil {
		return nil
	}
	if s.Kind == "optional" && len(s.Value) > 0 {
		var inner Schema
		if err := json.Unmarshal(s.Value, &inner); err != nil {
			return fmt.Errorf("optional schema: %w", err)
		}
		s.Inner = &inner
		s.Value = nil
		if err := s.Inner.resolve(); err != nil {
			return err
		}
	}
	for _, child := range []*Schema{s.Items, s.Values} {
		if err := child.resolve(); err != nil {
			return err
		}
	}
	for _, field := range s.Fields {
		if err := field.resolve(); err != nil {
			return err
		}
	}
	return nil
}

// Unwrap strips "optional" wrappers and reports whether any were present.
func (s *Schema) Unwrap() (*Schema, bool) {
	optional := false
	for s != nil && s.Kind == "optional" {
		optional = true
		s = s.Inner
	}
	return s, optional
}

// Field returns the schema at a dotted path inside an object schema.
func (s *Schema) Field(path []string) *Schema {
	current, _ := s.Unwrap()
	for _, part := range path {
		if current == nil {
			return nil
		}
		switch current.Kind {
		case "object":
			next, ok := current.Fields[part]
			if !ok {
				return nil
			}
			current, _ = next.Unwrap()
		case "record":
			current, _ = current.Values.Unwrap()
		default:
			return nil
		}
	}
	return current
}

// Coerce converts a command-line string to the value the schema expects.
// Unknown schemas fall back to guessing JSON literals.
func Coerce(s *Schema, raw string) (any, error) {
	target, _ := s.Unwrap()
	if target == nil {
		return guess(raw), nil
	}
	switch target.Kind {
	case "string", "id":
		return raw, nil
	case "number":
		if target.Integer {
			n, err := strconv.ParseInt(strings.TrimSpace(raw), 10, 64)
			if err != nil {
				return nil, fmt.Errorf("expected an integer, got %q", raw)
			}
			return n, nil
		}
		f, err := strconv.ParseFloat(strings.TrimSpace(raw), 64)
		if err != nil {
			return nil, fmt.Errorf("expected a number, got %q", raw)
		}
		return f, nil
	case "boolean":
		switch strings.ToLower(strings.TrimSpace(raw)) {
		case "true", "yes", "1", "on":
			return true, nil
		case "false", "no", "0", "off":
			return false, nil
		}
		return nil, fmt.Errorf("expected true or false, got %q", raw)
	case "null":
		return nil, nil
	case "literal":
		var literal any
		if err := json.Unmarshal(target.Value, &literal); err == nil {
			if text, ok := literal.(string); ok && text == raw {
				return text, nil
			}
		}
		return guess(raw), nil
	case "array":
		trimmed := strings.TrimSpace(raw)
		if strings.HasPrefix(trimmed, "[") {
			var list []any
			if err := json.Unmarshal([]byte(trimmed), &list); err != nil {
				return nil, fmt.Errorf("expected a JSON array: %v", err)
			}
			return list, nil
		}
		// Comma-separated shorthand: tags=a,b,c
		parts := strings.Split(raw, ",")
		out := make([]any, 0, len(parts))
		for _, part := range parts {
			value, err := Coerce(target.Items, strings.TrimSpace(part))
			if err != nil {
				return nil, err
			}
			out = append(out, value)
		}
		return out, nil
	case "object", "record", "any":
		trimmed := strings.TrimSpace(raw)
		if strings.HasPrefix(trimmed, "{") || strings.HasPrefix(trimmed, "[") {
			var value any
			if err := json.Unmarshal([]byte(trimmed), &value); err != nil {
				return nil, fmt.Errorf("expected JSON: %v", err)
			}
			return value, nil
		}
		if target.Kind == "any" {
			return guess(raw), nil
		}
		return nil, fmt.Errorf("expected a JSON object; use key:='{…}' or nested keys like a.b=value")
	}
	return guess(raw), nil
}

// guess reads JSON literals (numbers, booleans, null, objects, arrays, quoted
// strings) and otherwise keeps the text.
func guess(raw string) any {
	trimmed := strings.TrimSpace(raw)
	if trimmed == "" {
		return raw
	}
	var value any
	if err := json.Unmarshal([]byte(trimmed), &value); err == nil {
		return value
	}
	return raw
}

// Signature renders a compact, readable type, e.g.
// "{taskId: id<tasks>, note: string, attachments?: [any]}".
func Signature(s *Schema) string {
	if s == nil {
		return "any"
	}
	switch s.Kind {
	case "optional":
		return Signature(s.Inner)
	case "string":
		if s.Format != "" {
			return "string<" + s.Format + ">"
		}
		return "string"
	case "number":
		if s.Integer {
			return "integer"
		}
		return "number"
	case "id":
		if s.Entity != "" {
			return "id<" + s.Entity + ">"
		}
		return "id"
	case "literal":
		return string(s.Value)
	case "array":
		return "[" + Signature(s.Items) + "]"
	case "record":
		return "{[key]: " + Signature(s.Values) + "}"
	case "object":
		names := sortedFields(s)
		parts := make([]string, 0, len(names))
		for _, name := range names {
			field := s.Fields[name]
			_, optional := field.Unwrap()
			marker := ""
			if optional {
				marker = "?"
			}
			parts = append(parts, name+marker+": "+Signature(field))
		}
		if s.AllowUnknown {
			parts = append(parts, "…")
		}
		return "{" + strings.Join(parts, ", ") + "}"
	}
	if s.Kind == "" {
		return "any"
	}
	return s.Kind
}

// Parameter is one top-level argument, for help tables.
type Parameter struct {
	Name     string `json:"name"`
	Type     string `json:"type"`
	Required bool   `json:"required"`
}

// Parameters lists the top-level fields of an object schema.
func Parameters(s *Schema) []Parameter {
	target, _ := s.Unwrap()
	if target == nil || target.Kind != "object" {
		return nil
	}
	out := []Parameter{}
	for _, name := range sortedFields(target) {
		field := target.Fields[name]
		_, optional := field.Unwrap()
		out = append(out, Parameter{Name: name, Type: Signature(field), Required: !optional})
	}
	return out
}

// Example builds placeholder arguments containing every required field.
func Example(s *Schema) any {
	target, _ := s.Unwrap()
	if target == nil {
		return map[string]any{}
	}
	switch target.Kind {
	case "object":
		out := map[string]any{}
		for _, name := range sortedFields(target) {
			field := target.Fields[name]
			if _, optional := field.Unwrap(); optional {
				continue
			}
			out[name] = Example(field)
		}
		return out
	case "string":
		return "…"
	case "id":
		if target.Entity != "" {
			return "<" + target.Entity + " id>"
		}
		return "<id>"
	case "number":
		return 0
	case "boolean":
		return false
	case "array":
		return []any{}
	case "record":
		return map[string]any{}
	case "literal":
		var literal any
		_ = json.Unmarshal(target.Value, &literal)
		return literal
	}
	return nil
}

func sortedFields(s *Schema) []string {
	names := make([]string, 0, len(s.Fields))
	for name := range s.Fields {
		names = append(names, name)
	}
	sort.Slice(names, func(i, j int) bool {
		_, oi := s.Fields[names[i]].Unwrap()
		_, oj := s.Fields[names[j]].Unwrap()
		if oi != oj {
			return !oi // required first
		}
		return names[i] < names[j]
	})
	return names
}
