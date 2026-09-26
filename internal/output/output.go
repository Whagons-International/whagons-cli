// Package output renders command results as JSON (for agents and scripts) or
// tables (for people), and reports errors with stable exit codes.
package output

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"sort"
	"strings"
	"text/tabwriter"
	"unicode/utf8"

	"github.com/itchyny/gojq"
	"golang.org/x/term"
)

// Format selects the renderer.
type Format string

const (
	FormatAuto  Format = "auto"
	FormatJSON  Format = "json"
	FormatTable Format = "table"
	FormatRaw   Format = "raw"
)

// ParseFormat validates a --format value.
func ParseFormat(value string) (Format, error) {
	switch Format(strings.ToLower(strings.TrimSpace(value))) {
	case "", FormatAuto:
		return FormatAuto, nil
	case FormatJSON:
		return FormatJSON, nil
	case FormatTable, "text":
		return FormatTable, nil
	case FormatRaw:
		return FormatRaw, nil
	}
	return "", fmt.Errorf("unknown format %q (use auto, json, table or raw)", value)
}

// Printer writes results for one command invocation.
type Printer struct {
	Out    io.Writer
	Err    io.Writer
	Format Format
	// JQ is an optional jq expression applied to JSON results.
	JQ string
	// Pretty forces indented JSON even when stdout is not a terminal.
	Pretty bool
	// Quiet suppresses informational messages on stderr.
	Quiet bool
	// NoColor disables ANSI styling.
	NoColor bool

	outTTY bool
	errTTY bool
}

// New builds a printer bound to stdout and stderr.
func New(format Format) *Printer {
	p := &Printer{Out: os.Stdout, Err: os.Stderr, Format: format}
	p.outTTY = isTerminal(os.Stdout)
	p.errTTY = isTerminal(os.Stderr)
	if os.Getenv("WHAGONS_FORCE_TTY") == "0" {
		p.outTTY, p.errTTY = false, false
	}
	if os.Getenv("NO_COLOR") != "" || os.Getenv("TERM") == "dumb" {
		p.NoColor = true
	}
	return p
}

func isTerminal(file *os.File) bool {
	return term.IsTerminal(int(file.Fd()))
}

// Interactive reports whether a person is likely at the keyboard.
func Interactive() bool {
	return isTerminal(os.Stdin) && isTerminal(os.Stdout)
}

// StdoutIsTTY reports whether stdout is a terminal.
func (p *Printer) StdoutIsTTY() bool { return p.outTTY }

// SetTTY overrides terminal detection (tests).
func (p *Printer) SetTTY(out, err bool) { p.outTTY, p.errTTY = out, err }

// Effective resolves auto: tables on a terminal, JSON otherwise. A jq filter
// always implies JSON.
func (p *Printer) Effective() Format {
	if p.JQ != "" {
		return FormatJSON
	}
	if p.Format == FormatAuto || p.Format == "" {
		if p.outTTY {
			return FormatTable
		}
		return FormatJSON
	}
	return p.Format
}

// WantsJSON reports whether results (and errors) should be machine readable.
func (p *Printer) WantsJSON() bool { return p.Effective() == FormatJSON || p.Effective() == FormatRaw }

// Column describes one table column.
type Column struct {
	Header string
	// Path is a dotted path into each row object, e.g. "status.name".
	Path string
	// Max truncates long values; 0 means the default of 60.
	Max int
}

// Result prints a value. columns shape tables; nil means automatic columns.
func (p *Printer) Result(value any, columns []Column) error {
	normalized, err := normalize(value)
	if err != nil {
		return err
	}
	if p.JQ != "" {
		return p.runJQ(normalized)
	}
	switch p.Effective() {
	case FormatRaw:
		if s, ok := normalized.(string); ok {
			_, err := fmt.Fprintln(p.Out, s)
			return err
		}
		return p.writeJSON(normalized)
	case FormatTable:
		return p.writeTable(normalized, columns)
	default:
		return p.writeJSON(normalized)
	}
}

