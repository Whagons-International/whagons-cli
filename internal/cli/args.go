package cli

import (
	"encoding/json"
	"fmt"
	"io"
	"os"
	"strings"

	"github.com/Whagons-International/whagons-cli/internal/output"
	"github.com/Whagons-International/whagons-cli/internal/schema"
)

// argInput collects function arguments from every supported source.
type argInput struct {
	// JSON is a positional JSON object, or "-" for stdin.
	JSON string
	// File is a path to a JSON file, or "-" for stdin.
	File string
	// Pairs are -a entries: key=value (typed by the schema when known) or
	// key:=json (raw JSON). Keys may be dotted: filter.status=open.
	Pairs []string
}

func (in argInput) empty() bool {
	return in.JSON == "" && in.File == "" && len(in.Pairs) == 0
}

// build merges the sources: JSON body first, then -a pairs on top.
func (in argInput) build(stdin io.Reader, s *schema.Schema) (map[string]any, error) {
	args := map[string]any{}
	load := func(source, label string) error {
		var data []byte
		var err error
		switch {
		case source == "-":
			data, err = io.ReadAll(io.LimitReader(stdin, 16<<20))
		case label == "file":
			data, err = os.ReadFile(source)
		default:
			data = []byte(source)
		}
		if err != nil {
			return output.Usage("read %s: %v", label, err)
		}
		if strings.TrimSpace(string(data)) == "" {
			return nil
		}
		var decoded any
		if err := json.Unmarshal(data, &decoded); err != nil {
			return output.Usage("arguments must be a JSON object: %v", err)
		}
		object, ok := decoded.(map[string]any)
		if !ok {
			return output.Usage("arguments must be a JSON object, got %s", jsonKind(decoded))
		}
		for key, value := range object {
			args[key] = value
		}
		return nil
	}
	if in.File != "" {
		if err := load(in.File, "file"); err != nil {
			return nil, err
		}
	}
	if in.JSON != "" {
		if err := load(in.JSON, "JSON argument"); err != nil {
			return nil, err
		}
	}
	for _, pair := range in.Pairs {
		key, value, raw, err := splitPair(pair)
		if err != nil {
			return nil, err
		}
		path := strings.Split(key, ".")
		var typed any
		if raw {
			if err := json.Unmarshal([]byte(value), &typed); err != nil {
				return nil, output.Usage("-a %s:=… must be valid JSON: %v", key, err)
			}
		} else {
			var field *schema.Schema
			if s != nil {
				field = s.Field(path)
			}
			typed, err = schema.Coerce(field, value)
			if err != nil {
				return nil, output.Usage("-a %s: %v", key, err)
			}
		}
		if err := setPath(args, path, typed); err != nil {
			return nil, output.Usage("-a %s: %v", key, err)
		}
	}
	return args, nil
}

// splitPair parses "key=value" or "key:=json".
func splitPair(pair string) (key, value string, raw bool, err error) {
	eq := strings.Index(pair, "=")
	if eq <= 0 {
		return "", "", false, output.Usage("expected key=value or key:=json, got %q", pair)
	}
	key, value = pair[:eq], pair[eq+1:]
	if strings.HasSuffix(key, ":") {
		key, raw = strings.TrimSuffix(key, ":"), true
	}
	key = strings.TrimSpace(key)
	if key == "" {
		return "", "", false, output.Usage("empty key in %q", pair)
	}
	return key, value, raw, nil
}

func setPath(target map[string]any, path []string, value any) error {
	current := target
	for i, part := range path {
		if part == "" {
			return fmt.Errorf("empty path segment")
		}
		if i == len(path)-1 {
			current[part] = value
			return nil
		}
		next, ok := current[part].(map[string]any)
		if !ok {
			if existing, present := current[part]; present && existing != nil {
				return fmt.Errorf("%s is already set to a non-object value", strings.Join(path[:i+1], "."))
			}
			next = map[string]any{}
			current[part] = next
		}
		current = next
	}
	return nil
}

func jsonKind(value any) string {
	switch value.(type) {
	case nil:
		return "null"
	case []any:
		return "an array"
	case string:
		return "a string"
	case float64:
		return "a number"
	case bool:
		return "a boolean"
	}
	return "an object"
}

func firstNonEmpty(values ...string) string {
	for _, value := range values {
		if strings.TrimSpace(value) != "" {
			return strings.TrimSpace(value)
		}
	}
	return ""
}
