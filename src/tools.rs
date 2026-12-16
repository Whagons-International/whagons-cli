//! MCP tool definitions and handlers for `whagons`.
//!
//! Covers:
//! - Browser device-code authentication (`auth_status`, `auth_start`, `auth_complete`, `auth_logout`)
//! - Embedded skills and docs (`vertical_guide`, `vertical_skill`, `vertical_docs`)
//! - Local repository checks (`vertical_check_repo`)
//! - Live tenant configuration (`vertical_get_config`, `vertical_set_collection_policies`)
//! - Data inspection & safe batched migrations (`vertical_collection_stats`,
//!   `vertical_list_records`, `vertical_upsert_record`, `vertical_remove_record`,
//!   `vertical_migrate_records`, `vertical_list_files`)
//! - Generic interactive Whagons function invocation (`whagons_call`)

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use tokio::time::sleep;

use crate::agent;
use crate::app_tools;
use crate::config::{
    default_api_url_from_env, AuthProfile, AuthStore, PendingLoginRecord, ProfileAuth,
    DEFAULT_PROFILE_NAME,
};
use crate::repo_check::{check_vertical_repo, is_valid_collection_pattern};
use crate::skills::{find_skill, read_local_doc, search_docs, SKILLS, VERTICAL_GUIDE};
use crate::transport::gateway::{
    validate_mcp_api_url, validate_verification_urls, DeviceLoginPoll, GatewayClient,
};
use crate::transport::gonvex_ws::CallKind;
use crate::transport::{infer_call_kind, invoke_with_profile, TransportError};

const MIGRATION_BATCH_SIZE: usize = 100;

#[derive(Debug, Clone)]
pub struct PendingLogin {
    pub api_url: String,
    pub device_code: String,
    pub user_code: String,
    pub profile_name: String,
    pub interval_secs: u64,
    pub expires_at: Instant,
}

pub struct ToolContext {
    pub store: AuthStore,
    pub default_repo_dir: PathBuf,
    pub default_profile: Option<String>,
    pub allowed_api_url: Option<String>,
    pub explicit_agent: Option<String>,
    pub mcp_client_name: Mutex<Option<String>>,
    pub pending_login: Mutex<Option<PendingLogin>>,
}

impl ToolContext {
    pub fn new(store: AuthStore, default_repo_dir: PathBuf, default_profile: Option<String>) -> Self {
        let allowed_api_url = std::env::var("WHAGONS_API_URL")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        Self {
            store,
            default_repo_dir,
            default_profile,
            allowed_api_url,
            explicit_agent: None,
            mcp_client_name: Mutex::new(None),
            pending_login: Mutex::new(None),
        }
    }

    pub fn with_allowed_api_url(mut self, api_url: impl Into<String>) -> Self {
        let trimmed = api_url.into().trim().to_owned();
        self.allowed_api_url = if trimmed.is_empty() { None } else { Some(trimmed) };
        self
    }

    pub fn with_agent(mut self, agent_name: Option<String>) -> Self {
        self.explicit_agent = agent_name
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        self
    }

    pub fn set_mcp_client_name(&self, name: &str) {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            if let Ok(mut guard) = self.mcp_client_name.lock() {
                *guard = Some(trimmed.to_owned());
            }
        }
    }

    pub fn agent_label(&self) -> Option<String> {
        if let Some(ref explicit) = self.explicit_agent {
            return Some(explicit.clone());
        }
        if let Ok(guard) = self.mcp_client_name.lock() {
            if let Some(ref client) = *guard {
                return Some(client.clone());
            }
        }
        Some(agent::detect(None, false).label())
    }

    pub fn resolve_profile(&self, args: &Value) -> Result<AuthProfile, String> {
        let requested = arg_str(args, "profile").or(self.default_profile.as_deref());
        self.store
            .resolve_active(requested)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| TransportError::NotAuthenticated.to_string())
    }
}

