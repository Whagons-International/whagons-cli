use std::env;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use serde_json::{json, Value};

use whagons_mcp::config::{
    default_api_url_from_env, normalize_gonvex_ws_url, AuthProfile, AuthStore, ProfileAuth,
    DEFAULT_PROFILE_NAME,
};
use whagons_mcp::mcp::run_stdio_server;
use whagons_mcp::repo_check::check_vertical_repo;
use whagons_mcp::skills::{find_skill, SKILLS};
use whagons_mcp::tools::{execute_tool, ToolContext};
use whagons_mcp::transport::gonvex_ws;

#[derive(Debug, Parser)]
#[command(
    name = "whagons-mcp",
    version,
    about = "Whagons CLI & MCP server for customer verticals, live config, migrations, and engineering skills"
)]
struct Cli {
    /// Profile name from ~/.config/whagons/mcp-auth.json
    #[arg(long, global = true, env = "WHAGONS_PROFILE")]
    profile: Option<String>,

    /// Repository root used for local checks and doc lookup
    #[arg(long, global = true)]
    repo_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Start the JSON-RPC 2.0 MCP server over stdio (default when invoked with no subcommand)
    Mcp,
    /// Authenticate or inspect saved Whagons sessions
    Auth {
        #[command(subcommand)]
        action: AuthCommand,
    },
    /// List or display built-in engineering skills (security, data-oriented, migrations, workflow)
    Skill {
        #[command(subcommand)]
        action: SkillCommand,
    },
    /// Inspect, check, configure, or migrate a Whagons customer vertical
    Vertical {
        #[command(subcommand)]
        action: VerticalCommand,
    },
    /// Call any allowed interactive Whagons function directly
    Call {
        /// Function path, e.g. settings.plugins or verticalRecords.list
        path: String,
        /// JSON arguments object
        #[arg(long, default_value = "{}")]
        args: String,
        /// Optional kind hint for direct Gonvex WebSocket stacks (replica|reducer|action|query)
        #[arg(long)]
        kind: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum AuthCommand {
    /// Log in via 8-letter browser device code, API key, or direct Cloudflare Gonvex runtime
    Login {
        /// Whagons API gateway URL (for browser device login or API key)
        #[arg(long, env = "WHAGONS_API_URL")]
        api_url: Option<String>,
        /// Optional tenant hint (or required tenant ID for --with-token / --gonvex-url)
        #[arg(long, env = "WHAGONS_TENANT")]
        tenant: Option<String>,
        /// Read an existing API key (`whg_live_...`) from stdin instead of browser login
        #[arg(long)]
        with_token: bool,
        /// Direct Gonvex runtime URL (e.g. Cloudflare Worker wss://...workers.dev/ws)
        #[arg(long, env = "GONVEX_URL")]
        gonvex_url: Option<String>,
        /// Gonvex project ID (required with --gonvex-url)
        #[arg(long, env = "GONVEX_PROJECT_ID")]
        project: Option<String>,
        /// Email for direct Gonvex passwordLogin (used only with --gonvex-url)
        #[arg(long)]
        email: Option<String>,
        /// Read password from stdin when using --gonvex-url + --email
        #[arg(long)]
        password_stdin: bool,
        /// Start browser login and print the 8-letter code + URL without waiting
        #[arg(long)]
        no_wait: bool,
        /// Max seconds to wait for browser approval
        #[arg(long, default_value_t = 300)]
        timeout: u64,
    },
    /// Show current auth status and saved profiles (redacted)
    Status,
    /// Remove the saved profile and revoke its gateway API key if applicable
    Logout,
}

#[derive(Debug, Subcommand)]
enum SkillCommand {
    /// List embedded engineering skills
    List,
    /// Print one embedded skill in full
    Show { name: String },
}

#[derive(Debug, Subcommand)]
enum VerticalCommand {
    /// Check a local vertical repository for hardcoded permissions, secrets, and hygiene
    Check {
        #[arg(default_value = ".")]
        path: PathBuf,
    },
    /// Show live provisioned vertical configuration and collection write policies
    Config {
        #[arg(long)]
        plugin: Option<String>,
    },
    /// Update live collection write policies (JSON object, e.g. '{"history-*":{"write":"managers"}}')
    SetPolicies {
        #[arg(long)]
        plugin: String,
        #[arg(long)]
        collections: String,
    },
    /// Show collection record counts for a vertical plugin
    Stats {
        #[arg(long)]
        plugin: String,
        #[arg(long)]
        collection: Option<String>,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    // Install rustls ring provider once for both reqwest and tokio-tungstenite.
    let _ = rustls::crypto::ring::default_provider().install_default();

    let cli = Cli::parse();
    let store = match AuthStore::default_store() {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };
    let repo_dir = cli
        .repo_dir
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let ctx = ToolContext::new(store, repo_dir, cli.profile.clone());

    let outcome = match cli.command.unwrap_or(Command::Mcp) {
        Command::Mcp => match run_stdio_server(&ctx).await {
            Ok(()) => Ok(None),
            Err(err) => Err(format!("MCP stdio error: {err}")),
        },
        Command::Auth { action } => run_auth(&ctx, action).await,
        Command::Skill { action } => run_skill(action),
        Command::Vertical { action } => run_vertical(&ctx, action).await,
        Command::Call { path, args, kind } => {
            let parsed_args: Value = match serde_json::from_str(&args) {
                Ok(v) => v,
                Err(err) => {
                    eprintln!("error: invalid --args JSON: {err}");
                    return ExitCode::from(2);
                }
            };
            let mut payload = json!({ "path": path, "args": parsed_args });
            if let Some(k) = kind {
                payload["kind"] = json!(k);
            }
            execute_tool(&ctx, "whagons_call", &payload)
                .await
                .map(Some)
        }
    };

    match outcome {
        Ok(Some(value)) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string())
            );
            ExitCode::SUCCESS
        }
        Ok(None) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}

async fn run_auth(ctx: &ToolContext, action: AuthCommand) -> Result<Option<Value>, String> {
    match action {
        AuthCommand::Status => execute_tool(ctx, "auth_status", &json!({})).await.map(Some),
        AuthCommand::Logout => execute_tool(ctx, "auth_logout", &json!({})).await.map(Some),
        AuthCommand::Login {
            api_url,
            tenant,
            with_token,
            gonvex_url,
            project,
            email,
            password_stdin,
            no_wait,
            timeout,
        } => {
            let profile_name = ctx
                .default_profile
                .clone()
                .unwrap_or_else(|| DEFAULT_PROFILE_NAME.to_owned());

            // Mode 1: Direct Cloudflare / standalone Gonvex WebSocket login
            if let Some(gurl) = gonvex_url {
                let project_id = project
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| "--project (or GONVEX_PROJECT_ID) is required with --gonvex-url".to_owned())?;
                let email = email
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| "--email is required with --gonvex-url".to_owned())?;
                let password = if password_stdin {
                    read_secret_stdin()?
                } else {
                    return Err("Pass --password-stdin and pipe the password (never pass passwords as CLI flags).".to_owned());
                };
                let grant = gonvex_ws::password_login(
                    &gurl,
                    &project_id,
                    &email,
                    &password,
                    tenant.as_deref(),
                )
                .await
                .map_err(|e| e.to_string())?;
                let tenant_id = tenant
                    .or(grant.active_tenant_id)
                    .or_else(|| {
                        grant
                            .tenants
                            .first()
                            .and_then(|t| t.get("id").and_then(Value::as_str))
                            .map(ToOwned::to_owned)
                    })
                    .ok_or_else(|| "Could not determine tenant ID; pass --tenant <tenantId>.".to_owned())?;
                let profile = AuthProfile {
                    name: profile_name,
                    auth: ProfileAuth::GonvexDirect {
                        gonvex_url: normalize_gonvex_ws_url(&gurl, &project_id),
                        project_id,
                        tenant_id,
                        access_token: grant.access_token,
                        refresh_token: grant.refresh_token,
                        access_expires_at: grant.access_expires_at,
                        refresh_expires_at: grant.refresh_expires_at,
                        app_url: env::var("WHAGONS_APP_URL").ok(),
                    },
                    user: grant.user,
                    default_plugin: None,
                };
                ctx.store
                    .upsert_profile(profile.clone(), true)
                    .map_err(|e| e.to_string())?;
                return Ok(Some(json!({
                    "status": "authenticated",
                    "profile": profile.redacted_summary(),
                })));
            }

            // Mode 2: Existing API key on stdin
            if with_token {
                let tenant_id = tenant
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| "--tenant is required with --with-token".to_owned())?;
                let token = read_secret_stdin()?;
                if token.is_empty() {
                    return Err("No API key received on stdin.".to_owned());
                }
                let resolved_api = api_url.unwrap_or_else(default_api_url_from_env);
                let profile = AuthProfile {
                    name: profile_name,
                    auth: ProfileAuth::Gateway {
                        api_url: resolved_api,
                        api_key: token,
                        tenant_id,
                        project_id: project,
                        tenant_domain: None,
                        app_url: env::var("WHAGONS_APP_URL").ok(),
                        key_id: None,
                        key_name: None,
                        expires_at: None,
                    },
                    user: None,
                    default_plugin: None,
                };
                ctx.store
                    .upsert_profile(profile.clone(), true)
                    .map_err(|e| e.to_string())?;
                return Ok(Some(json!({
                    "status": "authenticated",
                    "profile": profile.redacted_summary(),
                })));
            }

