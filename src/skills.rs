//! Embedded engineering skills, quickstart guide, and local docs search.
//!
//! Skills are compiled directly into the `whagons-mcp` binary via `include_str!`
//! so any agent using a prebuilt binary gets up-to-date security, data-oriented,
//! migration, and PR workflow guidance even without a checkout of `whagons5-client`.

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillDoc {
    pub name: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub uri: &'static str,
    pub content: &'static str,
}

pub const SKILLS: &[SkillDoc] = &[
    SkillDoc {
        name: "security",
        title: "Vertical Security Contract",
        summary: "Live tenant permissions (never hardcoded), host boundary, zero secrets, scanner rules, and XSS/injection prevention.",
        uri: "whagons://skills/security",
        content: include_str!("../skills/security.md"),
    },
    SkillDoc {
        name: "data-oriented",
        title: "Data-Oriented Best Practices (Whagons Lite Principles)",
        summary: "Flat normalized records, O(1) indexed lookups instead of N+1 loops, low-allocation hot paths, bounded collections, and one-way module imports.",
        uri: "whagons://skills/data-oriented",
        content: include_str!("../skills/data-oriented.md"),
    },
    SkillDoc {
        name: "migrations",
        title: "Safe Vertical Data Migrations",
        summary: "Inspect first, dry-run by default, backup before destructive writes, deterministic keys, and prefix-protected target collections.",
        uri: "whagons://skills/migrations",
        content: include_str!("../skills/migrations.md"),
    },
    SkillDoc {
        name: "workflow",
        title: "Vertical PR & Agent Workflow",
        summary: "Branching, local checks, babysitting PRs to green, resolving AI Code Review threads via GraphQL, and handling Cloudflare vs staging backend lag.",
        uri: "whagons://skills/workflow",
        content: include_str!("../skills/workflow.md"),
    },
];

pub const VERTICAL_GUIDE: &str = r#"# Whagons Vertical Agent Quickstart

Welcome to `whagons-mcp` — the CLI and MCP server for building, configuring, and operating Whagons customer-vertical repositories (`whagons-vertical-*`).

## 1. Easy Login (no password sharing)

1. Check `auth_status`.
2. If not signed in, call `auth_start` (with optional `apiUrl` or `tenant` hint).
3. Hand the user the 8-letter code (`XXXX-XXXX`) and verification URL (`https://<tenant>.staging.whagons.com/cli/authorize?code=XXXX-XXXX`).
   They are already signed into Whagons in their browser as an admin—they just confirm the code and click **Approve**.
4. Call `auth_complete` to finish pairing and save the revocable credential locally (`~/.config/whagons/mcp-auth.json`, mode `0600`).
5. For isolated Cloudflare Workers stacks without `whagons-api-gateway`, configure a direct Gonvex session via `whagons-mcp auth login --gonvex-url wss://<worker>/ws --project <id> --tenant <tenant>` (or `GONVEX_URL` + `GONVEX_PROJECT_ID` + `GONVEX_TENANT` + `GONVEX_ACCESS_TOKEN` / `GONVEX_REFRESH_TOKEN`).

## 2. Read the built-in skills before making changes

Call `vertical_skill` with one of:
- `security` — host boundary, live permissions (never hardcoded), zero secrets, scanner rules
- `data-oriented` — Whagons Lite Data-Oriented Design principles for fast, clean, scalable vertical code
- `migrations` — dry-run-first migrations, snapshots, idempotent deterministic keys
- `workflow` — PR babysitting, resolving `AI Code Review` threads via GraphQL, CI gates

## 3. Live tenant configuration (NEVER hardcode permissions in code)

- Inspect live vertical settings & policies: `vertical_get_config`
- Update collection write policies live without a deploy: `vertical_set_collection_policies`
  - Prefer trailing-`*` prefix patterns (`"history-*"`, `"reportArchives-*"`, `"*"`) instead of hardcoding year lists (`2026`, `2027`, ...).
  - Exact matches override prefixes; longer prefixes override shorter ones.
- Inspect collections, counts, and sizes: `vertical_collection_stats`
- Read/write/migrate records safely: `vertical_list_records`, `vertical_upsert_record`, `vertical_remove_record`, `vertical_migrate_records` (defaults to `dryRun: true`)
- Verify your local vertical repository before opening a PR: `vertical_check_repo`
"#;

