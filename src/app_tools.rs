//! Everyday Whagons app MCP tool definitions and handlers:
//! `whoami`, `search_tasks`, `get_task`, `create_task`, `update_task`,
//! `comment_on_task`, `list_comments`, `assign_task`, `task_history`,
//! `list_reference_data`, `search_functions`, `describe_function`,
//! `call_function`, `search_docs`, `read_doc`.

use reqwest::Method;
use serde_json::{json, Map, Value};

use crate::config::{AuthProfile, ProfileAuth};
use crate::docs::{docs_base_url, read_doc, search_docs};
use crate::refs::{fold, get_task, parse_when, resolve_task_id, value_text, Resolver};
use crate::tools::ToolContext;
use crate::transport::gateway::GatewayClient;

pub fn app_tool_definitions() -> Vec<Value> {
    let read_only = json!({ "readOnlyHint": true, "openWorldHint": false });
    let write_safe = json!({ "readOnlyHint": false, "destructiveHint": false, "openWorldHint": false });
    let task_ref = json!({
        "type": "string",
        "description": "Task id (preferred when changing a task: taskId from create_task, _id from search_tasks) or board number (e.g. 3465)."
    });

    vec![
        json!({
            "name": "whoami",
            "title": "Who am I",
            "description": "Show the authenticated Whagons user, tenant, scopes, and agent label this server acts as.",
            "annotations": read_only,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "profile": { "type": "string", "description": "Optional saved profile name." }
                }
            }
        }),
        json!({
            "name": "search_tasks",
            "title": "Search tasks",
            "description": "List tasks the user can see. Filters accept ids or names (accent and case insensitive). Returns task objects with ids; use get_task for one task.",
            "annotations": read_only,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "search": { "type": "string", "description": "Text to search; '3465 $or 3466' matches several numbers." },
                    "workspace": { "type": "string", "description": "Workspace id or name." },
                    "status": { "type": "string", "description": "Status id or name." },
                    "priority": { "type": "string", "description": "Priority id or name." },
                    "category": { "type": "string", "description": "Category id or name." },
                    "assignedTo": { "type": "string", "description": "User id, name, email, or 'me'." },
                    "mine": { "type": "boolean", "description": "Only tasks assigned to the logged-in user." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500, "description": "Maximum tasks (1-500, default 50)." },
                    "profile": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "get_task",
            "title": "Get task",
            "description": "Get one task by board number (e.g. 3465) or task id.",
            "annotations": read_only,
            "inputSchema": {
                "type": "object",
                "required": ["task"],
                "properties": {
                    "task": task_ref,
                    "profile": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "create_task",
            "title": "Create task",
            "description": "Create a task as the user. References accept ids or names.",
            "annotations": write_safe,
            "inputSchema": {
                "type": "object",
                "required": ["name", "workspace"],
                "properties": {
                    "name": { "type": "string", "description": "Task name." },
                    "workspace": { "type": "string", "description": "Workspace id or name." },
                    "description": { "type": "string", "description": "Description." },
                    "category": { "type": "string", "description": "Category id or name." },
                    "priority": { "type": "string", "description": "Priority id or name." },
                    "team": { "type": "string", "description": "Team id or name." },
                    "spot": { "type": "string", "description": "Spot (location) id or name." },
                    "template": { "type": "string", "description": "Template id or name." },
                    "due": { "type": "string", "description": "Due date: 2026-10-01, '2026-10-01 14:30', tomorrow, +3d." },
                    "start": { "type": "string", "description": "Start date, same formats as due." },
                    "assign": { "type": "array", "items": { "type": "string" }, "description": "Assignees: ids, names, emails, or 'me'." },
                    "tags": { "type": "array", "items": { "type": "string" }, "description": "Tag ids or names." },
                    "profile": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "update_task",
            "title": "Update task",
            "description": "Change a task's name, description, status, priority, team, spot, category, or dates.",
            "annotations": write_safe,
            "inputSchema": {
                "type": "object",
                "required": ["task"],
                "properties": {
                    "task": task_ref,
                    "name": { "type": "string", "description": "New name." },
                    "description": { "type": "string", "description": "New description." },
                    "status": { "type": "string", "description": "Status id or name." },
                    "priority": { "type": "string", "description": "Priority id or name." },
                    "team": { "type": "string", "description": "Team id or name." },
                    "spot": { "type": "string", "description": "Spot id or name." },
                    "category": { "type": "string", "description": "Category id or name." },
                    "due": { "type": "string", "description": "Due date." },
                    "start": { "type": "string", "description": "Start date." },
                    "profile": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "comment_on_task",
            "title": "Comment on task",
            "description": "Add a comment to a task. Whagons shows it as written by this agent on behalf of the user.",
            "annotations": write_safe,
            "inputSchema": {
                "type": "object",
                "required": ["task", "text"],
                "properties": {
                    "task": task_ref,
                    "text": { "type": "string", "description": "Comment text." },
                    "profile": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "list_comments",
            "title": "List comments",
            "description": "List a task's comments.",
            "annotations": read_only,
            "inputSchema": {
                "type": "object",
                "required": ["task"],
                "properties": {
                    "task": task_ref,
                    "profile": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "assign_task",
            "title": "Assign task",
            "description": "Assign or unassign users on a task.",
            "annotations": write_safe,
            "inputSchema": {
                "type": "object",
                "required": ["task", "users"],
                "properties": {
                    "task": task_ref,
                    "users": { "type": "array", "items": { "type": "string" }, "description": "User ids, names, emails, or 'me'." },
                    "remove": { "type": "boolean", "description": "Unassign instead of assign." },
                    "replace": { "type": "boolean", "description": "Replace all assignees with these users." },
                    "profile": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "task_history",
            "title": "Task history",
            "description": "Show who changed what on a task, including agent actions.",
            "annotations": read_only,
            "inputSchema": {
                "type": "object",
                "required": ["task"],
                "properties": {
                    "task": task_ref,
                    "profile": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "list_reference_data",
            "title": "List reference data",
            "description": "List workspaces, statuses, priorities, categories, teams, users, spots, tags, templates, or custom fields (ids and names).",
            "annotations": read_only,
            "inputSchema": {
                "type": "object",
                "required": ["kind"],
                "properties": {
                    "kind": {
                        "type": "string",
                        "enum": ["workspaces", "statuses", "priorities", "categories", "teams", "users", "spots", "tags", "templates", "custom-fields"]
                    },
                    "search": { "type": "string", "description": "Only rows whose name contains this text." },
                    "category": { "type": "string", "description": "Category id or name (statuses, priorities, templates, custom-fields)." },
                    "workspace": { "type": "string", "description": "Workspace id or name (categories, templates)." },
                    "profile": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "search_functions",
            "title": "Search functions",
            "description": "Search the catalog of every Whagons function (queries, mutations, actions) the user can run. Use describe_function next.",
            "annotations": read_only,
            "inputSchema": {
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string", "description": "Words to find in path, description, or tags." },
                    "kind": { "type": "string", "enum": ["query", "mutation", "action"] },
                    "profile": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "describe_function",
            "title": "Describe function",
            "description": "Show a function's arguments, result schema, and whether it is destructive.",
            "annotations": read_only,
            "inputSchema": {
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "description": "Function path, e.g. tasks.updateByNumericId." },
                    "profile": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "call_function",
            "title": "Call function",
            "description": "Run any Whagons function as the user. Destructive functions need confirm=true, after the user agreed.",
            "annotations": { "readOnlyHint": false, "destructiveHint": true, "openWorldHint": false },
            "inputSchema": {
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "description": "Function path from search_functions." },
                    "args": { "type": "object", "description": "Arguments object (see describe_function)." },
                    "confirm": { "type": "boolean", "description": "Required for destructive functions; set only after the user confirmed." },
                    "profile": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "search_docs",
            "title": "Search docs",
            "description": "Search the official Whagons documentation.",
            "annotations": { "readOnlyHint": true, "openWorldHint": true },
            "inputSchema": {
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string", "description": "Search words." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 30, "description": "Maximum results (default 10)." }
                }
            }
        }),
        json!({
            "name": "read_doc",
            "title": "Read doc",
            "description": "Read a Whagons documentation page as Markdown, e.g. external-api/tasks or cli/authentication.",
            "annotations": { "readOnlyHint": true, "openWorldHint": true },
            "inputSchema": {
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "description": "Page path from search_docs." }
                }
            }
        }),
    ]
}

pub async fn try_execute_app_tool(
    ctx: &ToolContext,
    name: &str,
    args: &Value,
) -> Option<Result<Value, String>> {
    match name {
        "whoami" => Some(handle_whoami(ctx, args).await),
        "search_tasks" => Some(handle_search_tasks(ctx, args).await),
        "get_task" => Some(handle_get_task(ctx, args).await),
        "create_task" => Some(handle_create_task(ctx, args).await),
        "update_task" => Some(handle_update_task(ctx, args).await),
        "comment_on_task" => Some(handle_comment_on_task(ctx, args).await),
        "list_comments" => Some(handle_list_comments(ctx, args).await),
        "assign_task" => Some(handle_assign_task(ctx, args).await),
        "task_history" => Some(handle_task_history(ctx, args).await),
        "list_reference_data" => Some(handle_list_reference_data(ctx, args).await),
        "search_functions" => Some(handle_search_functions(ctx, args).await),
        "describe_function" => Some(handle_describe_function(ctx, args).await),
        "call_function" => Some(handle_call_function(ctx, args).await),
        "search_docs" => Some(handle_search_docs(args).await),
        "read_doc" => Some(handle_read_doc(args).await),
        _ => None,
    }
}

pub fn gateway_from_profile(
    ctx: &ToolContext,
    profile: &AuthProfile,
) -> Result<(GatewayClient, String, String), String> {
    match &profile.auth {
        ProfileAuth::Gateway {
            api_url,
            api_key,
            tenant_id,
            ..
        } => {
            let client = GatewayClient::new(api_url.clone(), ctx.agent_label())
                .map_err(|e| e.to_string())?;
            Ok((client, api_key.clone(), tenant_id.clone()))
        }
        ProfileAuth::GonvexDirect { .. } => Err(
            "this tool requires a Gateway API profile (`whagons auth login`); for direct Cloudflare Gonvex stacks use `whagons_call` or `vertical_*` tools"
                .to_owned(),
        ),
    }
}

async fn handle_whoami(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let agent = ctx.agent_label().unwrap_or_else(|| "Whagons CLI".to_owned());
    match &profile.auth {
        ProfileAuth::Gateway {
            api_url,
            api_key,
            tenant_id,
            ..
        } => {
            let client = GatewayClient::new(api_url.clone(), Some(agent.clone()))
                .map_err(|e| e.to_string())?;
            let ident = client
                .identity(api_key, tenant_id)
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "verified": true,
                "mode": "gateway",
                "profile": profile.name,
                "apiUrl": api_url,
                "agent": agent,
                "identity": ident,
            }))
        }
        ProfileAuth::GonvexDirect { .. } => Ok(json!({
            "verified": true,
            "mode": "gonvex_direct",
            "profile": profile.redacted_summary(),
            "agent": agent,
        })),
    }
}

async fn handle_search_tasks(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;
    let mut resolver = Resolver::new(&client, &api_key, &tenant_id);
    let mut query: Vec<(String, String)> = Vec::new();

    if let Some(ws) = arg_str(args, "workspace") {
        let id = resolver.resolve("workspace", ws, &[]).await?;
        query.push(("workspaceId".to_owned(), id));
    }
    let mut cat_scope: Vec<(String, String)> = Vec::new();
    if let Some(cat) = arg_str(args, "category") {
        let id = resolver.resolve("category", cat, &[]).await?;
        query.push(("categoryId".to_owned(), id.clone()));
        cat_scope.push(("categoryId".to_owned(), id));
    }
    if let Some(st) = arg_str(args, "status") {
        let id = resolver.resolve("status", st, &cat_scope).await?;
        query.push(("statusId".to_owned(), id));
    }
    if let Some(pr) = arg_str(args, "priority") {
        let id = resolver.resolve("priority", pr, &cat_scope).await?;
        query.push(("priorityId".to_owned(), id));
    }
    if let Some(user) = arg_str(args, "assignedTo") {
        let id = resolver.resolve("user", user, &[]).await?;
        query.push(("assignedTo".to_owned(), id));
    }
    if args.get("mine").and_then(Value::as_bool) == Some(true) {
        query.push(("assignedToMe".to_owned(), "true".to_owned()));
    }
    if let Some(search) = arg_str(args, "search") {
        query.push(("search".to_owned(), search.to_owned()));
    }
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(50)
        .clamp(1, 500);
    query.push(("limit".to_owned(), limit.to_string()));

    client
        .get_json(&api_key, &tenant_id, "/api/v1/tasks", &query)
        .await
        .map_err(|e| e.to_string())
}

async fn handle_get_task(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;
    let task_ref = require_str(args, "task")?;
    get_task(&client, &api_key, &tenant_id, task_ref).await
}

async fn handle_create_task(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;
    let mut resolver = Resolver::new(&client, &api_key, &tenant_id);

    let name = require_str(args, "name")?;
    let workspace = require_str(args, "workspace")?;
    let workspace_id = resolver.resolve("workspace", workspace, &[]).await?;

    let mut body = Map::new();
    body.insert("name".to_owned(), json!(name));
    body.insert("workspaceId".to_owned(), json!(workspace_id));
    if let Some(desc) = arg_str(args, "description") {
        body.insert("description".to_owned(), json!(desc));
    }
    let mut cat_scope: Vec<(String, String)> = Vec::new();
    if let Some(cat) = arg_str(args, "category") {
        let id = resolver.resolve("category", cat, &[]).await?;
        body.insert("categoryId".to_owned(), json!(id.clone()));
        cat_scope.push(("categoryId".to_owned(), id));
    }
    if let Some(pr) = arg_str(args, "priority") {
        let id = resolver.resolve("priority", pr, &cat_scope).await?;
        body.insert("priorityId".to_owned(), json!(id));
    }
    if let Some(team) = arg_str(args, "team") {
        let id = resolver.resolve("team", team, &[]).await?;
        body.insert("teamId".to_owned(), json!(id));
    }
    if let Some(spot) = arg_str(args, "spot") {
        let id = resolver.resolve("spot", spot, &[]).await?;
        body.insert("spotId".to_owned(), json!(id));
    }
    if let Some(tpl) = arg_str(args, "template") {
        let id = resolver.resolve("template", tpl, &[]).await?;
        body.insert("templateId".to_owned(), json!(id));
    }
    if let Some(due) = arg_str(args, "due") {
        body.insert("dueDate".to_owned(), json!(parse_when(due)?));
    }
    if let Some(start) = arg_str(args, "start") {
        body.insert("startDate".to_owned(), json!(parse_when(start)?));
    }
    let assignees = string_list(args, "assign");
    if !assignees.is_empty() {
        let ids = resolver.resolve_many("user", &assignees, &[]).await?;
        body.insert("userIds".to_owned(), json!(ids));
    }
    let tags = string_list(args, "tags");
    if !tags.is_empty() {
        let ids = resolver.resolve_many("tag", &tags, &[]).await?;
        body.insert("tagIds".to_owned(), json!(ids));
    }

    client
        .send_json(
            &api_key,
            &tenant_id,
            Method::POST,
            "/api/v1/tasks",
            &[],
            Some(&Value::Object(body)),
        )
        .await
        .map_err(|e| e.to_string())
}

async fn handle_update_task(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;
    let task_ref = require_str(args, "task")?;
    let task = get_task(&client, &api_key, &tenant_id, task_ref).await?;
    let task_id = value_text(task.get("_id"));
    let existing_cat = value_text(task.get("categoryId"));

    let mut resolver = Resolver::new(&client, &api_key, &tenant_id);
    let mut updates = Map::new();
    if let Some(name) = arg_str(args, "name") {
        updates.insert("name".to_owned(), json!(name));
    }
    if let Some(desc) = args.get("description").and_then(Value::as_str) {
        updates.insert("description".to_owned(), json!(desc));
    }
    let mut cat_id = existing_cat;
    if let Some(cat) = arg_str(args, "category") {
        let id = resolver.resolve("category", cat, &[]).await?;
        updates.insert("categoryId".to_owned(), json!(id.clone()));
        cat_id = id;
    }
    let cat_scope: Vec<(String, String)> = if cat_id.is_empty() {
        Vec::new()
    } else {
        vec![("categoryId".to_owned(), cat_id)]
    };
    if let Some(st) = arg_str(args, "status") {
        let id = resolver.resolve("status", st, &cat_scope).await?;
        updates.insert("statusId".to_owned(), json!(id));
    }
    if let Some(pr) = arg_str(args, "priority") {
        let id = resolver.resolve("priority", pr, &cat_scope).await?;
        updates.insert("priorityId".to_owned(), json!(id));
    }
    if let Some(team) = arg_str(args, "team") {
        let id = resolver.resolve("team", team, &[]).await?;
        updates.insert("teamId".to_owned(), json!(id));
    }
    if let Some(spot) = arg_str(args, "spot") {
        let id = resolver.resolve("spot", spot, &[]).await?;
        updates.insert("spotId".to_owned(), json!(id));
    }
    if let Some(due) = arg_str(args, "due") {
        updates.insert("dueDate".to_owned(), json!(parse_when(due)?));
    }
    if let Some(start) = arg_str(args, "start") {
        updates.insert("startDate".to_owned(), json!(parse_when(start)?));
    }
    if updates.is_empty() {
        return Err("nothing to update; supply at least one field".to_owned());
    }

    client
        .send_json(
            &api_key,
            &tenant_id,
            Method::PATCH,
            "/api/v1/tasks",
            &[],
            Some(&json!({ "taskId": task_id, "updates": updates })),
        )
        .await
        .map_err(|e| e.to_string())
}

async fn handle_comment_on_task(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;
    let task_ref = require_str(args, "task")?;
    let note = require_str(args, "text")?;
    let task_id = resolve_task_id(&client, &api_key, &tenant_id, task_ref).await?;
    client
        .send_json(
            &api_key,
            &tenant_id,
            Method::POST,
            "/api/v1/task-comments",
            &[],
            Some(&json!({ "taskId": task_id, "note": note })),
        )
        .await
        .map_err(|e| e.to_string())
}

async fn handle_list_comments(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;
    let task_ref = require_str(args, "task")?;
    let task_id = resolve_task_id(&client, &api_key, &tenant_id, task_ref).await?;
    let rows = client
        .paginate(
            &api_key,
            &tenant_id,
            "/api/v1/task-comments",
            &[("taskId".to_owned(), task_id)],
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(Value::Array(rows))
}

async fn handle_assign_task(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;
    let task_ref = require_str(args, "task")?;
    let users = string_list(args, "users");
    if users.is_empty() {
        return Err("users is required".to_owned());
    }
    let remove = args.get("remove").and_then(Value::as_bool) == Some(true);
    let replace = args.get("replace").and_then(Value::as_bool) == Some(true);
    if remove && replace {
        return Err("remove and replace cannot both be true".to_owned());
    }
    let task_id = resolve_task_id(&client, &api_key, &tenant_id, task_ref).await?;
    let mut resolver = Resolver::new(&client, &api_key, &tenant_id);
    let user_ids = resolver.resolve_many("user", &users, &[]).await?;
    let mode = if remove {
        "remove"
    } else if replace {
        "set"
    } else {
        "add"
    };
    client
        .send_json(
            &api_key,
            &tenant_id,
            Method::POST,
            "/api/v1/task-assignments",
            &[],
            Some(&json!({ "taskId": task_id, "mode": mode, "userIds": user_ids })),
        )
        .await
        .map_err(|e| e.to_string())
}

async fn handle_task_history(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;
    let task_ref = require_str(args, "task")?;
    let task_id = resolve_task_id(&client, &api_key, &tenant_id, task_ref).await?;
    let rows = client
        .paginate(
            &api_key,
            &tenant_id,
            "/api/v1/task-logs",
            &[("taskId".to_owned(), task_id)],
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(Value::Array(rows))
}

async fn handle_list_reference_data(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;
    let kind = require_str(args, "kind")?;
    let valid = [
        "workspaces",
        "statuses",
        "priorities",
        "categories",
        "teams",
        "users",
        "spots",
        "tags",
        "templates",
        "custom-fields",
    ];
    if !valid.contains(&kind) {
        return Err(format!(
            "invalid kind '{kind}'; expected one of: {}",
            valid.join(", ")
        ));
    }

    let mut resolver = Resolver::new(&client, &api_key, &tenant_id);
    let mut query = vec![("limit".to_owned(), "500".to_owned())];
    if let Some(cat) = arg_str(args, "category") {
        if matches!(kind, "statuses" | "priorities" | "templates" | "custom-fields") {
            let id = resolver.resolve("category", cat, &[]).await?;
            query.push(("categoryId".to_owned(), id));
        }
    }
    if let Some(ws) = arg_str(args, "workspace") {
        if matches!(kind, "categories" | "templates") {
            let id = resolver.resolve("workspace", ws, &[]).await?;
            query.push(("workspaceId".to_owned(), id));
        }
    }

    let path = format!("/api/v1/{kind}");
    let mut rows = client
        .paginate(&api_key, &tenant_id, &path, &query)
        .await
        .map_err(|e| e.to_string())?;
    if rows.len() > 500 {
        rows.truncate(500);
    }
    if let Some(search) = arg_str(args, "search") {
        let needle = fold(search);
        rows.retain(|r| {
            ["name", "email", "apodo", "slug"]
                .iter()
                .any(|f| fold(&value_text(r.get(*f))).contains(&needle))
        });
    }
    Ok(Value::Array(rows))
}

async fn handle_search_functions(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;
    let query = require_str(args, "query")?;
    let kind = arg_str(args, "kind");
    let list = client
        .list_functions(&api_key, &tenant_id, Some(query), kind, false)
        .await
        .map_err(|e| e.to_string())?;
    Ok(Value::Array(list))
}

async fn handle_describe_function(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;
    let path = require_str(args, "path")?;
    client
        .get_function(&api_key, &tenant_id, path)
        .await
        .map_err(|e| e.to_string())
}

async fn handle_call_function(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;
    let path = require_str(args, "path")?;
    let confirm = args.get("confirm").and_then(Value::as_bool) == Some(true);

    // Enforce destructive confirmation guard before invoking destructive functions.
    if !confirm {
        if let Ok(meta) = client.get_function(&api_key, &tenant_id, path).await {
            if meta.get("confirmation").and_then(Value::as_str) == Some("destructive") {
                return Err(format!(
                    "function '{path}' is marked destructive; confirm with the user first and call again with confirm=true"
                ));
            }
        }
    }

    let fn_args = args.get("args").cloned().unwrap_or_else(|| json!({}));
    client
        .invoke_function(&api_key, &tenant_id, path, &fn_args)
        .await
        .map_err(|e| e.to_string())
}

async fn handle_search_docs(args: &Value) -> Result<Value, String> {
    let query = require_str(args, "query")?;
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(10)
        .clamp(1, 30) as usize;
    search_docs(&docs_base_url(), query, limit).await
}

async fn handle_read_doc(args: &Value) -> Result<Value, String> {
    let path = require_str(args, "path")?;
    let content = read_doc(&docs_base_url(), path).await?;
    Ok(json!({ "path": path, "content": content }))
}

fn arg_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn require_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    arg_str(args, key).ok_or_else(|| format!("{key} is required"))
}

fn string_list(args: &Value, key: &str) -> Vec<String> {
    match args.get(key) {
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
        Some(Value::String(s)) if !s.trim().is_empty() => vec![s.trim().to_owned()],
        _ => Vec::new(),
    }
}
