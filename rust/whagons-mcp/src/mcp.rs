//! JSON-RPC 2.0 MCP server over newline-delimited stdio.
//!
//! Exposes:
//! - `tools/list`, `tools/call` (auth, skills, docs, repo checks, live config, migrations, generic calls)
//! - `resources/list`, `resources/read` (embedded engineering skills + quickstart guide)
//! - `prompts/list`, `prompts/get` (reusable skill prompts for AI agents)

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::skills::{find_skill, SKILLS, VERTICAL_GUIDE};
use crate::tools::{execute_tool, tool_definitions, ToolContext};

const PROTOCOL_VERSION: &str = "2024-11-05";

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
        "initialize" => Ok(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {
                "tools": {},
                "resources": {},
                "prompts": {}
            },
            "serverInfo": {
                "name": "whagons-mcp",
                "version": env!("CARGO_PKG_VERSION")
            }
        })),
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
                Ok(data) => Ok(json!({
                    "content": [{
                        "type": "text",
                        "text": serde_json::to_string_pretty(&data).unwrap_or_else(|_| data.to_string())
                    }]
                })),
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
            let mut resources = vec![json!({
                "uri": "whagons://guide",
                "name": "Whagons Vertical Agent Quickstart",
                "description": "Quickstart guide for auth, live permissions, migrations, and skills.",
                "mimeType": "text/markdown"
            })];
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
            if uri == "whagons://guide" {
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
