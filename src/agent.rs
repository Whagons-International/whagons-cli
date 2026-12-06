//! Detects which coding agent is invoking `whagons` so every mutation is
//! attributed as `<agent> on behalf of <user>`.

use std::env;

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DetectedAgent {
    pub name: String,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub source: String,
}

impl DetectedAgent {
    pub fn label(&self) -> String {
        match &self.version {
            Some(v) if !v.is_empty() => format!("{} {v}", self.name),
            _ => self.name.clone(),
        }
    }

    pub fn is_human(&self) -> bool {
        self.id == "human"
    }
}

const KNOWN_AGENTS: &[(&str, &str, &[&str])] = &[
    ("claude-code", "Claude Code", &["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT"]),
    (
        "codex",
        "Codex",
        &["CODEX_THREAD_ID", "CODEX_SANDBOX", "CODEX_CI", "CODEX_SANDBOX_NETWORK_DISABLED"],
    ),
    ("cursor", "Cursor", &["CURSOR_AGENT", "CURSOR_TRACE_ID"]),
    ("gemini-cli", "Gemini CLI", &["GEMINI_CLI"]),
    ("opencode", "OpenCode", &["OPENCODE", "OPENCODE_BIN_PATH"]),
    ("copilot", "GitHub Copilot", &["COPILOT_AGENT_ACTION", "GITHUB_COPILOT_AGENT"]),
    ("windsurf", "Windsurf", &["WINDSURF_AGENT"]),
    ("aider", "Aider", &["AIDER_MODEL"]),
    ("amp", "Amp", &["AMP_THREAD_ID"]),
];

pub fn detect(explicit: Option<&str>, interactive: bool) -> DetectedAgent {
    if let Some(name) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return DetectedAgent {
            name: name.to_owned(),
            id: slug(name),
            version: None,
            source: "flag".to_owned(),
        };
    }
    if let Ok(name) = env::var("WHAGONS_AGENT") {
        let name = name.trim();
        if !name.is_empty() {
            return DetectedAgent {
                name: name.to_owned(),
                id: slug(name),
                version: None,
                source: "WHAGONS_AGENT".to_owned(),
            };
        }
    }
    if let Ok(raw) = env::var("AI_AGENT") {
        if let Some(agent) = parse_ai_agent(raw.trim()) {
            return agent;
        }
    }
    for (id, name, envs) in KNOWN_AGENTS {
        for var in *envs {
            if env::var(var).ok().is_some_and(|v| !v.trim().is_empty()) {
                return DetectedAgent {
                    name: (*name).to_owned(),
                    id: (*id).to_owned(),
                    version: None,
                    source: (*var).to_owned(),
                };
            }
        }
    }
    if env::var("CI").ok().is_some_and(|v| !v.is_empty())
        || env::var("GITHUB_ACTIONS").ok().is_some_and(|v| !v.is_empty())
    {
        return DetectedAgent {
            name: "CI".to_owned(),
            id: "ci".to_owned(),
            version: None,
            source: "CI".to_owned(),
        };
    }
    if interactive {
        return DetectedAgent {
            name: "Whagons CLI".to_owned(),
            id: "human".to_owned(),
            version: None,
            source: "terminal".to_owned(),
        };
    }
    DetectedAgent {
        name: "Agent".to_owned(),
        id: "agent".to_owned(),
        version: None,
        source: "default".to_owned(),
    }
}

fn parse_ai_agent(raw: &str) -> Option<DetectedAgent> {
    let mut parts = raw.split('_');
    let first = parts.next()?;
    let id = slug(first);
    if id.is_empty() {
        return None;
    }
    let version = parts
        .next()
        .filter(|v| looks_like_version(v))
        .map(|v| v.replace('-', "."));
    Some(DetectedAgent {
        name: display_name(&id),
        id,
        version,
        source: "AI_AGENT".to_owned(),
    })
}

fn display_name(id: &str) -> String {
    for (known_id, known_name, _) in KNOWN_AGENTS {
        if *known_id == id {
            return (*known_name).to_owned();
        }
    }
    id.split(['-', '_', '.'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn looks_like_version(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_digit()
        && chars.all(|c| c.is_ascii_digit() || c == '-' || c == '.')
}

fn slug(value: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in value.trim().to_lowercase().chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    out.trim_matches('-').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ai_agent_convention() {
        let agent = parse_ai_agent("claude-code_2-1-282_agent").unwrap();
        assert_eq!(agent.id, "claude-code");
        assert_eq!(agent.name, "Claude Code");
        assert_eq!(agent.version.as_deref(), Some("2.1.282"));
        assert_eq!(agent.label(), "Claude Code 2.1.282");
    }

    #[test]
    fn explicit_flag_wins() {
        let agent = detect(Some("My Agent"), true);
        assert_eq!(agent.name, "My Agent");
        assert_eq!(agent.id, "my-agent");
        assert_eq!(agent.source, "flag");
    }
}