pub fn tool_definitions() -> Value {
    let mut list = app_tools::app_tool_definitions();
    let vertical_and_auth = json!([
        {
            "name": "auth_status",
            "description": "Show the current Whagons CLI/MCP authentication status, active profile, transport mode (gateway or direct Cloudflare Gonvex), and saved profiles. Secrets are redacted.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "profile": { "type": "string", "description": "Optional profile name to inspect." }
                }
            }
        },
        {
            "name": "auth_start",
            "description": "Start an easy 8-letter browser device login (RFC 8628 via /cli/authorize). Hand the returned userCode and verificationUriComplete to the user—they confirm the code while already logged into Whagons in their browser, then you call auth_complete.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "apiUrl": { "type": "string", "description": "Whagons API gateway URL (defaults to WHAGONS_API_URL or https://api.staging.whagons.com)." },
                    "tenant": { "type": "string", "description": "Optional tenant slug/domain hint shown on the approval screen." },
                    "profile": { "type": "string", "description": "Profile name to save credentials under (default: 'default')." },
                    "agent": { "type": "string", "description": "Optional agent label recorded on changes (e.g. 'Claude Code', 'Codex')." }
                }
            }
        },
        {
            "name": "auth_complete",
            "description": "Finish a browser device login started with auth_start. Waits up to timeoutSeconds (default 120) for the user to click Approve, then saves the revocable credential locally with 0600 permissions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "deviceCode": { "type": "string", "description": "Optional deviceCode (omit to use the most recent auth_start in this MCP session)." },
                    "apiUrl": { "type": "string", "description": "Optional gateway URL override if passing deviceCode explicitly." },
                    "profile": { "type": "string", "description": "Optional profile name override." },
                    "wait": { "type": "boolean", "description": "Whether to poll until approved or timeout (default: true). Set false for a single non-blocking check." },
                    "timeoutSeconds": { "type": "integer", "minimum": 1, "maximum": 600, "description": "Max seconds to wait when wait=true (default: 120)." }
                }
            }
        },
        {
            "name": "auth_logout",
            "description": "Remove a saved profile locally and, for gateway API keys, revoke the key on the Whagons server.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "profile": { "type": "string", "description": "Profile name to log out (defaults to the active profile)." }
                }
            }
        },
        {
            "name": "vertical_guide",
            "description": "Read the concise Whagons customer-vertical quickstart guide (auth, live permissions, migrations, and available skills).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "vertical_skill",
            "description": "List or read built-in Whagons engineering skills embedded in the binary: 'security', 'data-oriented' (Whagons Lite DOD principles), 'migrations', and 'workflow'.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "Skill name ('security', 'data-oriented', 'migrations', 'workflow'). Omit to list all available skills." }
                }
            }
        },
        {
            "name": "vertical_docs",
            "description": "Search embedded Whagons skills and (when present) local vertical documentation, or read a specific doc file inside the repository.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Search term across embedded skills and repo docs." },
                    "path": { "type": "string", "description": "Safe relative path to read from the repository." },
                    "repoDir": { "type": "string", "description": "Optional repository root path." },
                    "maxHits": { "type": "integer", "minimum": 1, "maximum": 50 }
                }
            }
        },
        {
            "name": "vertical_check_repo",
            "description": "Run static checks on a local customer-vertical repository: validates vertical.json, flags hardcoded collection permissions or year-bucket lists, checks AGENTS.md/SKILL.md presence, and scans for forbidden imports or leaked keys.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "repoDir": { "type": "string", "description": "Path to the vertical repository (defaults to current working directory)." }
                }
            }
        },
        {
            "name": "vertical_get_config",
            "description": "Inspect live provisioned vertical/client-powerup configuration on the authenticated tenant (enabled state, pinned bundle, bindings, and live collection write policies).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "plugin": { "type": "string", "description": "Optional vertical-* or powerup-* slug to filter to a single row." },
                    "profile": { "type": "string" }
                }
            }
        },
        {
            "name": "vertical_set_collection_policies",
            "description": "Update live collection write/read policies ('members', 'managers', 'scoped', or 'create-once' for write; optional 'tenant', 'managers', or 'scoped' for read) on an existing vertical-* or powerup-* plugin without a code deploy. Supports trailing-'*' prefix patterns like 'history-*' or '*'. Requires tenant admin or manage-powerups permission.",
            "inputSchema": {
                "type": "object",
                "required": ["plugin", "collections"],
                "properties": {
                    "plugin": { "type": "string", "description": "Provisioned vertical-* or powerup-* slug." },
                    "collections": {
                        "type": "object",
                        "description": "Map of collection name or trailing-'*' prefix pattern to { \"write\": \"members\" | \"managers\" | \"scoped\" | \"create-once\", \"read\"?: \"tenant\" | \"managers\" | \"scoped\" }.",
                        "additionalProperties": {
                            "type": "object",
                            "required": ["write"],
                            "additionalProperties": false,
                            "properties": {
                                "write": { "type": "string", "enum": ["members", "managers", "scoped", "create-once"] },
                                "read": { "type": "string", "enum": ["tenant", "managers", "scoped"] }
                            }
                        }
                    },
                    "profile": { "type": "string" }
                }
            }
        },
        {
            "name": "vertical_collection_stats",
            "description": "Inspect collection names, record counts, and latest update timestamps for a vertical plugin. Uses verticalRecords.listPlugin (and optionally verticalRecords.list for byte size on a specific collection).",
            "inputSchema": {
                "type": "object",
                "required": ["plugin"],
                "properties": {
                    "plugin": { "type": "string", "description": "Provisioned vertical-* or powerup-* slug." },
                    "collection": { "type": "string", "description": "Optional single collection to inspect with payload byte sizes." },
                    "profile": { "type": "string" }
                }
            }
        },
        {
            "name": "vertical_list_records",
            "description": "Read records from a vertical collection (optionally filtered by keyPrefix and bounded by limit).",
            "inputSchema": {
                "type": "object",
                "required": ["plugin", "collection"],
                "properties": {
                    "plugin": { "type": "string" },
                    "collection": { "type": "string" },
                    "keyPrefix": { "type": "string", "description": "Optional key prefix filter." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500, "description": "Max records returned (default: 50)." },
                    "offset": { "type": "integer", "minimum": 0, "description": "Offset for pagination (default: 0)." },
                    "profile": { "type": "string" }
                }
            }
        },
        {
            "name": "vertical_upsert_record",
            "description": "Create or replace one record in a vertical collection via verticalRecords.put.",
            "inputSchema": {
                "type": "object",
                "required": ["plugin", "collection", "key", "data"],
                "properties": {
                    "plugin": { "type": "string" },
                    "collection": { "type": "string" },
                    "key": { "type": "string" },
                    "data": { "description": "JSON payload to store." },
                    "scope": { "type": "string", "enum": ["tenant", "member"] },
                    "expectedVersion": { "type": "integer", "minimum": 0 },
                    "profile": { "type": "string" }
                }
            }
        },
        {
            "name": "vertical_remove_record",
            "description": "Delete one record from a vertical collection via verticalRecords.remove.",
            "inputSchema": {
                "type": "object",
                "required": ["plugin", "collection", "key"],
                "properties": {
                    "plugin": { "type": "string" },
                    "collection": { "type": "string" },
                    "key": { "type": "string" },
                    "expectedVersion": { "type": "integer", "minimum": 0 },
                    "profile": { "type": "string" }
                }
            }
        },
        {
            "name": "vertical_migrate_records",
            "description": "Safely copy, move, or delete records between vertical collections in atomic batches of up to 100 (via verticalRecords.putMany). Defaults to dryRun=true. Supports keyPrefix filtering, key prefix rewriting, and local JSON backup export before mutating.",
            "inputSchema": {
                "type": "object",
                "required": ["plugin", "sourceCollection", "operation"],
                "properties": {
                    "plugin": { "type": "string" },
                    "sourceCollection": { "type": "string" },
                    "targetCollection": { "type": "string", "description": "Required for 'copy' and 'move'." },
                    "operation": { "type": "string", "enum": ["copy", "move", "delete"] },
                    "keyPrefix": { "type": "string", "description": "Optional filter: only include source records whose key starts with this prefix." },
                    "stripKeyPrefix": { "type": "string", "description": "Optional prefix stripped from each source key before writing." },
                    "addKeyPrefix": { "type": "string", "description": "Optional prefix prepended to each target key." },
                    "mergeFields": { "type": "object", "description": "Optional JSON object fields merged onto object record payloads during copy/move." },
                    "dryRun": { "type": "boolean", "description": "Defaults to true. Set false to actually execute writes/deletes." },
                    "backupPath": { "type": "string", "description": "Optional local file path to save a JSON backup snapshot of matched source records before applying changes." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 5000, "description": "Optional cap on matched records processed in this run." },
                    "profile": { "type": "string" }
                }
            }
        },
        {
            "name": "vertical_list_files",
            "description": "List vertical file metadata for a plugin via verticalFiles.list.",
            "inputSchema": {
                "type": "object",
                "required": ["plugin"],
                "properties": {
                    "plugin": { "type": "string" },
                    "profile": { "type": "string" }
                }
            }
        },
        {
            "name": "whagons_call",
            "description": "Invoke any allowed interactive Whagons Query, Reducer, Replica Collection, or Action on the authenticated tenant (e.g. workspaces.list, tasks.create, settings.plugins).",
            "inputSchema": {
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "description": "Module function path, e.g. 'settings.plugins' or 'verticalRecords.list'." },
                    "args": { "type": "object", "description": "Function arguments object (default: {})." },
                    "kind": { "type": "string", "enum": ["replica", "reducer", "action", "query"], "description": "Optional execution kind hint for direct Gonvex WebSocket mode." },
                    "profile": { "type": "string" }
                }
            }
        }
    ]);
    if let Value::Array(extra) = vertical_and_auth {
        list.extend(extra);
    }
    Value::Array(list)
}