            // Mode 3 (default): 8-letter browser device login via /cli/authorize
            let cli_ctx = if let Some(ref url) = api_url {
                ToolContext::new(
                    AuthStore::from_path(ctx.store.path().to_path_buf()),
                    ctx.default_repo_dir.clone(),
                    ctx.default_profile.clone(),
                )
                .with_allowed_api_url(url.clone())
            } else {
                ToolContext::new(
                    AuthStore::from_path(ctx.store.path().to_path_buf()),
                    ctx.default_repo_dir.clone(),
                    ctx.default_profile.clone(),
                )
            };
            let mut start_args = json!({ "profile": profile_name });
            if let Some(url) = api_url {
                start_args["apiUrl"] = json!(url);
            }
            if let Some(t) = tenant {
                start_args["tenant"] = json!(t);
            }
            let started = execute_tool(&cli_ctx, "auth_start", &start_args).await?;
            if no_wait {
                return Ok(Some(started));
            }
            let code = started["userCode"].as_str().unwrap_or("");
            let uri = started["verificationUriComplete"].as_str().unwrap_or("");
            eprintln!("\nOpen this link in your browser (logged into Whagons) and approve:");
            eprintln!("  {uri}");
            eprintln!("  Code: {code}\n");
            eprintln!("Waiting for approval...");
            let completed = execute_tool(
                &cli_ctx,
                "auth_complete",
                &json!({ "wait": true, "timeoutSeconds": timeout }),
            )
            .await?;
            Ok(Some(completed))
        }
    }
}

