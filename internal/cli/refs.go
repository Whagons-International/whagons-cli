package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"net/url"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/Whagons-International/whagons-cli/internal/client"
	"github.com/Whagons-International/whagons-cli/internal/output"
)

// refKind describes a reference collection that commands accept by name or id.
type refKind struct {
	Name     string // singular, for messages
	Endpoint string // /api/v1 path
	IDField  string
	Labels   []string // fields matched by name
	Command  string   // list command to suggest
}

var refKinds = map[string]refKind{
	"workspace": {Name: "workspace", Endpoint: "workspaces", IDField: "_id", Labels: []string{"name"}, Command: "whagons workspaces list"},
	"category":  {Name: "category", Endpoint: "categories", IDField: "_id", Labels: []string{"name"}, Command: "whagons categories list"},
	"status":    {Name: "status", Endpoint: "statuses", IDField: "_id", Labels: []string{"name", "action"}, Command: "whagons statuses list"},
	"priority":  {Name: "priority", Endpoint: "priorities", IDField: "_id", Labels: []string{"name"}, Command: "whagons priorities list"},
	"team":      {Name: "team", Endpoint: "teams", IDField: "_id", Labels: []string{"name", "slug"}, Command: "whagons teams list"},
	"spot":      {Name: "spot", Endpoint: "spots", IDField: "_id", Labels: []string{"name"}, Command: "whagons spots list"},
	"template":  {Name: "template", Endpoint: "templates", IDField: "_id", Labels: []string{"name"}, Command: "whagons templates list"},
	"tag":       {Name: "tag", Endpoint: "tags", IDField: "_id", Labels: []string{"name"}, Command: "whagons tags list"},
	"user":      {Name: "user", Endpoint: "users", IDField: "id", Labels: []string{"name", "email", "apodo"}, Command: "whagons users list"},
}

// resolver turns names into ids, caching reference lists for one command.
type resolver struct {
	c     *client.Client
	cache map[string][]map[string]any
	me    string
}

func newResolver(c *client.Client) *resolver {
	return &resolver{c: c, cache: map[string][]map[string]any{}}
}

func (r *resolver) rows(ctx context.Context, kind refKind, scope url.Values) ([]map[string]any, error) {
	query := url.Values{"limit": {"500"}}
	for key, values := range scope {
		query[key] = values
	}
	cacheKey := kind.Endpoint + "?" + query.Encode()
	if rows, ok := r.cache[cacheKey]; ok {
		return rows, nil
	}
	items, err := paginate(ctx, r.c, client.Request{Method: "GET", Path: "/api/v1/" + kind.Endpoint, Query: query})
	if err != nil {
		return nil, err
	}
	rows := make([]map[string]any, 0, len(items))
	for _, item := range items {
		var row map[string]any
		if json.Unmarshal(item, &row) == nil {
			rows = append(rows, row)
		}
	}
	r.cache[cacheKey] = rows
	return rows, nil
}

// me returns the member id the key acts as.
func (r *resolver) meID(ctx context.Context) (string, error) {
	if r.me != "" {
		return r.me, nil
	}
	identity, err := r.c.Identity(ctx)
	if err != nil {
		return "", err
	}
	r.me = identity.UserID
	return r.me, nil
}

// resolve accepts an id or a (partial, accent- and case-insensitive) name.
func (r *resolver) resolve(ctx context.Context, kindName, value string, scope url.Values) (string, error) {
	value = strings.TrimSpace(value)
	if value == "" {
		return "", nil
	}
	kind := refKinds[kindName]
	if kindName == "user" && (strings.EqualFold(value, "me") || strings.EqualFold(value, "@me")) {
		return r.meID(ctx)
	}
	rows, err := r.rows(ctx, kind, scope)
	if err != nil {
		return "", err
	}
	for _, row := range rows {
		if text(row[kind.IDField]) == value {
			return value, nil
		}
	}
	needle := fold(value)
	var exact, partial []map[string]any
	for _, row := range rows {
		matched := false
		for _, label := range kind.Labels {
			candidate := fold(text(row[label]))
			if candidate == "" {
				continue
			}
			if candidate == needle {
				exact = append(exact, row)
				matched = true
				break
			}
		}
		if matched {
			continue
		}
		for _, label := range kind.Labels {
			if candidate := fold(text(row[label])); candidate != "" && strings.Contains(candidate, needle) {
				partial = append(partial, row)
				break
			}
		}
	}
	pick := exact
	if len(pick) == 0 {
		pick = partial
	}
	switch len(pick) {
	case 1:
		return text(pick[0][kind.IDField]), nil
	case 0:
		// Unknown names might still be valid ids the list does not show
		// (archived rows, or a scope we did not pass). Let the server decide
		// when it looks like an id.
		if looksLikeID(value) {
			return value, nil
		}
		return "", &output.Error{Code: "not_found", Message: fmt.Sprintf("no %s matches %q", kind.Name, value), Hint: "see `" + kind.Command + "`", Exit: output.ExitNotFound}
	}
	names := make([]string, 0, len(pick))
	for i, row := range pick {
		if i == 8 {
			names = append(names, "…")
			break
		}
		names = append(names, fmt.Sprintf("%s (%s)", text(row[kind.Labels[0]]), text(row[kind.IDField])))
	}
	return "", &output.Error{Code: "ambiguous", Message: fmt.Sprintf("%q matches %d %s entries: %s", value, len(pick), kind.Name, strings.Join(names, ", ")), Hint: "pass the id instead", Exit: output.ExitInvalid}
}