pub async fn execute_tool(ctx: &ToolContext, name: &str, args: &Value) -> Result<Value, String> {
    if let Some(res) = app_tools::try_execute_app_tool(ctx, name, args).await {
        return res;
    }
    match name {
        "auth_status" => handle_auth_status(ctx, args),
        "auth_start" => handle_auth_start(ctx, args).await,
        "auth_complete" => handle_auth_complete(ctx, args).await,
        "auth_logout" => handle_auth_logout(ctx, args).await,
        "vertical_guide" => Ok(json!({ "guide": VERTICAL_GUIDE })),
        "vertical_skill" => handle_vertical_skill(args),
        "vertical_docs" => handle_vertical_docs(ctx, args),
        "vertical_check_repo" => handle_vertical_check_repo(ctx, args),
        "vertical_get_config" => handle_vertical_get_config(ctx, args).await,
        "vertical_set_collection_policies" => handle_set_collection_policies(ctx, args).await,
        "vertical_collection_stats" => handle_collection_stats(ctx, args).await,
        "vertical_list_records" => handle_list_records(ctx, args).await,
        "vertical_upsert_record" => handle_upsert_record(ctx, args).await,
        "vertical_remove_record" => handle_remove_record(ctx, args).await,
        "vertical_migrate_records" => handle_migrate_records(ctx, args).await,
        "vertical_list_files" => handle_list_files(ctx, args).await,
        "whagons_call" => handle_whagons_call(ctx, args).await,
        other => Err(format!("unknown tool '{other}'")),
    }
}

fn handle_auth_status(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let requested = arg_str(args, "profile").or(ctx.default_profile.as_deref());
    let active = ctx.store.resolve_active(requested).map_err(|e| e.to_string())?;
    let file = ctx.store.load().map_err(|e| e.to_string())?;
    let profiles: Vec<Value> = file.profiles.values().map(AuthProfile::redacted_summary).collect();
    Ok(json!({
        "authenticated": active.is_some(),
        "configPath": ctx.store.path().display().to_string(),
        "active": active.as_ref().map(AuthProfile::redacted_summary),
        "savedProfiles": profiles,
    }))
}

async fn handle_auth_start(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let raw_api_url = arg_str(args, "apiUrl")
        .map(ToOwned::to_owned)
        .unwrap_or_else(default_api_url_from_env);
    let api_url = validate_mcp_api_url(&raw_api_url, ctx.allowed_api_url.as_deref())
        .map_err(|e| e.to_string())?;
    let tenant_hint = arg_str(args, "tenant");
    let profile_name = arg_str(args, "profile")
        .unwrap_or(DEFAULT_PROFILE_NAME)
        .to_owned();
    let agent_name = arg_str(args, "agent").map(ToOwned::to_owned);
    let hostname = std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::env::var("COMPUTERNAME").ok());

    let client = GatewayClient::new(api_url.clone(), agent_name).map_err(|e| e.to_string())?;
    let started = client
        .start_device_login(tenant_hint, hostname.as_deref())
        .await
        .map_err(|e| format!("{e}. If this tenant runs on an isolated Cloudflare Gonvex stack without a gateway, use `whagons auth login --gonvex-url <wss-url> --project <id> --tenant <tenant>` instead."))?;
    validate_verification_urls(
        &started.verification_uri,
        &started.verification_uri_complete,
        ctx.allowed_api_url.as_deref(),
    )
    .map_err(|e| e.to_string())?;

    let expires_at = Instant::now() + Duration::from_secs(started.expires_in);
    let pending = PendingLogin {
        api_url: api_url.clone(),
        device_code: started.device_code.clone(),
        user_code: started.user_code.clone(),
        profile_name: profile_name.clone(),
        interval_secs: started.interval.max(2),
        expires_at,
    };
    if let Ok(mut guard) = ctx.pending_login.lock() {
        *guard = Some(pending);
    }
    let expires_at_unix = chrono::Utc::now().timestamp() + started.expires_in as i64;
    let _ = ctx.store.save_pending_login(&PendingLoginRecord {
        api_url: api_url.clone(),
        device_code: started.device_code.clone(),
        user_code: started.user_code.clone(),
        verification_uri: started.verification_uri.clone(),
        verification_uri_complete: started.verification_uri_complete.clone(),
        profile_name: profile_name.clone(),
        interval_secs: started.interval.max(2),
        expires_at_unix,
    });

    Ok(json!({
        "status": "pending_browser_approval",
        "userCode": started.user_code,
        "verificationUri": started.verification_uri,
        "verificationUriComplete": started.verification_uri_complete,
        "expiresInSeconds": started.expires_in,
        "intervalSeconds": started.interval,
        "profile": profile_name,
        "apiUrl": api_url,
        "instructions": format!(
            "Ask the user to open {} (already logged into Whagons), confirm code {}, and click Approve. Then call auth_complete.",
            started.verification_uri_complete, started.user_code
        ),
    }))
}

