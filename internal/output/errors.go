package output

import (
	"encoding/json"
	"errors"
	"fmt"
)

// Exit codes are part of the CLI contract; agents branch on them.
const (
	ExitOK             = 0
	ExitGeneral        = 1
	ExitUsage          = 2
	ExitAuth           = 3 // not logged in, bad or revoked key (HTTP 401)
	ExitForbidden      = 4 // authenticated but not allowed (HTTP 403)
	ExitNotFound       = 5 // HTTP 404
	ExitInvalid        = 6 // validation or conflict (HTTP 400, 409, 422)
	ExitRateLimited    = 7 // HTTP 429
	ExitServer         = 8 // HTTP 5xx, timeouts, network failures
	ExitUpdateRequired = 9 // the server needs a newer CLI (HTTP 426)
)

// Error is a failure with a stable machine-readable code.
type Error struct {
	Code      string `json:"code"`
	Message   string `json:"message"`
	Hint      string `json:"hint,omitempty"`
	Status    int    `json:"status,omitempty"`
	RequestID string `json:"requestId,omitempty"`
	Details   any    `json:"details,omitempty"`
	Exit      int    `json:"exitCode"`
}

func (e *Error) Error() string {
	if e.Hint != "" {
		return e.Message + " (" + e.Hint + ")"
	}
	return e.Message
}

// Usage returns a usage error.
func Usage(format string, args ...any) *Error {
	return &Error{Code: "usage", Message: fmt.Sprintf(format, args...), Exit: ExitUsage}
}

// AsError converts any error into an *Error.
func AsError(err error) *Error {
	var e *Error
	if errors.As(err, &e) {
		if e.Exit == 0 {
			e.Exit = ExitGeneral
		}
		return e
	}
	return &Error{Code: "error", Message: err.Error(), Exit: ExitGeneral}
}

// ReportError prints err to stderr (JSON in machine mode) and returns the exit code.
func (p *Printer) ReportError(err error) int {
	e := AsError(err)
	if p.WantsJSON() {
		data, _ := json.Marshal(map[string]any{"error": e})
		fmt.Fprintln(p.Err, string(data))
		return e.Exit
	}
	fmt.Fprintf(p.Err, "%s %s\n", p.style("31", "error:"), e.Message)
	if e.Hint != "" {
		fmt.Fprintf(p.Err, "%s %s\n", p.style("33", "hint:"), e.Hint)
	}
	if e.RequestID != "" {
		fmt.Fprintf(p.Err, "request id: %s\n", e.RequestID)
	}
	return e.Exit
}
