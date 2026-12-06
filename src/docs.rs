//! Public Whagons documentation search/read and offline agent quickstart guide.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::{json, Value};

pub const DEFAULT_DOCS_URL: &str = "https://docs.staging.whagons.com";
const USER_AGENT: &str = concat!("whagons/", env!("CARGO_PKG_VERSION"));

pub const AGENT_GUIDE: &str = r#"# Using the whagons CLI and MCP as an agent

You act for a Whagons user. Every call runs with that user's permissions and
Whagons records it as "<agent> on behalf of <user>". Do only what the user
asked for.

## 1. Check the login

    whagons whoami --json

- Exit code 0: ready.
- Exit code 3: not logged in. Start a browser login the user approves:

      whagons auth login --no-wait --json

  Show the user the "verificationUriComplete" link and the "userCode". After
  they approve, run:

      whagons auth wait

  Or with an existing API key:
  printf '%s' "$KEY" | whagons auth login --with-token --tenant <tenant>

  Or against an isolated Cloudflare Workers Gonvex stack directly:
  printf '%s' "$PASSWORD" | whagons auth login --gonvex-url https://<worker>.workers.dev --project <id> --tenant <tenant> --email admin@example.com --password-stdin

## 2. Everyday tasks

    whagons tasks list --mine
    whagons tasks list --workspace "<name>" --status "<name>" --search "<text>"
    whagons tasks get 3465
    whagons tasks create --name "…" --workspace "<name>" [--priority …] [--assign me] [--due tomorrow]
    whagons tasks update 3465 --status "<status name>"
    whagons tasks comment 3465 "<text>"
    whagons tasks assign 3465 me
    whagons tasks logs 3465

A task is its board number (3465) or its id. Workspaces, statuses, priorities,
teams, spots, templates, tags and users accept an id or a name (accents and
case are ignored). "me" means the logged-in user.

Reference data: whagons workspaces | statuses | priorities | categories |
teams | users | spots | tags | templates | custom-fields.

## 3. Anything else the app can do

The function catalog has every query, mutation and action of the web app:

    whagons functions search <words>        # find candidates
    whagons functions describe <path>       # arguments, result, example
    whagons call <path> -a key=value -a other:='{"json":true}'
    whagons call <path> -d '{"json":"object"}'

Functions marked "destructive" need --yes; confirm with the user first.
Raw REST: whagons api GET tasks -Q assignedToMe=true.

## 4. Customer verticals & embedded skills

    whagons vertical check .
    whagons vertical config --plugin vertical-acme
    whagons vertical set-policies --plugin vertical-acme --collections '{"history-*":{"write":"managers"}}'
    whagons vertical stats --plugin vertical-acme
    whagons vertical migrate --plugin vertical-acme --source old --target new --operation copy
    whagons skill list
    whagons skill show data-oriented

## 5. MCP Server

Run `whagons mcp` (stdio JSON-RPC 2.0) to expose all tasks, reference data,
function catalog, docs, auth, vertical, and embedded skill tools to Claude
Code, Codex, Cursor, or any MCP client.

## 6. Exit codes

0 ok, 1 error, 2 usage, 3 not logged in or bad key, 4 forbidden,
5 not found, 6 invalid or conflict, 7 rate limited (retry later),
8 server or network, 9 CLI too old (run whagons update).
"#;

pub fn docs_base_url() -> String {
    std::env::var("WHAGONS_DOCS_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_DOCS_URL.to_owned())
}

pub async fn search_docs(
    docs_url: &str,
    query: &str,
    limit: usize,
) -> Result<Value, String> {
    let base = docs_url.trim_end_matches('/');
    let encoded: String = url::form_urlencoded::byte_serialize(query.trim().as_bytes()).collect();
    let endpoint = format!("{base}/api/search?query={encoded}");
    let http = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = http
        .get(&endpoint)
        .send()
        .await
        .map_err(|e| format!("failed to search docs at {endpoint}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("docs search returned HTTP {}", resp.status().as_u16()));
    }
    let results: Vec<Value> = resp
        .json()
        .await
        .map_err(|e| format!("unexpected docs search response: {e}"))?;

    let mut order: Vec<String> = Vec::new();
    let mut titles: HashMap<String, String> = HashMap::new();
    let mut snippets: HashMap<String, Vec<String>> = HashMap::new();

    for item in results {
        let Some(link) = item.get("url").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            continue;
        };
        let page = link.split('#').next().unwrap_or(link).to_owned();
        if !snippets.contains_key(&page) {
            if limit > 0 && order.len() >= limit {
                continue;
            }
            order.push(page.clone());
            snippets.insert(page.clone(), Vec::new());
        }
        let content = item
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if item.get("type").and_then(Value::as_str) == Some("page") {
            titles.insert(page, content);
        } else if !content.is_empty() {
            let title = titles.get(&page).map(String::as_str).unwrap_or("");
            if let Some(list) = snippets.get_mut(&page) {
                if list.len() < 3
                    && !list.contains(&content)
                    && !content.eq_ignore_ascii_case(title)
                {
                    list.push(content);
                }
            }
        }
    }

    let hits: Vec<Value> = order
        .into_iter()
        .map(|page| {
            let path = page.trim_start_matches("/docs/").to_owned();
            let title = titles
                .remove(&page)
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| path.clone());
            let page_snippets = snippets.remove(&page).unwrap_or_default();
            json!({
                "title": title,
                "path": path,
                "url": format!("{base}{page}"),
                "snippets": page_snippets,
            })
        })
        .collect();
    Ok(Value::Array(hits))
}

pub async fn read_doc(docs_url: &str, path: &str) -> Result<String, String> {
    let cleaned = path
        .trim()
        .trim_start_matches('/')
        .trim_start_matches("docs/")
        .trim_end_matches(".md")
        .trim_end_matches(".mdx");
    if cleaned.is_empty() || cleaned.contains("..") {
        return Err("invalid documentation path".to_owned());
    }
    let base = docs_url.trim_end_matches('/');
    let http = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;

    let candidates = [
        format!("{base}/docs/{cleaned}.md"),
        format!("{base}/docs/{cleaned}/index.md"),
        format!("{base}/llms.txt"),
    ];
    for url in &candidates[..2] {
        let resp = http.get(url).send().await;
        if let Ok(resp) = resp {
            if resp.status().is_success() {
                return resp.text().await.map_err(|e| e.to_string());
            }
        }
    }
    Err(format!(
        "documentation page '{cleaned}' not found at {base}/docs/{cleaned}.md"
    ))
}