async fn handle_auth_complete(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let wait = args.get("wait").and_then(Value::as_bool).unwrap_or(true);
    let timeout_secs = args
        .get("timeoutSeconds")
        .and_then(Value::as_u64)
        .unwrap_or(120)
        .clamp(1, 600);

    let pending = {
        let guard = ctx.pending_login.lock().map_err(|_| "lock poisoned".to_owned())?;
        guard.clone()
    };
    let disk_pending = if pending.is_none() {
        ctx.store.load_pending_login().ok().flatten()
    } else {
        None
    };

    let (raw_api_url, device_code, profile_name, mut interval_secs) =
        if let Some(code) = arg_str(args, "deviceCode") {
            let api = arg_str(args, "apiUrl")
                .map(ToOwned::to_owned)
                .or_else(|| pending.as_ref().map(|p| p.api_url.clone()))
                .or_else(|| disk_pending.as_ref().map(|p| p.api_url.clone()))
                .unwrap_or_else(default_api_url_from_env);
            let prof = arg_str(args, "profile")
                .map(ToOwned::to_owned)
                .or_else(|| pending.as_ref().map(|p| p.profile_name.clone()))
                .or_else(|| disk_pending.as_ref().map(|p| p.profile_name.clone()))
                .unwrap_or_else(|| DEFAULT_PROFILE_NAME.to_owned());
            (api, code.to_owned(), prof, 2u64)
        } else if let Some(p) = pending {
            let prof = arg_str(args, "profile")
                .map(ToOwned::to_owned)
                .unwrap_or(p.profile_name);
            (p.api_url, p.device_code, prof, p.interval_secs.max(2))
        } else if let Some(p) = disk_pending {
            let prof = arg_str(args, "profile")
                .map(ToOwned::to_owned)
                .unwrap_or(p.profile_name);
            (p.api_url, p.device_code, prof, p.interval_secs.max(2))
        } else {
            return Err("No pending login found. Call auth_start or `whagons auth login --no-wait` first.".to_owned());
        };

    let api_url = validate_mcp_api_url(&raw_api_url, ctx.allowed_api_url.as_deref())
        .map_err(|e| e.to_string())?;
    let client = GatewayClient::new(api_url, None).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);

    loop {
        match client
            .poll_device_login(&device_code, &profile_name)
            .await
            .map_err(|e| e.to_string())?
        {
            DeviceLoginPoll::Approved(profile) => {
                ctx.store
                    .upsert_profile((*profile).clone(), true)
                    .map_err(|e| e.to_string())?;
                if let Ok(mut guard) = ctx.pending_login.lock() {
                    *guard = None;
                }
                ctx.store.clear_pending_login();
                return Ok(json!({
                    "status": "approved",
                    "profile": profile.redacted_summary(),
                }));
            }
            DeviceLoginPoll::Denied => {
                if let Ok(mut guard) = ctx.pending_login.lock() {
                    *guard = None;
                }
                ctx.store.clear_pending_login();
                return Err("The browser login was denied by the user.".to_owned());
            }
            DeviceLoginPoll::Expired => {
                if let Ok(mut guard) = ctx.pending_login.lock() {
                    *guard = None;
                }
                ctx.store.clear_pending_login();
                return Err("The login code expired or was already used. Call auth_start to generate a new code.".to_owned());
            }
            DeviceLoginPoll::SlowDown => {
                interval_secs = (interval_secs + 2).min(15);
                if !wait || Instant::now() >= deadline {
                    return Ok(json!({ "status": "pending", "retryAfterSeconds": interval_secs }));
                }
                sleep(Duration::from_secs(interval_secs)).await;
            }
            DeviceLoginPoll::Pending => {
                if !wait || Instant::now() >= deadline {
                    return Ok(json!({
                        "status": "pending",
                        "message": "Still waiting for the user to approve the code in Whagons. Call auth_complete again after they click Approve."
                    }));
                }
                sleep(Duration::from_secs(interval_secs)).await;
            }
        }
    }
}

async fn handle_auth_logout(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let file = ctx.store.load().map_err(|e| e.to_string())?;
    let name = arg_str(args, "profile")
        .or(ctx.default_profile.as_deref())
        .or(file.active_profile.as_deref())
        .ok_or_else(|| "No saved profile to log out.".to_owned())?
        .to_owned();

    let Some(removed) = ctx.store.remove_profile(&name).map_err(|e| e.to_string())? else {
        return Ok(json!({ "ok": true, "removed": false, "profile": name }));
    };

    let mut revoked_remotely = false;
    if let ProfileAuth::Gateway {
        api_url,
        api_key,
        tenant_id,
        ..
    } = &removed.auth
    {
        if let Ok(client) = GatewayClient::new(api_url.clone(), None) {
            revoked_remotely = client.revoke_own_key(api_key, tenant_id).await.is_ok();
        }
    }

    Ok(json!({
        "ok": true,
        "removed": true,
        "profile": name,
        "revokedRemotely": revoked_remotely,
    }))
}

fn handle_vertical_skill(args: &Value) -> Result<Value, String> {
    if let Some(name) = arg_str(args, "name") {
        let skill = find_skill(name).ok_or_else(|| {
            let names: Vec<&str> = SKILLS.iter().map(|s| s.name).collect();
            format!("Unknown skill '{name}'. Available skills: {}", names.join(", "))
        })?;
        return Ok(json!({
            "name": skill.name,
            "title": skill.title,
            "uri": skill.uri,
            "content": skill.content,
        }));
    }
    let list: Vec<Value> = SKILLS
        .iter()
        .map(|s| {
            json!({
                "name": s.name,
                "title": s.title,
                "uri": s.uri,
                "summary": s.summary,
            })
        })
        .collect();
    Ok(json!({ "skills": list }))
}

