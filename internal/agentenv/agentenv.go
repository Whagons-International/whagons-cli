// Package agentenv works out which coding agent is running the CLI, so every
// call can be attributed as "<agent> on behalf of <user>".
package agentenv

import (
	"os"
	"strings"
	"unicode"
)

// Agent describes the caller.
type Agent struct {
	// Name is a display name such as "Claude Code" or "Codex".
	Name string `json:"name"`
	// ID is a stable lowercase identifier such as "claude-code".
	ID string `json:"id"`
	// Version is the agent's version when the environment reports it.
	Version string `json:"version,omitempty"`
	// Source says how the agent was identified (an env var name or "flag").
	Source string `json:"source"`
}

// Label is the attribution string sent to the server, e.g. "Claude Code 2.1.282".
func (a Agent) Label() string {
	if a.Version == "" {
		return a.Name
	}
	return a.Name + " " + a.Version
}

// IsHuman reports whether no agent was detected and a person is at a terminal.
func (a Agent) IsHuman() bool { return a.ID == "human" }

var known = []struct {
	id, name string
	envs     []string
}{
	{"claude-code", "Claude Code", []string{"CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT"}},
	{"codex", "Codex", []string{"CODEX_THREAD_ID", "CODEX_SANDBOX", "CODEX_CI", "CODEX_SANDBOX_NETWORK_DISABLED"}},
	{"cursor", "Cursor", []string{"CURSOR_AGENT", "CURSOR_TRACE_ID"}},
	{"gemini-cli", "Gemini CLI", []string{"GEMINI_CLI"}},
	{"opencode", "OpenCode", []string{"OPENCODE", "OPENCODE_BIN_PATH"}},
	{"copilot", "GitHub Copilot", []string{"COPILOT_AGENT_ACTION", "GITHUB_COPILOT_AGENT"}},
	{"windsurf", "Windsurf", []string{"WINDSURF_AGENT"}},
	{"aider", "Aider", []string{"AIDER_MODEL"}},
	{"amp", "Amp", []string{"AMP_THREAD_ID"}},
}

// Detect identifies the agent. An explicit name (flag or WHAGONS_AGENT) wins,
// then the AI_AGENT convention ("claude-code_2-1-282_agent"), then
// agent-specific variables. interactive reports whether stdin and stdout are
// terminals; without an agent that means a person.
func Detect(explicit string, interactive bool) Agent {
	if name := strings.TrimSpace(explicit); name != "" {
		return Agent{Name: name, ID: slug(name), Source: "flag"}
	}
	if name := strings.TrimSpace(os.Getenv("WHAGONS_AGENT")); name != "" {
		return Agent{Name: name, ID: slug(name), Source: "WHAGONS_AGENT"}
	}
	if raw := strings.TrimSpace(os.Getenv("AI_AGENT")); raw != "" {
		if agent, ok := parseAIAgent(raw); ok {
			return agent
		}
	}
	for _, candidate := range known {
		for _, env := range candidate.envs {
			if strings.TrimSpace(os.Getenv(env)) != "" {
				return Agent{Name: candidate.name, ID: candidate.id, Source: env}
			}
		}
	}
	if os.Getenv("CI") != "" || os.Getenv("GITHUB_ACTIONS") != "" {
		return Agent{Name: "CI", ID: "ci", Source: "CI"}
	}
	if interactive {
		return Agent{Name: "Whagons CLI", ID: "human", Source: "terminal"}
	}
	return Agent{Name: "Agent", ID: "agent", Source: "default"}
}

// parseAIAgent reads "<id>_<version with dashes>_<mode>", for example
// "claude-code_2-1-282_agent". Unknown shapes keep the raw id.
func parseAIAgent(raw string) (Agent, bool) {
	parts := strings.Split(raw, "_")
	id := slug(parts[0])
	if id == "" {
		return Agent{}, false
	}
	agent := Agent{ID: id, Name: displayName(id), Source: "AI_AGENT"}
	if len(parts) > 1 && looksLikeVersion(parts[1]) {
		agent.Version = strings.ReplaceAll(parts[1], "-", ".")
	}
	return agent, true
}

func displayName(id string) string {
	for _, candidate := range known {
		if candidate.id == id {
			return candidate.name
		}
	}
	words := strings.FieldsFunc(id, func(r rune) bool { return r == '-' || r == '_' || r == '.' })
	for i, word := range words {
		runes := []rune(word)
		runes[0] = unicode.ToUpper(runes[0])
		words[i] = string(runes)
	}
	return strings.Join(words, " ")
}

func looksLikeVersion(value string) bool {
	if value == "" {
		return false
	}
	for _, r := range value {
		if !unicode.IsDigit(r) && r != '-' && r != '.' {
			return false
		}
	}
	return unicode.IsDigit(rune(value[0]))
}

func slug(value string) string {
	var b strings.Builder
	lastDash := false
	for _, r := range strings.ToLower(strings.TrimSpace(value)) {
		switch {
		case unicode.IsLetter(r) || unicode.IsDigit(r):
			b.WriteRune(r)
			lastDash = false
		case !lastDash && b.Len() > 0:
			b.WriteByte('-')
			lastDash = true
		}
	}
	return strings.Trim(b.String(), "-")
}