// Info writes a human message to stderr. It stays silent when quiet and in
// machine (JSON) mode, where agents often merge stderr into stdout.
func (p *Printer) Info(format string, args ...any) {
	if p.Quiet || p.WantsJSON() {
		return
	}
	fmt.Fprintf(p.Err, format+"\n", args...)
}

// Success writes a confirmation line to stderr on terminals and stays silent
// in machine mode, where the JSON result is the confirmation.
func (p *Printer) Success(format string, args ...any) {
	if p.Quiet || p.WantsJSON() {
		return
	}
	fmt.Fprintf(p.Err, p.style("32", "✓")+" "+format+"\n", args...)
}

func (p *Printer) style(code, text string) string {
	if p.NoColor || !p.errTTY {
		return text
	}
	return "\x1b[" + code + "m" + text + "\x1b[0m"
}

// encodeJSON renders JSON without HTML escaping, so "<", ">" and "&" stay
// readable for people and agents.
func encodeJSON(value any, indent bool) ([]byte, error) {
	var buf bytes.Buffer
	encoder := json.NewEncoder(&buf)
	encoder.SetEscapeHTML(false)
	if indent {
		encoder.SetIndent("", "  ")
	}
	if err := encoder.Encode(value); err != nil {
		return nil, err
	}
	return buf.Bytes(), nil
}

func (p *Printer) writeJSON(value any) error {
	data, err := encodeJSON(value, p.Pretty || p.outTTY)
	if err != nil {
		return err
	}
	_, err = p.Out.Write(data)
	return err
}

func (p *Printer) runJQ(value any) error {
	query, err := gojq.Parse(p.JQ)
	if err != nil {
		return &Error{Code: "invalid_jq", Message: "invalid --jq expression: " + err.Error(), Exit: ExitUsage}
	}
	code, err := gojq.Compile(query)
	if err != nil {
		return &Error{Code: "invalid_jq", Message: "invalid --jq expression: " + err.Error(), Exit: ExitUsage}
	}
	iter := code.Run(value)
	for {
		result, ok := iter.Next()
		if !ok {
			return nil
		}
		if err, isErr := result.(error); isErr {
			var halt *gojq.HaltError
			if errors.As(err, &halt) && halt.Value() == nil {
				return nil
			}
			return &Error{Code: "jq_error", Message: err.Error(), Exit: ExitGeneral}
		}
		if s, isString := result.(string); isString {
			if _, err := fmt.Fprintln(p.Out, s); err != nil {
				return err
			}
			continue
		}
		data, err := encodeJSON(result, false)
		if err != nil {
			return err
		}
		if _, err := p.Out.Write(data); err != nil {
			return err
		}
	}
}

// normalize round-trips through JSON so structs, maps and raw messages all
// become plain map/slice values that jq and the table writer understand.
func normalize(value any) (any, error) {
	switch v := value.(type) {
	case nil:
		return nil, nil
	case json.RawMessage:
		return decodeJSON(v)
	case []byte:
		return decodeJSON(v)
	}
	data, err := json.Marshal(value)
	if err != nil {
		return nil, err
	}
	return decodeJSON(data)
}

func decodeJSON(data []byte) (any, error) {
	if len(bytes.TrimSpace(data)) == 0 {
		return nil, nil
	}
	decoder := json.NewDecoder(bytes.NewReader(data))
	decoder.UseNumber()
	var out any
	if err := decoder.Decode(&out); err != nil {
		return nil, err
	}
	return fixNumbers(out), nil
}