fn resolve_contained_repo_dir(ctx: &ToolContext, args: &Value) -> Result<PathBuf, String> {
    let base = fs::canonicalize(&ctx.default_repo_dir)
        .map_err(|e| format!("configured repository root is unavailable: {e}"))?;
    let Some(raw) = arg_str(args, "repoDir") else {
        return Ok(base);
    };
    let req = Path::new(raw);
    if req.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("repoDir must not traverse parent directories".to_owned());
    }
    let candidate = if req.is_absolute() {
        req.to_path_buf()
    } else {
        base.join(req)
    };
    let canonical = fs::canonicalize(&candidate)
        .map_err(|e| format!("cannot resolve repoDir '{raw}': {e}"))?;
    if !canonical.starts_with(&base) {
        return Err("repoDir must stay within the configured repository root".to_owned());
    }
    if !canonical.is_dir() {
        return Err("repoDir must point to a directory".to_owned());
    }
    Ok(canonical)
}

fn is_auth_store_path(ctx: &ToolContext, candidate: &Path) -> bool {
    let store_path = ctx.store.path();
    if candidate == store_path {
        return true;
    }
    if let Ok(canon_store) = fs::canonicalize(store_path) {
        if candidate == canon_store {
            return true;
        }
    }
    if let (Some(cand_name), Some(store_name), Some(cand_parent), Some(store_parent)) = (
        candidate.file_name(),
        store_path.file_name(),
        candidate.parent(),
        store_path.parent(),
    ) {
        if cand_name == store_name {
            if let (Ok(cp), Ok(sp)) = (fs::canonicalize(cand_parent), fs::canonicalize(store_parent))
            {
                if cp == sp {
                    return true;
                }
            }
        }
    }
    false
}

fn write_safe_backup(ctx: &ToolContext, raw_path: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("backupPath must not be empty".to_owned());
    }
    let req = Path::new(trimmed);
    if req.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("backupPath must not contain '..'".to_owned());
    }
    let file_name = req
        .file_name()
        .ok_or_else(|| "backupPath must include a file name".to_owned())?;
    let file_name_lower = file_name.to_string_lossy().to_ascii_lowercase();
    if file_name_lower == "mcp-auth.json"
        || file_name_lower == "config.json"
        || file_name_lower == "pending-login.json"
        || file_name_lower == ".env"
        || file_name_lower.starts_with(".env.")
    {
        return Err("refusing to write backup to a credential or environment file".to_owned());
    }

    let base = fs::canonicalize(&ctx.default_repo_dir)
        .map_err(|e| format!("configured repository root is unavailable: {e}"))?;
    let candidate = if req.is_absolute() {
        req.to_path_buf()
    } else {
        base.join(req)
    };
    let parent = candidate
        .parent()
        .ok_or_else(|| "backupPath must have a parent directory".to_owned())?;

    // Walk ancestors up to the nearest existing directory and ensure it sits inside `base`
    // and that no existing component along the path is a symlink.
    let mut probe = candidate.as_path();
    let mut nearest_existing: Option<&Path> = None;
    loop {
        match fs::symlink_metadata(probe) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err("backupPath must not traverse or target a symlink".to_owned());
                }
                if nearest_existing.is_none() {
                    nearest_existing = Some(probe);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(format!("failed to inspect backupPath: {err}"));
            }
        }
        match probe.parent() {
            Some(p) if !p.as_os_str().is_empty() && p != probe => probe = p,
            _ => break,
        }
    }
    let ancestor = nearest_existing
        .ok_or_else(|| "backupPath must stay within the configured repository root".to_owned())?;
    let canonical_ancestor = fs::canonicalize(ancestor)
        .map_err(|e| format!("cannot resolve backupPath ancestor: {e}"))?;
    if !canonical_ancestor.starts_with(&base) {
        return Err("backupPath must stay within the configured repository root".to_owned());
    }

    if !parent.exists() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create backup directory: {e}"))?;
    }
    let canonical_parent = fs::canonicalize(parent)
        .map_err(|e| format!("cannot resolve backup directory: {e}"))?;
    if !canonical_parent.starts_with(&base) {
        return Err("backupPath escapes configured repository root".to_owned());
    }
    let target = canonical_parent.join(file_name);
    if is_auth_store_path(ctx, &target) {
        return Err("refusing to write backup over the MCP auth store".to_owned());
    }

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&target).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            format!(
                "refusing to overwrite existing backup file {}",
                target.display()
            )
        } else {
            format!("failed to create backup file {trimmed}: {e}")
        }
    })?;
    file.write_all(bytes)
        .map_err(|e| format!("failed to write backup file {trimmed}: {e}"))?;
    Ok(target)
}

fn handle_vertical_docs(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let repo_dir = resolve_contained_repo_dir(ctx, args)?;

    if let Some(path) = arg_str(args, "path") {
        if let Some(skill) = find_skill(path) {
            return Ok(json!({ "source": skill.uri, "content": skill.content }));
        }
        let candidate = repo_dir.join(path.trim());
        if let Ok(canon) = fs::canonicalize(&candidate) {
            if is_auth_store_path(ctx, &canon) {
                return Err("refusing to read the MCP auth store via vertical_docs".to_owned());
            }
        }
        let content = read_local_doc(&repo_dir, path)?;
        return Ok(json!({ "source": path, "content": content }));
    }

    let query = arg_str(args, "query").unwrap_or("");
    if query.is_empty() {
        return Ok(json!({
            "guide": VERTICAL_GUIDE,
            "skills": SKILLS.iter().map(|s| json!({ "name": s.name, "uri": s.uri, "summary": s.summary })).collect::<Vec<_>>(),
        }));
    }
    let max_hits = args
        .get("maxHits")
        .and_then(Value::as_u64)
        .unwrap_or(20) as usize;
    let hits = search_docs(query, Some(&repo_dir), max_hits);
    Ok(json!({ "query": query, "count": hits.len(), "hits": hits }))
}