pub fn find_skill(name: &str) -> Option<&'static SkillDoc> {
    let needle = name.trim().to_ascii_lowercase();
    SKILLS
        .iter()
        .find(|s| s.name == needle || s.uri.eq_ignore_ascii_case(&needle))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocSearchHit {
    pub source: String,
    pub line: usize,
    pub snippet: String,
}

/// Searches embedded skills and (when present in the workspace) Whagons vertical docs.
pub fn search_docs(query: &str, repo_root: Option<&Path>, max_hits: usize) -> Vec<DocSearchHit> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let limit = max_hits.clamp(1, 50);
    let mut hits = Vec::new();

    // 1. Search embedded guide and skills first (always available in standalone binaries).
    collect_hits("whagons://guide", VERTICAL_GUIDE, &needle, limit, &mut hits);
    for skill in SKILLS {
        if hits.len() >= limit {
            break;
        }
        collect_hits(skill.uri, skill.content, &needle, limit, &mut hits);
    }

    // 2. Also search local repo docs if available.
    if let Some(root) = repo_root {
        for rel in [
            "apps/docs/content/docs/internal/customer-verticals.mdx",
            "packages/vertical-sdk/README.md",
            ".agents/skills/provision-vertical-client/SKILL.md",
            "AGENTS.md",
            ".agents/skills/whagons-vertical/SKILL.md",
        ] {
            if hits.len() >= limit {
                break;
            }
            let path = root.join(rel);
            if let Ok(content) = fs::read_to_string(&path) {
                collect_hits(rel, &content, &needle, limit, &mut hits);
            }
        }
    }

    hits
}

fn is_blocked_doc_component(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        ".ssh"
            | ".aws"
            | ".gnupg"
            | ".git"
            | ".env"
            | ".npmrc"
            | ".netrc"
            | "mcp-auth.json"
            | "config.json"
            | "pending-login.json"
    ) || lower.starts_with(".env.")
}

pub fn read_local_doc(repo_root: &Path, relative_path: &str) -> Result<String, String> {
    let rel = relative_path.trim();
    if rel.is_empty() {
        return Err("path must be a safe relative path inside the repository".to_owned());
    }
    let rel_path = Path::new(rel);
    if rel_path.is_absolute() {
        return Err("path must be a safe relative path inside the repository".to_owned());
    }
    for component in rel_path.components() {
        match component {
            Component::Normal(part) => {
                if is_blocked_doc_component(&part.to_string_lossy()) {
                    return Err("refusing to read sensitive or secret file via vertical_docs".to_owned());
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("path must be a safe relative path inside the repository".to_owned());
            }
        }
    }
    let full: PathBuf = repo_root.join(rel_path);
    let canonical_root = fs::canonicalize(repo_root).map_err(|e| e.to_string())?;
    let canonical_file = fs::canonicalize(&full).map_err(|e| format!("cannot open {rel}: {e}"))?;
    if !canonical_file.starts_with(&canonical_root) {
        return Err("path escapes repository root".to_owned());
    }
    if !canonical_file.is_file() {
        return Err("path must point to a regular file".to_owned());
    }
    if let Some(name) = canonical_file.file_name() {
        if is_blocked_doc_component(&name.to_string_lossy()) {
            return Err("refusing to read sensitive or secret file via vertical_docs".to_owned());
        }
    }
    fs::read_to_string(&canonical_file).map_err(|e| format!("failed to read {rel}: {e}"))
}

fn collect_hits(
    source: &str,
    content: &str,
    needle: &str,
    limit: usize,
    out: &mut Vec<DocSearchHit>,
) {
    for (idx, line) in content.lines().enumerate() {
        if out.len() >= limit {
            break;
        }
        if line.to_ascii_lowercase().contains(needle) {
            out.push(DocSearchHit {
                source: source.to_owned(),
                line: idx + 1,
                snippet: line.trim().chars().take(220).collect(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposes_all_four_core_skills() {
        let names: Vec<&str> = SKILLS.iter().map(|s| s.name).collect();
        assert_eq!(names, vec!["security", "data-oriented", "migrations", "workflow"]);
        assert!(find_skill("data-oriented").unwrap().content.contains("N+1"));
        assert!(find_skill("whagons://skills/security").is_some());
    }

    #[test]
    fn searches_embedded_skills_offline() {
        let hits = search_docs("resolveReviewThread", None, 10);
        assert!(!hits.is_empty());
        assert_eq!(hits[0].source, "whagons://skills/workflow");
    }
}