func (r *resolver) resolveMany(ctx context.Context, kindName string, values []string, scope url.Values) ([]string, error) {
	out := []string{}
	for _, value := range values {
		for _, part := range strings.Split(value, ",") {
			if strings.TrimSpace(part) == "" {
				continue
			}
			id, err := r.resolve(ctx, kindName, part, scope)
			if err != nil {
				return nil, err
			}
			out = append(out, id)
		}
	}
	return out, nil
}

var idPattern = regexp.MustCompile(`^[A-Za-z0-9_-]{16,}$`)

func looksLikeID(value string) bool { return idPattern.MatchString(value) }

func text(value any) string {
	switch v := value.(type) {
	case string:
		return v
	case nil:
		return ""
	case float64:
		return strconv.FormatFloat(v, 'f', -1, 64)
	case json.Number:
		return v.String()
	}
	return fmt.Sprint(value)
}

var accentFold = strings.NewReplacer(
	"á", "a", "à", "a", "ä", "a", "â", "a", "ã", "a",
	"é", "e", "è", "e", "ë", "e", "ê", "e",
	"í", "i", "ì", "i", "ï", "i", "î", "i",
	"ó", "o", "ò", "o", "ö", "o", "ô", "o", "õ", "o",
	"ú", "u", "ù", "u", "ü", "u", "û", "u",
	"ñ", "n", "ç", "c",
)

// fold lowercases, strips common accents and collapses spaces, so
// "En Revisión" matches "en revision".
func fold(value string) string {
	value = accentFold.Replace(strings.ToLower(strings.TrimSpace(value)))
	return strings.Join(strings.Fields(value), " ")
}

// parseWhen reads dates for --due/--start: RFC 3339, YYYY-MM-DD[ HH:MM],
// today, tomorrow, +3d / +4h / +30m, or Unix milliseconds. Local time zone.
func parseWhen(value string, now time.Time) (int64, error) {
	value = strings.TrimSpace(value)
	if value == "" {
		return 0, nil
	}
	lower := strings.ToLower(value)
	day := func(t time.Time) time.Time {
		return time.Date(t.Year(), t.Month(), t.Day(), 23, 59, 0, 0, t.Location())
	}
	switch lower {
	case "today", "hoy":
		return day(now).UnixMilli(), nil
	case "tomorrow", "mañana", "manana":
		return day(now.AddDate(0, 0, 1)).UnixMilli(), nil
	}
	if strings.HasPrefix(lower, "+") && len(lower) > 2 {
		amount, err := strconv.Atoi(lower[1 : len(lower)-1])
		if err == nil {
			switch lower[len(lower)-1] {
			case 'd':
				return now.AddDate(0, 0, amount).UnixMilli(), nil
			case 'w':
				return now.AddDate(0, 0, 7*amount).UnixMilli(), nil
			case 'h':
				return now.Add(time.Duration(amount) * time.Hour).UnixMilli(), nil
			case 'm':
				return now.Add(time.Duration(amount) * time.Minute).UnixMilli(), nil
			}
		}
	}
	if n, err := strconv.ParseInt(value, 10, 64); err == nil && n > 100000000000 {
		return n, nil
	}
	for _, layout := range []string{time.RFC3339, "2006-01-02T15:04", "2006-01-02 15:04", "2006-01-02"} {
		if t, err := time.ParseInLocation(layout, value, now.Location()); err == nil {
			if layout == "2006-01-02" {
				t = day(t)
			}
			return t.UnixMilli(), nil
		}
	}
	return 0, output.Usage("cannot read date %q (use 2026-10-01, \"2026-10-01 14:30\", tomorrow, +3d, or Unix ms)", value)
}

func sortedKeys(m map[string]any) []string {
	keys := make([]string, 0, len(m))
	for key := range m {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	return keys
}