fn handle_vertical_check_repo(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let repo_dir = resolve_contained_repo_dir(ctx, args)?;
    let report = check_vertical_repo(&repo_dir);
    serde_json::to_value(report).map_err(|e| e.to_string())
}

async fn handle_vertical_get_config(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let filter_slug = arg_str(args, "plugin").or(profile.default_plugin.as_deref());
    let rows = invoke_with_profile(&ctx.store, &profile, CallKind::Replica, "settings.plugins", &json!({}))
        .await
        .map_err(format_transport_error)?;

    let plugins: Vec<Value> = rows
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|row| {
            let slug = row.get("slug").and_then(Value::as_str).unwrap_or("");
            let is_vertical = slug.starts_with("vertical-") || slug.starts_with("powerup-");
            if let Some(target) = filter_slug {
                slug == target
            } else {
                is_vertical
            }
        })
        .map(|row| {
            let vertical = row
                .get("settings")
                .and_then(|s| s.get("vertical"))
                .cloned()
                .unwrap_or(Value::Null);
            json!({
                "id": row.get("_id"),
                "slug": row.get("slug"),
                "name": row.get("name"),
                "isEnabled": row.get("isEnabled"),
                "collections": vertical.get("collections").cloned().unwrap_or(json!({})),
                "bundle": vertical.get("bundle").cloned().unwrap_or(Value::Null),
                "bindings": vertical.get("bindings").cloned().unwrap_or(Value::Null),
                "importEnabled": vertical.get("importEnabled").cloned().unwrap_or(Value::Null),
            })
        })
        .collect();

    Ok(json!({
        "profile": profile.redacted_summary(),
        "count": plugins.len(),
        "plugins": plugins,
    }))
}

async fn handle_set_collection_policies(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let plugin = require_arg_str(args, "plugin")?;
    let collections_obj = args
        .get("collections")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            "collections must be an object mapping pattern -> { write: 'members' | 'managers' | 'scoped' | 'create-once', read?: 'tenant' | 'managers' | 'scoped' }".to_owned()
        })?;

    let mut validated = Map::new();
    for (pattern, policy) in collections_obj {
        if !is_valid_collection_pattern(pattern) {
            return Err(format!(
                "Invalid collection pattern '{pattern}'. Use an exact collection name or a single trailing '*' prefix (e.g. 'history-*' or '*')."
            ));
        }
        let policy_obj = policy.as_object().ok_or_else(|| {
            format!(
                "Collection '{pattern}' policy must be {{ write: 'members' | 'managers' | 'scoped' | 'create-once', read?: 'tenant' | 'managers' | 'scoped' }}"
            )
        })?;
        if policy_obj.keys().any(|key| key != "write" && key != "read") {
            return Err(format!(
                "Collection '{pattern}' policy only accepts 'write' and optional 'read' fields"
            ));
        }
        let write = policy_obj
            .get("write")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                format!("Collection '{pattern}' must specify write: 'members', 'managers', 'scoped', or 'create-once'")
            })?;
        if !matches!(write, "members" | "managers" | "scoped" | "create-once") {
            return Err(format!(
                "Collection '{pattern}' has invalid write policy '{write}' (expected 'members', 'managers', 'scoped', or 'create-once')"
            ));
        }
        let read = match policy_obj.get("read") {
            None => None,
            Some(val) => {
                let s = val.as_str().ok_or_else(|| {
                    format!("Collection '{pattern}' read policy must be 'tenant', 'managers', or 'scoped'")
                })?;
                if !matches!(s, "tenant" | "managers" | "scoped") {
                    return Err(format!(
                        "Collection '{pattern}' has invalid read policy '{s}' (expected 'tenant', 'managers', or 'scoped')"
                    ));
                }
                Some(s)
            }
        };
        if read == Some("managers") && write != "managers" {
            return Err(format!(
                "Collection '{pattern}' with read 'managers' must use write 'managers'"
            ));
        }
        if read == Some("scoped") && write == "members" {
            return Err(format!(
                "Collection '{pattern}' with read 'scoped' must use write 'scoped', 'create-once', or 'managers'"
            ));
        }
        let mut entry = Map::new();
        entry.insert("write".to_owned(), Value::String(write.to_owned()));
        if let Some(read_val) = read {
            entry.insert("read".to_owned(), Value::String(read_val.to_owned()));
        }
        validated.insert(pattern.trim().to_owned(), Value::Object(entry));
    }

    let result = invoke_with_profile(
        &ctx.store,
        &profile,
        CallKind::Reducer,
        "settings.setVerticalCollectionPolicies",
        &json!({ "slug": plugin, "collections": validated }),
    )
    .await
    .map_err(|err| {
        if err.is_unknown_function() {
            format!(
                "{err}. This tenant's deployed Gonvex backend module does not include `settings.setVerticalCollectionPolicies` yet—release the latest `whagons5-client` module to this stack first."
            )
        } else {
            format_transport_error(err)
        }
    })?;

    Ok(json!({
        "ok": true,
        "plugin": plugin,
        "result": result,
    }))
}

