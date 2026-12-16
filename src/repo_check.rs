//! Static checks for a local customer-vertical repository (`whagons-vertical-*`).
//!
//! Catches the most common agent mistakes before a PR is opened:
//! - Hardcoding `collections` write policies in `vertical.json` (permissions belong in live tenant config)
//! - Hardcoding year-bucket lists (e.g. `history-2026`, `history-2027`) instead of trailing-`*` prefixes
//! - Missing `AGENTS.md` or `.agents/skills/whagons-vertical/SKILL.md`
//! - Importing forbidden core host paths or leaking obvious API keys/secrets in source

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CheckFinding {
    pub severity: Severity,
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoCheckReport {
    pub ok: bool,
    pub repo_dir: String,
    pub manifest_path: Option<String>,
    pub findings: Vec<CheckFinding>,
}

/// Validates a vertical collection pattern (exact name or single trailing `*` prefix).
pub fn is_valid_collection_pattern(pattern: &str) -> bool {
    let trimmed = pattern.trim();
    if trimmed.is_empty() || trimmed.len() > 120 {
        return false;
    }
    if trimmed == "*" {
        return true;
    }
    if let Some(prefix) = trimmed.strip_suffix('*') {
        return !prefix.is_empty()
            && !prefix.contains('*')
            && prefix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'));
    }
    !trimmed.contains('*')
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
}

pub fn check_vertical_repo(repo_dir: &Path) -> RepoCheckReport {
    let mut findings = Vec::new();
    let repo_str = repo_dir.display().to_string();

    if !repo_dir.exists() || !repo_dir.is_dir() {
        findings.push(CheckFinding {
            severity: Severity::Error,
            code: "repo_not_found".to_owned(),
            message: format!("Directory does not exist: {repo_str}"),
            file: None,
        });
        return RepoCheckReport {
            ok: false,
            repo_dir: repo_str,
            manifest_path: None,
            findings,
        };
    }

    // 1. Check AGENTS.md and vertical skill presence.
    if !repo_dir.join("AGENTS.md").is_file() {
        findings.push(CheckFinding {
            severity: Severity::Warning,
            code: "missing_agents_md".to_owned(),
            message: "Missing AGENTS.md at repository root. Sync it from whagons-vertical-template.".to_owned(),
            file: Some("AGENTS.md".to_owned()),
        });
    }
    let skill_rel = ".agents/skills/whagons-vertical/SKILL.md";
    if !repo_dir.join(skill_rel).is_file() {
        findings.push(CheckFinding {
            severity: Severity::Warning,
            code: "missing_skill_md".to_owned(),
            message: "Missing .agents/skills/whagons-vertical/SKILL.md. Sync it from whagons-vertical-template.".to_owned(),
            file: Some(skill_rel.to_owned()),
        });
    }

    // 2. Locate and validate vertical.json manifest.
    let candidate_manifests = [
        repo_dir.join("vertical/vertical.json"),
        repo_dir.join("vertical.json"),
    ];
    let manifest_path = candidate_manifests.into_iter().find(|p| p.is_file());
    let manifest_rel = manifest_path
        .as_ref()
        .and_then(|p| p.strip_prefix(repo_dir).ok())
        .map(|p| p.display().to_string());

    if let Some(ref mpath) = manifest_path {
        check_manifest(mpath, manifest_rel.as_deref().unwrap_or("vertical.json"), &mut findings);
    } else {
        findings.push(CheckFinding {
            severity: Severity::Warning,
            code: "missing_vertical_manifest".to_owned(),
            message: "No vertical/vertical.json or vertical.json manifest found.".to_owned(),
            file: None,
        });
    }

    // 3. Scan source files under vertical/ or src/ for forbidden imports, secrets, and dangerous APIs.
    for dir_name in ["vertical", "src", "powerups"] {
        let dir = repo_dir.join(dir_name);
        if dir.is_dir() {
            scan_source_tree(repo_dir, &dir, &mut findings);
        }
    }

    let ok = !findings.iter().any(|f| f.severity == Severity::Error);
    RepoCheckReport {
        ok,
        repo_dir: repo_str,
        manifest_path: manifest_rel,
        findings,
    }
}

fn check_manifest(path: &Path, rel: &str, findings: &mut Vec<CheckFinding>) {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) => {
            findings.push(CheckFinding {
                severity: Severity::Error,
                code: "manifest_read_error".to_owned(),
                message: format!("Could not read {rel}: {err}"),
                file: Some(rel.to_owned()),
            });
            return;
        }
    };
    let parsed: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(err) => {
            findings.push(CheckFinding {
                severity: Severity::Error,
                code: "manifest_invalid_json".to_owned(),
                message: format!("{rel} is not valid JSON: {err}"),
                file: Some(rel.to_owned()),
            });
            return;
        }
    };
    let Some(obj) = parsed.as_object() else {
        findings.push(CheckFinding {
            severity: Severity::Error,
            code: "manifest_not_object".to_owned(),
            message: format!("{rel} must be a JSON object."),
            file: Some(rel.to_owned()),
        });
        return;
    };

    if let Some(slug) = obj.get("slug").and_then(Value::as_str) {
        if !slug.starts_with("vertical-") && !slug.starts_with("powerup-") {
            findings.push(CheckFinding {
                severity: Severity::Error,
                code: "invalid_slug".to_owned(),
                message: format!("Manifest slug '{slug}' must start with 'vertical-' or 'powerup-'."),
                file: Some(rel.to_owned()),
            });
        }
    }

    if let Some(collections) = obj.get("collections") {
        if let Some(map) = collections.as_object() {
            if !map.is_empty() {
                findings.push(CheckFinding {
                    severity: Severity::Warning,
                    code: "permissions_in_manifest".to_owned(),
                    message: "Collection write policies are declared in vertical.json. Permissions are live tenant configuration—manage them via `vertical_set_collection_policies` (using prefix patterns like `history-*`) instead of hardcoding them in code.".to_owned(),
                    file: Some(rel.to_owned()),
                });
            }
            let mut year_buckets = Vec::new();
            for (name, policy) in map {
                if !is_valid_collection_pattern(name) {
                    findings.push(CheckFinding {
                        severity: Severity::Error,
                        code: "invalid_collection_pattern".to_owned(),
                        message: format!("Invalid collection pattern '{name}' in {rel}. Use an exact name or a single trailing '*' prefix."),
                        file: Some(rel.to_owned()),
                    });
                }
                if looks_like_year_bucket(name) {
                    year_buckets.push(name.as_str());
                }
                if let Some(policy_obj) = policy.as_object() {
                    if policy_obj.keys().any(|k| k != "write" && k != "read") {
                        findings.push(CheckFinding {
                            severity: Severity::Error,
                            code: "invalid_collection_policy".to_owned(),
                            message: format!("Collection '{name}' policy only accepts 'write' and optional 'read' fields."),
                            file: Some(rel.to_owned()),
                        });
                    }
                    let write = policy_obj.get("write").and_then(Value::as_str);
                    if let Some(write) = write {
                        if !matches!(write, "members" | "managers" | "scoped" | "create-once") {
                            findings.push(CheckFinding {
                                severity: Severity::Error,
                                code: "invalid_write_policy".to_owned(),
                                message: format!("Collection '{name}' has invalid write policy '{write}' (expected 'members', 'managers', 'scoped', or 'create-once')."),
                                file: Some(rel.to_owned()),
                            });
                        }
                    }
                    if let Some(read_val) = policy_obj.get("read") {
                        match read_val.as_str() {
                            Some(read) if matches!(read, "tenant" | "managers" | "scoped") => {
                                if read == "managers" && write != Some("managers") {
                                    findings.push(CheckFinding {
                                        severity: Severity::Error,
                                        code: "invalid_read_policy".to_owned(),
                                        message: format!("Collection '{name}' with read 'managers' must use write 'managers'."),
                                        file: Some(rel.to_owned()),
                                    });
                                } else if read == "scoped" && write == Some("members") {
                                    findings.push(CheckFinding {
                                        severity: Severity::Error,
                                        code: "invalid_read_policy".to_owned(),
                                        message: format!("Collection '{name}' with read 'scoped' must use write 'scoped', 'create-once', or 'managers'."),
                                        file: Some(rel.to_owned()),
                                    });
                                }
                            }
                            _ => {
                                findings.push(CheckFinding {
                                    severity: Severity::Error,
                                    code: "invalid_read_policy".to_owned(),
                                    message: format!("Collection '{name}' has invalid read policy (expected 'tenant', 'managers', or 'scoped')."),
                                    file: Some(rel.to_owned()),
                                });
                            }
                        }
                    }
                }
            }
            if year_buckets.len() >= 2 {
                findings.push(CheckFinding {
                    severity: Severity::Warning,
                    code: "hardcoded_year_collections".to_owned(),
                    message: format!(
                        "Found hardcoded year-scoped collections ({}). Replace them with trailing-'*' prefix policies (e.g. `history-*`) via `vertical_set_collection_policies`.",
                        year_buckets.join(", ")
                    ),
                    file: Some(rel.to_owned()),
                });
            }
        } else {
            findings.push(CheckFinding {
                severity: Severity::Error,
                code: "invalid_collections_field".to_owned(),
                message: "Manifest `collections` field must be an object.".to_owned(),
                file: Some(rel.to_owned()),
            });
        }
    }
}