fn run_skill(action: SkillCommand) -> Result<Option<Value>, String> {
    match action {
        SkillCommand::List => {
            let list: Vec<Value> = SKILLS
                .iter()
                .map(|s| json!({ "name": s.name, "title": s.title, "summary": s.summary }))
                .collect();
            Ok(Some(json!({ "skills": list })))
        }
        SkillCommand::Show { name } => {
            let skill = find_skill(&name).ok_or_else(|| format!("unknown skill '{name}'"))?;
            println!("{}", skill.content);
            Ok(None)
        }
    }
}

async fn run_vertical(ctx: &ToolContext, action: VerticalCommand) -> Result<Option<Value>, String> {
    match action {
        VerticalCommand::Check { path } => {
            let report = check_vertical_repo(&path);
            serde_json::to_value(report)
                .map(Some)
                .map_err(|e| e.to_string())
        }
        VerticalCommand::Config { plugin } => {
            let mut args = json!({});
            if let Some(p) = plugin {
                args["plugin"] = json!(p);
            }
            execute_tool(ctx, "vertical_get_config", &args).await.map(Some)
        }
        VerticalCommand::SetPolicies { plugin, collections } => {
            let parsed: Value = serde_json::from_str(&collections)
                .map_err(|e| format!("invalid --collections JSON: {e}"))?;
            execute_tool(
                ctx,
                "vertical_set_collection_policies",
                &json!({ "plugin": plugin, "collections": parsed }),
            )
            .await
            .map(Some)
        }
        VerticalCommand::Stats { plugin, collection } => {
            let mut args = json!({ "plugin": plugin });
            if let Some(c) = collection {
                args["collection"] = json!(c);
            }
            execute_tool(ctx, "vertical_collection_stats", &args)
                .await
                .map(Some)
        }
    }
}

fn read_secret_stdin() -> Result<String, String> {
    let mut buf = String::new();
    io::stdin()
        .read_to_string(&mut buf)
        .map_err(|e| format!("failed to read stdin: {e}"))?;
    Ok(buf.trim().to_owned())
}