async fn handle_collection_stats(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let plugin = require_arg_str(args, "plugin")?;

    if let Some(collection) = arg_str(args, "collection") {
        let rows = invoke_with_profile(
            &ctx.store,
            &profile,
            CallKind::Replica,
            "verticalRecords.list",
            &json!({ "plugin": plugin, "collection": collection }),
        )
        .await
        .map_err(format_transport_error)?;

        let arr = rows.as_array().cloned().unwrap_or_default();
        let mut total_bytes = 0usize;
        let mut latest_updated: Option<i64> = None;
        for row in &arr {
            if let Some(data) = row.get("data").and_then(Value::as_str) {
                total_bytes += data.len();
            } else if let Some(data) = row.get("data") {
                total_bytes += data.to_string().len();
            }
            if let Some(ts) = row.get("updatedAt").and_then(Value::as_i64) {
                latest_updated = Some(latest_updated.map_or(ts, |prev| prev.max(ts)));
            }
        }
        return Ok(json!({
            "plugin": plugin,
            "collection": collection,
            "recordCount": arr.len(),
            "approxDataBytes": total_bytes,
            "latestUpdatedAt": latest_updated,
        }));
    }

    let rows = invoke_with_profile(
        &ctx.store,
        &profile,
        CallKind::Replica,
        "verticalRecords.listPlugin",
        &json!({ "plugin": plugin }),
    )
    .await
    .map_err(|err| {
        if err.is_unknown_function() {
            format!(
                "{err}. This stack does not yet have `verticalRecords.listPlugin` deployed—pass a specific `collection` argument to inspect via `verticalRecords.list`, or release the latest backend module."
            )
        } else {
            format_transport_error(err)
        }
    })?;

    let arr = rows.as_array().cloned().unwrap_or_default();
    let mut by_collection: BTreeMap<String, (usize, Option<i64>)> = BTreeMap::new();
    for row in &arr {
        let col = row
            .get("collection")
            .and_then(Value::as_str)
            .unwrap_or("(unknown)")
            .to_owned();
        let ts = row.get("updatedAt").and_then(Value::as_i64);
        let entry = by_collection.entry(col).or_insert((0, None));
        entry.0 += 1;
        if let Some(t) = ts {
            entry.1 = Some(entry.1.map_or(t, |prev| prev.max(t)));
        }
    }
    let collections: Vec<Value> = by_collection
        .into_iter()
        .map(|(name, (count, latest))| {
            json!({
                "collection": name,
                "recordCount": count,
                "latestUpdatedAt": latest,
            })
        })
        .collect();

    Ok(json!({
        "plugin": plugin,
        "totalRecords": arr.len(),
        "collectionCount": collections.len(),
        "collections": collections,
    }))
}

async fn handle_list_records(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let plugin = require_arg_str(args, "plugin")?;
    let collection = require_arg_str(args, "collection")?;
    let key_prefix = arg_str(args, "keyPrefix");
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(50).clamp(1, 500) as usize;
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;

    let rows = invoke_with_profile(
        &ctx.store,
        &profile,
        CallKind::Replica,
        "verticalRecords.list",
        &json!({ "plugin": plugin, "collection": collection }),
    )
    .await
    .map_err(format_transport_error)?;

    let mut matched: Vec<Value> = rows
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|row| {
            let Some(prefix) = key_prefix else { return true; };
            row.get("key")
                .and_then(Value::as_str)
                .is_some_and(|k| k.starts_with(prefix))
        })
        .map(decode_record_data)
        .collect();

    matched.sort_by(|a, b| {
        let ka = a.get("key").and_then(Value::as_str).unwrap_or("");
        let kb = b.get("key").and_then(Value::as_str).unwrap_or("");
        ka.cmp(kb)
    });

    let total = matched.len();
    let page: Vec<Value> = matched.into_iter().skip(offset).take(limit).collect();

    Ok(json!({
        "plugin": plugin,
        "collection": collection,
        "totalMatched": total,
        "offset": offset,
        "returned": page.len(),
        "records": page,
    }))
}

async fn handle_upsert_record(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let plugin = require_arg_str(args, "plugin")?;
    let collection = require_arg_str(args, "collection")?;
    let key = require_arg_str(args, "key")?;
    let data = args.get("data").cloned().ok_or_else(|| "data is required".to_owned())?;

    let mut payload = json!({
        "plugin": plugin,
        "collection": collection,
        "key": key,
        "data": data,
    });
    if let Some(scope) = arg_str(args, "scope") {
        payload["scope"] = json!(scope);
    }
    if let Some(ver) = args.get("expectedVersion").and_then(Value::as_i64) {
        payload["expectedVersion"] = json!(ver);
    }

    invoke_with_profile(
        &ctx.store,
        &profile,
        CallKind::Reducer,
        "verticalRecords.put",
        &payload,
    )
    .await
    .map_err(format_transport_error)
}

async fn handle_remove_record(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let plugin = require_arg_str(args, "plugin")?;
    let collection = require_arg_str(args, "collection")?;
    let key = require_arg_str(args, "key")?;

    let mut payload = json!({
        "plugin": plugin,
        "collection": collection,
        "key": key,
    });
    if let Some(ver) = args.get("expectedVersion").and_then(Value::as_i64) {
        payload["expectedVersion"] = json!(ver);
    }

    let removed_id = invoke_with_profile(
        &ctx.store,
        &profile,
        CallKind::Reducer,
        "verticalRecords.remove",
        &payload,
    )
    .await
    .map_err(format_transport_error)?;

    Ok(json!({ "ok": true, "removedId": removed_id }))
}