fn looks_like_year_bucket(name: &str) -> bool {
    if name.len() < 6 {
        return false;
    }
    let bytes = name.as_bytes();
    let tail = &bytes[bytes.len() - 4..];
    let sep = bytes[bytes.len() - 5];
    (sep == b'-' || sep == b'_')
        && tail.iter().all(u8::is_ascii_digit)
        && (tail.starts_with(b"20") || tail.starts_with(b"19"))
}

fn scan_source_tree(repo_root: &Path, dir: &Path, findings: &mut Vec<CheckFinding>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path: PathBuf = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if matches!(
            name_str.as_ref(),
            "node_modules" | "dist" | "build" | ".git" | "target" | "coverage"
        ) {
            continue;
        }
        if path.is_dir() {
            scan_source_tree(repo_root, &path, findings);
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !matches!(ext, "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs") {
            continue;
        }
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        let rel = path
            .strip_prefix(repo_root)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| path.display().to_string());

        if content.contains("whg_live_") {
            findings.push(CheckFinding {
                severity: Severity::Error,
                code: "embedded_api_key".to_owned(),
                message: "Found a `whg_live_` API key literal in source code. Never commit secrets.".to_owned(),
                file: Some(rel.clone()),
            });
        }
        if content.contains("gvx_svc_") || content.contains("gvx_session_") {
            findings.push(CheckFinding {
                severity: Severity::Error,
                code: "embedded_gonvex_token".to_owned(),
                message: "Found a Gonvex credential literal (`gvx_svc_` / `gvx_session_`) in source code.".to_owned(),
                file: Some(rel.clone()),
            });
        }
        if content.contains("@gonvex/client") || content.contains("@gonvex/react") || content.contains("gonvex/_generated") {
            findings.push(CheckFinding {
                severity: Severity::Error,
                code: "forbidden_host_import".to_owned(),
                message: "Vertical bundles must import only `@whagons/vertical-sdk`, never `@gonvex/*` or `gonvex/_generated`.".to_owned(),
                file: Some(rel.clone()),
            });
        }
        if content.contains("dangerouslySetInnerHTML") || content.contains("eval(") || content.contains("new Function(") {
            findings.push(CheckFinding {
                severity: Severity::Warning,
                code: "dangerous_dom_or_eval".to_owned(),
                message: "Found `dangerouslySetInnerHTML`, `eval(`, or `new Function(`. Avoid dynamic code execution and unsanitized HTML injection.".to_owned(),
                file: Some(rel),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_collection_patterns() {
        assert!(is_valid_collection_pattern("*"));
        assert!(is_valid_collection_pattern("history-*"));
        assert!(is_valid_collection_pattern("projects"));
        assert!(is_valid_collection_pattern("archive_2026"));
        assert!(!is_valid_collection_pattern(""));
        assert!(!is_valid_collection_pattern("a*b"));
        assert!(!is_valid_collection_pattern("a**"));
        assert!(!is_valid_collection_pattern("bad space"));
    }

    #[test]
    fn flags_hardcoded_years_and_secrets() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("vertical/src")).unwrap();
        fs::write(
            dir.path().join("vertical/vertical.json"),
            r#"{"slug":"vertical-acme","collections":{"history-2026":{"write":"managers"},"history-2027":{"write":"managers"}}}"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("vertical/src/bad.ts"),
            r#"import { x } from '@gonvex/client'; export const k = "whg_live_secret123";"#,
        )
        .unwrap();

        let report = check_vertical_repo(dir.path());
        assert!(!report.ok);
        let codes: Vec<&str> = report.findings.iter().map(|f| f.code.as_str()).collect();
        assert!(codes.contains(&"permissions_in_manifest"));
        assert!(codes.contains(&"hardcoded_year_collections"));
        assert!(codes.contains(&"embedded_api_key"));
        assert!(codes.contains(&"forbidden_host_import"));
    }

    #[test]
    fn validates_scoped_and_read_policies_in_manifest() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("vertical")).unwrap();
        fs::write(
            dir.path().join("vertical/vertical.json"),
            r#"{"slug":"vertical-acme","collections":{"timesheets-*":{"write":"scoped","read":"scoped"},"frozen-*":{"write":"create-once","read":"scoped"},"submissions-*":{"write":"create-once"},"assignments-*":{"write":"managers","read":"scoped"},"private":{"write":"managers","read":"managers"}}}"#,
        )
        .unwrap();
        let valid = check_vertical_repo(dir.path());
        let valid_errors: Vec<&str> = valid
            .findings
            .iter()
            .filter(|f| matches!(f.severity, Severity::Error))
            .map(|f| f.code.as_str())
            .collect();
        assert!(valid_errors.is_empty(), "unexpected errors: {valid_errors:?}");

        fs::write(
            dir.path().join("vertical/vertical.json"),
            r#"{"slug":"vertical-acme","collections":{"bad1":{"write":"members","read":"scoped"},"bad2":{"write":"scoped","read":"managers"},"bad3":{"write":"create-once","read":"managers"}}}"#,
        )
        .unwrap();
        let invalid = check_vertical_repo(dir.path());
        assert!(!invalid.ok);
        let invalid_codes: Vec<&str> = invalid.findings.iter().map(|f| f.code.as_str()).collect();
        assert!(invalid_codes.contains(&"invalid_read_policy"));
    }
}
