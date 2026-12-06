//! JSON-RPC 2.0 MCP server over newline-delimited stdio.
//!
//! Exposes:
//! - `tools/list`, `tools/call` (tasks, reference data, function catalog, docs,
//!   browser auth, customer verticals, live config, migrations, embedded skills)
//! - `resources/list`, `resources/read` (agent quickstart + embedded engineering skills)
//! - `prompts/list`, `prompts/get` (reusable skill prompts for AI agents)

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::docs::AGENT_GUIDE;
use crate::skills::{find_skill, SKILLS, VERTICAL_GUIDE};
use crate::tools::{execute_tool, tool_definitions, ToolContext};

const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

const MCP_INSTRUCTIONS: &str = "Whagons tools act as the logged-in Whagons user, with that user's permissions; every change is recorded as this agent on behalf of the user. Prefer search_tasks/get_task/create_task/update_task/comment_on_task for tasks. For anything else, use search_functions, then describe_function, then call_function. Ask the user before destructive actions and pass confirm=true only after they agree. If not logged in, call auth_start and ask the user to approve the 8-letter code in Whagons, then call auth_complete. For customer verticals, use vertical_* tools and embedded skills.";

pub async fn run_stdio_server(ctx: &ToolContext) -> Result<(), std::io::Error> {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    run_io_server(ctx, stdin, stdout).await
}

pub async fn run_io_server<R, W>(
    ctx: &ToolContext,
    reader: R,
    mut writer: W,
) -> Result<(), std::io::Error>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    let mut lines = BufReader::new(reader).lines();
    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(trimmed) {
            Ok(msg) => handle_message(ctx, msg).await,
            Err(err) => Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": format!("Parse error: {err}") }
            })),
        };
        if let Some(reply) = response {
            let encoded = serde_json::to_string(&reply).unwrap_or_default();
            writer.write_all(encoded.as_bytes()).await?;
            writer.write_all(b"\n").await?;
            writer.flush().await?;
        }
    }
    Ok(())
}

pub async fn handle_message(ctx: &ToolContext, msg: Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

    // Notifications (no `id`) receive no response.
    let id = id?;

    let result = match method {
        "initialize" => {
            if let Some(name) = params
                .get("clientInfo")
                .and_then(|c| c.get("name"))
                .and_then(Value::as_str)
            {
                ctx.set_mcp_client_name(name);
            }
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("");
            let version = SUPPORTED_PROTOCOL_VERSIONS
                .iter()
                .copied()
                .find(|v| *v == requested)
                .unwrap_or(SUPPORTED_PROTOCOL_VERSIONS[0]);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": {},
                    "prompts": {}
                },
                "serverInfo": {
                    "name": "whagons",
                    "title": "Whagons",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "instructions": MCP_INSTRUCTIONS
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let tool_name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match execute_tool(ctx, tool_name, &arguments).await {
                Ok(data) => {
                    let mut text = serde_json::to_string_pretty(&data)
                        .unwrap_or_else(|_| data.to_string());
                    const MAX_BYTES: usize = 100_000;
                    if text.len() > MAX_BYTES {
                        let mut cut = MAX_BYTES;
                        while !text.is_char_boundary(cut) {
                            cut -= 1;
                        }
                        text.truncate(cut);
                        text.push_str("\n… (truncated; narrow the query or pass a smaller limit)");
                    }
                    Ok(json!({
                        "content": [{
                            "type": "text",
                            "text": text
                        }]
                    }))
                }
                Err(message) => Ok(json!({
                    "isError": true,
                    "content": [{
                        "type": "text",
                        "text": message
                    }]
                })),
            }
        }
        "resources/list" => {
            let mut resources = vec![
                json!({
                    "uri": "whagons://agent-guide",
                    "name": "Whagons CLI & MCP Agent Guide",
                    "description": "Concise workflow guide for tasks, functions, auth, and exit codes.",
                    "mimeType": "text/markdown"
                }),
                json!({
                    "uri": "whagons://guide",
                    "name": "Whagons Vertical Agent Quickstart",
                    "description": "Quickstart guide for vertical auth, live permissions, migrations, and skills.",
                    "mimeType": "text/markdown"
                }),
            ];
            for skill in SKILLS {
                resources.push(json!({
                    "uri": skill.uri,
                    "name": skill.title,
                    "description": skill.summary,
                    "mimeType": "text/markdown"
                }));
            }
            Ok(json!({ "resources": resources }))
        }
        "resources/read" => {
            let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
            if uri == "whagons://agent-guide" {
                Ok(json!({
                    "contents": [{
                        "uri": uri,
                        "mimeType": "text/markdown",
                        "text": AGENT_GUIDE
                    }]
                }))
            } else if uri == "whagons://guide" {
                Ok(json!({
                    "contents": [{
                        "uri": uri,
                        "mimeType": "text/markdown",
                        "text": VERTICAL_GUIDE
                    }]
                }))
            } else if let Some(skill) = find_skill(uri) {
                Ok(json!({
                    "contents": [{
                        "uri": skill.uri,
                        "mimeType": "text/markdown",
                        "text": skill.content
                    }]
                }))
            } else {
                Err((-32602, format!("Unknown resource URI '{uri}'")))
            }
        }
        "prompts/list" => {
            let prompts: Vec<Value> = SKILLS
                .iter()
                .map(|s| {
                    json!({
                        "name": format!("whagons-{}", s.name),
                        "description": s.summary,
                        "arguments": []
                    })
                })
                .collect();
            Ok(json!({ "prompts": prompts }))
        }
        "prompts/get" => {
            let prompt_name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let skill_name = prompt_name.strip_prefix("whagons-").unwrap_or(prompt_name);
            if let Some(skill) = find_skill(skill_name) {
                Ok(json!({
                    "description": skill.summary,
                    "messages": [{
                        "role": "user",
                        "content": {
                            "type": "text",
                            "text": skill.content
                        }
                    }]
                }))
            } else {
                Err((-32602, format!("Unknown prompt '{prompt_name}'")))
            }
        }
        other => Err((-32601, format!("Method not found: {other}"))),
    };

    Some(match result {
        Ok(res) => json!({ "jsonrpc": "2.0", "id": id, "result": res }),
        Err((code, message)) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": message }
        }),
    })
}
