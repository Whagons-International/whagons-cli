package agentenv

import "testing"

func clearAgentEnv(t *testing.T) {
	t.Helper()
	names := []string{"WHAGONS_AGENT", "AI_AGENT", "CI", "GITHUB_ACTIONS"}
	for _, candidate := range known {
		names = append(names, candidate.envs...)
	}
	for _, name := range names {
		t.Setenv(name, "")
	}
}

func TestDetect(t *testing.T) {
	cases := []struct {
		name        string
		env         map[string]string
		explicit    string
		interactive bool
		wantLabel   string
		wantID      string
	}{
		{name: "explicit flag wins", env: map[string]string{"AI_AGENT": "claude-code_2-1-282_agent"}, explicit: "Release bot", wantLabel: "Release bot", wantID: "release-bot"},
		{name: "WHAGONS_AGENT", env: map[string]string{"WHAGONS_AGENT": "Ops Script", "CLAUDECODE": "1"}, wantLabel: "Ops Script", wantID: "ops-script"},
		{name: "AI_AGENT convention", env: map[string]string{"AI_AGENT": "claude-code_2-1-282_agent"}, wantLabel: "Claude Code 2.1.282", wantID: "claude-code"},
		{name: "AI_AGENT unknown agent", env: map[string]string{"AI_AGENT": "super-bot_1-0_agent"}, wantLabel: "Super Bot 1.0", wantID: "super-bot"},
		{name: "Claude Code env", env: map[string]string{"CLAUDECODE": "1"}, wantLabel: "Claude Code", wantID: "claude-code"},
		{name: "Codex env", env: map[string]string{"CODEX_THREAD_ID": "t-1"}, wantLabel: "Codex", wantID: "codex"},
		{name: "Cursor env", env: map[string]string{"CURSOR_AGENT": "1"}, wantLabel: "Cursor", wantID: "cursor"},
		{name: "CI", env: map[string]string{"CI": "true"}, wantLabel: "CI", wantID: "ci"},
		{name: "person at a terminal", interactive: true, wantLabel: "Whagons CLI", wantID: "human"},
		{name: "unknown non-interactive", wantLabel: "Agent", wantID: "agent"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			clearAgentEnv(t)
			for key, value := range tc.env {
				t.Setenv(key, value)
			}
			got := Detect(tc.explicit, tc.interactive)
			if got.Label() != tc.wantLabel || got.ID != tc.wantID {
				t.Fatalf("got %q (%s), want %q (%s)", got.Label(), got.ID, tc.wantLabel, tc.wantID)
			}
		})
	}
}