// fixNumbers turns json.Number into int or float64 so gojq can compute with it.
func fixNumbers(value any) any {
	switch v := value.(type) {
	case json.Number:
		// gojq computes with int and float64 (not int64).
		if i, err := v.Int64(); err == nil && i == int64(int(i)) {
			return int(i)
		}
		if f, err := v.Float64(); err == nil {
			return f
		}
		return v.String()
	case map[string]any:
		for key, item := range v {
			v[key] = fixNumbers(item)
		}
		return v
	case []any:
		for i, item := range v {
			v[i] = fixNumbers(item)
		}
		return v
	}
	return value
}

func (p *Printer) writeTable(value any, columns []Column) error {
	switch v := value.(type) {
	case nil:
		return nil
	case []any:
		if len(v) == 0 {
			p.Info("No results.")
			return nil
		}
		if columns == nil {
			columns = autoColumns(v)
		}
		if len(columns) == 0 {
			return p.writeJSON(v)
		}
		w := tabwriter.NewWriter(p.Out, 0, 4, 2, ' ', 0)
		headers := make([]string, len(columns))
		for i, column := range columns {
			headers[i] = strings.ToUpper(column.Header)
		}
		fmt.Fprintln(w, strings.Join(headers, "\t"))
		for _, row := range v {
			cells := make([]string, len(columns))
			for i, column := range columns {
				cells[i] = cell(lookup(row, column.Path), column.Max)
			}
			fmt.Fprintln(w, strings.Join(cells, "\t"))
		}
		return w.Flush()
	case map[string]any:
		if columns != nil {
			w := tabwriter.NewWriter(p.Out, 0, 4, 2, ' ', 0)
			for _, column := range columns {
				fmt.Fprintf(w, "%s:\t%s\n", column.Header, cell(lookup(v, column.Path), 0))
			}
			return w.Flush()
		}
		keys := make([]string, 0, len(v))
		for key := range v {
			keys = append(keys, key)
		}
		sort.Strings(keys)
		w := tabwriter.NewWriter(p.Out, 0, 4, 2, ' ', 0)
		for _, key := range keys {
			fmt.Fprintf(w, "%s:\t%s\n", key, cell(v[key], 100))
		}
		return w.Flush()
	case string:
		_, err := fmt.Fprintln(p.Out, v)
		return err
	default:
		return p.writeJSON(v)
	}
}

// preferred columns appear first when present in automatic tables.
var preferred = []string{"id", "number", "path", "kind", "name", "title", "email", "status", "statusName", "workspace", "priority", "dueDate", "description", "summary"}

func autoColumns(rows []any) []Column {
	first, ok := rows[0].(map[string]any)
	if !ok {
		return nil
	}
	scalar := func(value any) bool {
		switch value.(type) {
		case nil, string, bool, int, int64, float64:
			return true
		}
		return false
	}
	var columns []Column
	seen := map[string]bool{}
	for _, key := range preferred {
		if value, ok := first[key]; ok && scalar(value) {
			columns = append(columns, Column{Header: key, Path: key})
			seen[key] = true
		}
	}
	keys := make([]string, 0, len(first))
	for key := range first {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	for _, key := range keys {
		if len(columns) >= 6 {
			break
		}
		if !seen[key] && scalar(first[key]) && !strings.HasPrefix(key, "_") {
			columns = append(columns, Column{Header: key, Path: key})
		}
	}
	return columns
}

func lookup(row any, path string) any {
	current := row
	for _, part := range strings.Split(path, ".") {
		object, ok := current.(map[string]any)
		if !ok {
			return nil
		}
		current = object[part]
	}
	return current
}

func cell(value any, max int) string {
	if max <= 0 {
		max = 60
	}
	var s string
	switch v := value.(type) {
	case nil:
		s = "-"
	case string:
		s = v
	case bool, int, int64, float64:
		s = fmt.Sprint(v)
	default:
		data, _ := json.Marshal(v)
		s = string(data)
	}
	s = strings.Join(strings.Fields(s), " ")
	if utf8.RuneCountInString(s) > max {
		runes := []rune(s)
		s = string(runes[:max-1]) + "…"
	}
	if s == "" {
		return "-"
	}
	return s
}