async fn handle_migrate_records(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let plugin = require_arg_str(args, "plugin")?;
    let source_collection = require_arg_str(args, "sourceCollection")?;
    let operation = require_arg_str(args, "operation")?;
    let target_collection = arg_str(args, "targetCollection");
    let key_prefix = arg_str(args, "keyPrefix");
    let strip_prefix = arg_str(args, "stripKeyPrefix");
    let add_prefix = arg_str(args, "addKeyPrefix").unwrap_or("");
    let merge_fields = args.get("mergeFields").and_then(Value::as_object);
    let dry_run = args.get("dryRun").and_then(Value::as_bool).unwrap_or(true);
    let backup_path = arg_str(args, "backupPath");
    let limit = args.get("limit").and_then(Value::as_u64).map(|n| n as usize);

    if !matches!(operation, "copy" | "move" | "delete") {
        return Err("operation must be 'copy', 'move', or 'delete'".to_owned());
    }
    if matches!(operation, "copy" | "move") && target_collection.is_none() {
        return Err("targetCollection is required for 'copy' and 'move' operations".to_owned());
    }

    let rows = invoke_with_profile(
        &ctx.store,
        &profile,
        CallKind::Replica,
        "verticalRecords.list",
        &json!({ "plugin": plugin, "collection": source_collection }),
    )
    .await
    .map_err(format_transport_error)?;

    let mut matched: Vec<Value> = rows
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|row| {
            let Some(prefix) = key_prefix else { return true; };
            row.get("key")
                .and_then(Value::as_str)
                .is_some_and(|k| k.starts_with(prefix))
        })
        .map(decode_record_data)
        .collect();

    matched.sort_by(|a, b| {
        let ka = a.get("key").and_then(Value::as_str).unwrap_or("");
        let kb = b.get("key").and_then(Value::as_str).unwrap_or("");
        ka.cmp(kb)
    });
    if let Some(cap) = limit {
        matched.truncate(cap);
    }

    // Build deterministic migration plan.
    let mut planned: Vec<(String, String, Value)> = Vec::with_capacity(matched.len());
    for row in &matched {
        let Some(src_key) = row.get("key").and_then(Value::as_str) else {
            continue;
        };
        let base_key = strip_prefix
            .and_then(|p| src_key.strip_prefix(p))
            .unwrap_or(src_key);
        let target_key = format!("{add_prefix}{base_key}");
        let mut data = row.get("data").cloned().unwrap_or(Value::Null);
        if let (Some(merge), Some(obj)) = (merge_fields, data.as_object_mut()) {
            for (k, v) in merge {
                obj.insert(k.clone(), v.clone());
            }
        }
        planned.push((src_key.to_owned(), target_key, data));
    }

    let sample: Vec<Value> = planned
        .iter()
        .take(5)
        .map(|(src, dst, _)| json!({ "sourceKey": src, "targetKey": dst }))
        .collect();

    if dry_run {
        return Ok(json!({
            "dryRun": true,
            "plugin": plugin,
            "operation": operation,
            "sourceCollection": source_collection,
            "targetCollection": target_collection,
            "matchedCount": planned.len(),
            "batchCount": planned.len().div_ceil(MIGRATION_BATCH_SIZE),
            "sample": sample,
            "note": "No writes were performed. Pass dryRun=false (and optionally backupPath) to apply.",
        }));
    }

    // Optional local backup snapshot before mutating (contained under repo root, no overwrite, 0600 on Unix).
    let mut backup_written: Option<String> = None;
    if let Some(bpath) = backup_path {
        let snapshot = json!({
            "plugin": plugin,
            "sourceCollection": source_collection,
            "operation": operation,
            "recordCount": matched.len(),
            "records": matched,
        });
        let encoded = serde_json::to_vec_pretty(&snapshot).map_err(|e| e.to_string())?;
        let written = write_safe_backup(ctx, bpath, &encoded)?;
        backup_written = Some(written.display().to_string());
    }

    let mut written_count = 0usize;
    let mut write_errors: Vec<Value> = Vec::new();
    let mut deleted_count = 0usize;
    let mut delete_errors: Vec<Value> = Vec::new();

    if matches!(operation, "copy" | "move") {
        let target = target_collection.unwrap();
        for chunk in planned.chunks(MIGRATION_BATCH_SIZE) {
            let batch_records: Vec<Value> = chunk
                .iter()
                .map(|(_, target_key, data)| {
                    json!({
                        "key": target_key,
                        "data": data,
                    })
                })
                .collect();
            let results = invoke_with_profile(
                &ctx.store,
                &profile,
                CallKind::Reducer,
                "verticalRecords.putMany",
                &json!({
                    "plugin": plugin,
                    "collection": target,
                    "records": batch_records,
                }),
            )
            .await
            .map_err(format_transport_error)?;

            if let Some(arr) = results.as_array() {
                for item in arr {
                    if item.get("status").and_then(Value::as_str) == Some("ok") {
                        written_count += 1;
                    } else {
                        write_errors.push(item.clone());
                    }
                }
            }
        }
    }

    if operation == "delete" || (operation == "move" && write_errors.is_empty()) {
        // For `move`, only delete source keys if every target write succeeded and
        // source != target (or key actually changed).
        let same_collection = target_collection == Some(source_collection);
        for (src_key, target_key, _) in &planned {
            if operation == "move" && same_collection && src_key == target_key {
                continue;
            }
            match invoke_with_profile(
                &ctx.store,
                &profile,
                CallKind::Reducer,
                "verticalRecords.remove",
                &json!({
                    "plugin": plugin,
                    "collection": source_collection,
                    "key": src_key,
                }),
            )
            .await
            {
                Ok(_) => deleted_count += 1,
                Err(err) => delete_errors.push(json!({ "key": src_key, "error": err.to_string() })),
            }
        }
    }

    Ok(json!({
        "dryRun": false,
        "ok": write_errors.is_empty() && delete_errors.is_empty(),
        "plugin": plugin,
        "operation": operation,
        "sourceCollection": source_collection,
        "targetCollection": target_collection,
        "matchedCount": planned.len(),
        "writtenCount": written_count,
        "deletedCount": deleted_count,
        "backupWritten": backup_written,
        "writeErrors": write_errors,
        "deleteErrors": delete_errors,
    }))
}

async fn handle_list_files(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let plugin = require_arg_str(args, "plugin")?;
    let rows = invoke_with_profile(
        &ctx.store,
        &profile,
        CallKind::Replica,
        "verticalFiles.list",
        &json!({ "plugin": plugin }),
    )
    .await
    .map_err(format_transport_error)?;
    let count = rows.as_array().map_or(0, Vec::len);
    Ok(json!({ "plugin": plugin, "count": count, "files": rows }))
}

async fn handle_whagons_call(ctx: &ToolContext, args: &Value) -> Result<Value, String> {
    let profile = ctx.resolve_profile(args)?;
    let path = require_arg_str(args, "path")?;
    let fn_args = args.get("args").cloned().unwrap_or_else(|| json!({}));
    let kind = infer_call_kind(path, arg_str(args, "kind"));
    invoke_with_profile(&ctx.store, &profile, kind, path, &fn_args)
        .await
        .map_err(format_transport_error)
}

fn decode_record_data(mut row: Value) -> Value {
    if let Some(obj) = row.as_object_mut() {
        if let Some(raw) = obj.get("data").and_then(Value::as_str) {
            if let Ok(parsed) = serde_json::from_str::<Value>(raw) {
                obj.insert("data".to_owned(), parsed);
            }
        }
    }
    row
}

fn arg_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn require_arg_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    arg_str(args, key).ok_or_else(|| format!("'{key}' is required"))
}

fn format_transport_error(err: TransportError) -> String {
    err.to_string()
}
