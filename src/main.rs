//! Unified `whagons` CLI and MCP server binary.

use std::io::{self, IsTerminal, Read};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use reqwest::Method;
use serde_json::{json, Map, Value};

use whagons::agent;
use whagons::app_tools::gateway_from_profile;
use whagons::config::{
    default_api_url_for_env, default_api_url_from_env, normalize_gonvex_ws_url, AuthProfile,
    AuthStore, AuthUser, ProfileAuth, DEFAULT_PROFILE_NAME,
};
use whagons::docs::{docs_base_url, read_doc, search_docs, AGENT_GUIDE};
use whagons::mcp::run_stdio_server;
use whagons::output::{CliError, Column, OutputOptions, EXIT_OK};
use whagons::refs::{
    build_custom_field_values, fold, get_task, is_numeric_task_ref, parse_when, resolve_task_id,
    value_text, Resolver,
};
use whagons::repo_check::check_vertical_repo;
use whagons::skills::{find_skill, SKILLS};
use whagons::tools::{execute_tool, ToolContext};
use whagons::transport::gateway::GatewayClient;
use whagons::transport::gonvex_ws;

#[derive(Parser)]
#[command(
    name = "whagons",
    version,
    about = "Unified Whagons CLI and MCP server for tasks, workspaces, app functions, customer verticals, and engineering skills"
)]
struct Cli {
    /// Named auth profile to use (overrides active profile)
    #[arg(long, global = true, env = "WHAGONS_PROFILE")]
    profile: Option<String>,

    /// Target environment: staging (default) or production. Both use the live Whagons API
    #[arg(long, global = true, env = "WHAGONS_ENV")]
    env: Option<String>,

    /// Override API gateway URL
    #[arg(long, global = true, env = "WHAGONS_API_URL")]
    api_url: Option<String>,

    /// Override agent attribution label (e.g. 'Claude Code', 'Codex')
    #[arg(long, global = true, env = "WHAGONS_AGENT")]
    agent: Option<String>,

    /// Force JSON output (default when stdout is piped)
    #[arg(long, global = true)]
    json: bool,

    /// Pretty-print JSON output
    #[arg(long, global = true)]
    pretty: bool,

    /// Suppress non-essential status messages on stderr
    #[arg(long, short = 'q', global = true)]
    quiet: bool,

    /// Confirm destructive actions without interactive prompt
    #[arg(long, short = 'y', global = true)]
    yes: bool,

    /// Default repository path for vertical checks and local doc search
    #[arg(long, global = true)]
    repo_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run as a stdio Model Context Protocol (MCP) server
    Mcp,
    /// Show who the CLI acts as (user, tenant, agent)
    Whoami,
    /// Print the concise agent quickstart guide
    #[command(alias = "agent-guide", alias = "agents")]
    Guide,
    /// Manage Whagons authentication (browser code login, API keys, or direct Cloudflare Gonvex)
    Auth {
        #[command(subcommand)]
        action: AuthCommand,
    },
    /// List, create, update, comment, and manage tasks
    #[command(alias = "task", alias = "t")]
    Tasks {
        #[command(subcommand)]
        action: TasksCommand,
    },
    /// List workspaces
    #[command(alias = "workspace", alias = "ws")]
    Workspaces(RefListArgs),
    /// List task categories
    #[command(alias = "category")]
    Categories(RefCategoryListArgs),
    /// List task statuses
    #[command(alias = "status")]
    Statuses(RefStatusListArgs),
    /// List task priorities
    #[command(alias = "priority")]
    Priorities(RefStatusListArgs),
    /// List teams
    #[command(alias = "team")]
    Teams(RefListArgs),
    /// List users
    #[command(alias = "user", alias = "members")]
    Users(RefListArgs),
    /// List spots (locations)
    #[command(alias = "spot", alias = "locations")]
    Spots(RefListArgs),
    /// List tags
    #[command(alias = "tag")]
    Tags(RefListArgs),
    /// List task templates
    #[command(alias = "template")]
    Templates(RefTemplateListArgs),
    /// List custom fields
    #[command(name = "custom-fields", alias = "fields", alias = "custom-field")]
    CustomFields(RefCustomFieldListArgs),
    /// Read and add task comments
    #[command(alias = "comment", alias = "notes")]
    Comments {
        #[command(subcommand)]
        action: CommentsCommand,
    },
    /// Read Whagons assistant conversations
    Assistant {
        #[command(subcommand)]
        action: AssistantCommand,
    },
    /// Discover every action Whagons exposes (1,000+ functions)
    #[command(alias = "fn", alias = "function")]
    Functions {
        #[command(subcommand)]
        action: FunctionsCommand,
    },
    /// Invoke any Whagons function (Query, Reducer, Action)
    Call {
        /// Function path (e.g. tasks.updateByNumericId, settings.plugins)
        path: String,
        /// Optional inline JSON arguments object
        json_args: Option<String>,
        /// JSON arguments string, @file, or - for stdin
        #[arg(long = "data", short = 'd', alias = "args")]
        data: Option<String>,
        /// Argument field key=value (string) or key:=json (repeatable)
        #[arg(long = "arg", short = 'a')]
        args: Vec<String>,
        /// Optional execution kind hint for direct Cloudflare Gonvex WS mode
        #[arg(long)]
        kind: Option<String>,
        /// Print the call without sending it
        #[arg(long)]
        dry_run: bool,
    },
    /// Call any /api/v1 REST endpoint directly
    Api {
        /// HTTP method: GET, POST, PATCH, PUT, DELETE
        method: String,
        /// Path (e.g. tasks, /api/v1/tasks, meta)
        path: String,
        /// JSON body, @file, or - for stdin
        #[arg(long, short = 'd')]
        data: Option<String>,
        /// Body field key=value or key:=json (repeatable)
        #[arg(long = "arg", short = 'a')]
        args: Vec<String>,
        /// Query parameter key=value (repeatable)
        #[arg(long = "query", short = 'Q')]
        query: Vec<String>,
        /// Extra header 'Name: Value' (repeatable)
        #[arg(long = "header", short = 'H')]
        headers: Vec<String>,
        /// Follow X-Next-Cursor and return every page (GET)
        #[arg(long)]
        all: bool,
        /// Print status and response headers to stderr
        #[arg(long, short = 'i')]
        include: bool,
    },
    /// Search and read the official Whagons documentation
    Docs {
        #[command(subcommand)]
        action: DocsCommand,
    },
    /// Manage customer verticals (repo checks, live config, collection policies, records, migrations)
    Vertical {
        #[command(subcommand)]
        action: VerticalCommand,
    },
    /// List or display embedded Whagons vertical engineering skills
    Skill {
        #[command(subcommand)]
        action: SkillCommand,
    },
    /// Inspect local CLI configuration
    Config {
        #[command(subcommand)]
        action: ConfigCommand,
    },
    /// Print CLI version
    Version,
    /// Check for CLI updates
    Update,
}

#[derive(Subcommand)]
enum AuthCommand {
    /// Log in via 8-letter browser code (/cli/authorize), API key (--with-token), or Cloudflare Gonvex
    Login {
        /// Tenant domain/slug hint or tenant ID
        #[arg(long)]
        tenant: Option<String>,
        /// Read an existing Whagons API key from stdin (--with-token)
        #[arg(long)]
        with_token: bool,
        /// Start browser login and print the link + code without waiting
        #[arg(long)]
        no_wait: bool,
        /// Seconds to wait for browser approval (default 180)
        #[arg(long, default_value_t = 180)]
        timeout: u64,
        /// Direct Gonvex runtime URL (for isolated Cloudflare Workers stacks)
        #[arg(long)]
        gonvex_url: Option<String>,
        /// Gonvex project ID (for direct Gonvex login)
        #[arg(long)]
        project: Option<String>,
        /// Account email for direct Gonvex password login
        #[arg(long)]
        email: Option<String>,
        /// Read password from stdin (for direct Gonvex password login)
        #[arg(long)]
        password_stdin: bool,
        /// Store an existing API key directly
        #[arg(long)]
        api_key: Option<String>,
    },
    /// Finish a browser login started with `whagons auth login --no-wait`
    Wait {
        /// Seconds to wait for browser approval (default 600)
        #[arg(long, default_value_t = 600)]
        timeout: u64,
    },
    /// Show current authentication status and saved profiles (redacted)
    Status,
    /// List saved login profiles (redacted)
    List,
    /// Make a saved login profile active
    Switch {
        /// Profile name
        profile: String,
    },
    /// Print the active API key (for scripts; treat it like a password)
    Token,
    /// Remove saved profile and revoke gateway API key on server
    Logout,
}

#[derive(Subcommand)]
enum TasksCommand {
    /// List tasks you can see
    #[command(alias = "ls", alias = "search")]
    List {
        #[arg(long, short = 'w')]
        workspace: Option<String>,
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        priority: Option<String>,
        #[arg(long)]
        category: Option<String>,
        #[arg(long)]
        team: Option<String>,
        #[arg(long)]
        spot: Option<String>,
        #[arg(long)]
        template: Option<String>,
        #[arg(long)]
        assigned_to: Option<String>,
        #[arg(long)]
        mine: bool,
        #[arg(long, short = 's')]
        search: Option<String>,
        #[arg(long, short = 'n')]
        limit: Option<u32>,
        #[arg(long)]
        cursor: Option<String>,
        #[arg(long)]
        all: bool,
    },
    /// Show one task by board number or id
    #[command(alias = "show", alias = "view")]
    Get { task: String },
    /// Create a task
    #[command(alias = "new", alias = "add")]
    Create {
        #[arg(long)]
        name: String,
        #[arg(long, short = 'w')]
        workspace: String,
        #[arg(long, short = 'd')]
        description: Option<String>,
        #[arg(long)]
        category: Option<String>,
        #[arg(long)]
        priority: Option<String>,
        #[arg(long)]
        team: Option<String>,
        #[arg(long)]
        spot: Option<String>,
        #[arg(long)]
        template: Option<String>,
        #[arg(long)]
        due: Option<String>,
        #[arg(long)]
        start: Option<String>,
        #[arg(long)]
        assign: Vec<String>,
        #[arg(long = "tag")]
        tags: Vec<String>,
        #[arg(long = "field")]
        fields: Vec<String>,
    },
    /// Update a task
    #[command(alias = "edit", alias = "set")]
    Update {
        task: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, short = 'd')]
        description: Option<String>,
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        priority: Option<String>,
        #[arg(long)]
        category: Option<String>,
        #[arg(long)]
        team: Option<String>,
        #[arg(long)]
        spot: Option<String>,
        #[arg(long)]
        template: Option<String>,
        #[arg(long)]
        due: Option<String>,
        #[arg(long)]
        start: Option<String>,
    },
    /// Delete a task (requires --yes)
    #[command(alias = "rm", alias = "remove")]
    Delete { task: String },
    /// Add a comment to a task ('-' reads stdin)
    Comment {
        task: String,
        #[arg(required = true)]
        text: Vec<String>,
    },
    /// List a task's comments
    Comments {
        task: String,
        #[arg(long)]
        all: bool,
    },
    /// Assign or unassign users on a task
    Assign {
        task: String,
        #[arg(required = true)]
        users: Vec<String>,
        #[arg(long)]
        remove: bool,
        #[arg(long)]
        replace: bool,
    },
    /// Add or remove tags on a task
    Tag {
        task: String,
        #[arg(required = true)]
        tags: Vec<String>,
        #[arg(long)]
        remove: bool,
        #[arg(long)]
        replace: bool,
    },
    /// Show a task's activity history
    #[command(alias = "history", alias = "activity")]
    Logs {
        task: String,
        #[arg(long)]
        all: bool,
    },
    /// Approve (or --reject) a task waiting for your approval
    Approve {
        task: String,
        #[arg(long)]
        reject: bool,
        #[arg(long, short = 'm')]
        comment: Option<String>,
        #[arg(long)]
        context: Option<String>,
    },
    /// Acknowledge a task sent to you
    #[command(alias = "ack")]
    Acknowledge {
        task: String,
        #[arg(long, short = 'm')]
        comment: Option<String>,
    },
    /// Show custom field values, or update them with --set NAME=VALUE
    Fields {
        task: String,
        #[arg(long = "set")]
        sets: Vec<String>,
    },
    /// Print the browser link for a task
    Open { task: String },
}

#[derive(Args)]
struct RefListArgs {
    #[arg(long, short = 's')]
    search: Option<String>,
    #[arg(long)]
    all: bool,
}

#[derive(Args)]
struct RefCategoryListArgs {
    #[arg(long)]
    workspace: Option<String>,
    #[arg(long, short = 's')]
    search: Option<String>,
    #[arg(long)]
    all: bool,
}

#[derive(Args)]
struct RefStatusListArgs {
    #[arg(long)]
    category: Option<String>,
    #[arg(long, short = 's')]
    search: Option<String>,
    #[arg(long)]
    all: bool,
}

#[derive(Args)]
struct RefTemplateListArgs {
    #[arg(long)]
    workspace: Option<String>,
    #[arg(long)]
    category: Option<String>,
    #[arg(long, short = 's')]
    search: Option<String>,
    #[arg(long)]
    all: bool,
}

#[derive(Args)]
struct RefCustomFieldListArgs {
    #[arg(long)]
    category: Option<String>,
    #[arg(long)]
    template: Option<String>,
    #[arg(long, short = 's')]
    search: Option<String>,
    #[arg(long)]
    all: bool,
}

#[derive(Subcommand)]
enum CommentsCommand {
    List {
        task: String,
        #[arg(long)]
        all: bool,
    },
    Add {
        task: String,
        #[arg(required = true)]
        text: Vec<String>,
    },
}

#[derive(Subcommand)]
enum AssistantCommand {
    #[command(alias = "threads", alias = "list")]
    Conversations {
        #[arg(long)]
        status: Option<String>,
        #[arg(long, short = 's')]
        search: Option<String>,
        #[arg(long, short = 'n')]
        limit: Option<u32>,
    },
    Messages {
        conversation_id: String,
        #[arg(long)]
        all: bool,
    },
}

#[derive(Subcommand)]
enum FunctionsCommand {
    #[command(alias = "ls")]
    List {
        #[arg(long, short = 's')]
        search: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        schema: bool,
    },
    Search {
        #[arg(required = true)]
        words: Vec<String>,
        #[arg(long)]
        kind: Option<String>,
    },
    #[command(alias = "show", alias = "info")]
    Describe { path: String },
}

#[derive(Subcommand)]
enum DocsCommand {
    Search {
        #[arg(required = true)]
        query: Vec<String>,
        #[arg(long, short = 'n', default_value_t = 10)]
        limit: usize,
    },
    Read { path: String },
}

#[derive(Subcommand)]
enum VerticalCommand {
    /// Run static security, manifest, and DOD checks on a local vertical repository
    Check {
        #[arg(default_value = ".")]
        path: PathBuf,
    },
    /// Inspect live provisioned vertical configuration on the active tenant
    Config {
        #[arg(long)]
        plugin: Option<String>,
    },
    /// Update live collection write/read policies (members/managers/scoped/create-once, trailing-* prefixes)
    SetPolicies {
        #[arg(long)]
        plugin: String,
        #[arg(long)]
        collections: String,
    },
    /// Show collection names, record counts, and timestamps for a vertical plugin
    Stats {
        #[arg(long)]
        plugin: String,
        #[arg(long)]
        collection: Option<String>,
    },
    /// List records from a vertical collection
    Records {
        #[arg(long)]
        plugin: String,
        #[arg(long)]
        collection: String,
        #[arg(long)]
        key_prefix: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: u64,
    },
    /// Upsert a single vertical record
    Upsert {
        #[arg(long)]
        plugin: String,
        #[arg(long)]
        collection: String,
        #[arg(long)]
        key: String,
        #[arg(long)]
        data: String,
    },
    /// Remove a single vertical record
    Remove {
        #[arg(long)]
        plugin: String,
        #[arg(long)]
        collection: String,
        #[arg(long)]
        key: String,
    },
    /// Copy, move, or delete vertical records in atomic 100-record batches (dry-run unless --apply)
    Migrate {
        #[arg(long)]
        plugin: String,
        #[arg(long)]
        source: String,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        operation: String,
        #[arg(long)]
        key_prefix: Option<String>,
        #[arg(long)]
        strip_key_prefix: Option<String>,
        #[arg(long)]
        add_key_prefix: Option<String>,
        #[arg(long)]
        backup: Option<String>,
        #[arg(long)]
        apply: bool,
    },
}

#[derive(Subcommand)]
enum SkillCommand {
    List,
    Show { name: String },
}

#[derive(Subcommand)]
enum ConfigCommand {
    List,
    Path,
}

#[tokio::main]
async fn main() -> ExitCode {
    let _ = rustls::crypto::ring::default_provider().install_default();

    let cli = Cli::parse();
    let opts = OutputOptions {
        force_json: cli.json,
        pretty: cli.pretty,
        quiet: cli.quiet,
    };

    let store = match AuthStore::default_store() {
        Ok(s) => s,
        Err(e) => {
            let code = opts.print_error(&CliError::general(e.to_string()));
            return ExitCode::from(code as u8);
        }
    };
    let repo_dir = cli
        .repo_dir
        .clone()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let detected = agent::detect(
        cli.agent.as_deref(),
        io::stdin().is_terminal() && io::stdout().is_terminal(),
    );
    let mut ctx = ToolContext::new(store, repo_dir, cli.profile.clone())
        .with_agent(Some(detected.label()));
    if let Some(ref url) = cli.api_url {
        ctx = ctx.with_allowed_api_url(url.clone());
    }

    match run(&cli, &ctx, opts).await {
        Ok(()) => ExitCode::from(EXIT_OK as u8),
        Err(err) => {
            let code = opts.print_error(&err);
            ExitCode::from(code as u8)
        }
    }
}

async fn run(cli: &Cli, ctx: &ToolContext, opts: OutputOptions) -> Result<(), CliError> {
    match &cli.command {
        Command::Mcp => {
            run_stdio_server(ctx)
                .await
                .map_err(|e| CliError::general(format!("MCP server failed: {e}")))?;
            Ok(())
        }
        Command::Whoami => {
            let val = execute_tool(ctx, "whoami", &json!({})).await?;
            opts.print_value(&val, &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
        Command::Guide => {
            if opts.force_json {
                opts.print_value(&json!({ "guide": AGENT_GUIDE }), &[])
                    .map_err(|e| CliError::general(e.to_string()))
            } else {
                print!("{AGENT_GUIDE}");
                Ok(())
            }
        }
        Command::Version => {
            let v = env!("CARGO_PKG_VERSION");
            if opts.wants_json() {
                opts.print_value(&json!({ "version": v }), &[])
                    .map_err(|e| CliError::general(e.to_string()))
            } else {
                println!("whagons {v}");
                Ok(())
            }
        }
        Command::Update => {
            let current = env!("CARGO_PKG_VERSION");
            let api_url = resolve_api_url(cli);
            let meta = GatewayClient::new(api_url, ctx.agent_label())
                .ok()
                .map(|c| c);
            let latest = if let Some(c) = meta {
                c.meta()
                    .await
                    .ok()
                    .flatten()
                    .and_then(|m| m.get("cli").and_then(|c| c.get("latest")).and_then(Value::as_str).map(ToOwned::to_owned))
            } else {
                None
            };
            let payload = json!({
                "current": current,
                "latest": latest,
                "upgradeCommands": {
                    "npm": "npm install -g whagons@latest",
                    "homebrew": "brew upgrade whagons",
                    "shell": "curl -fsSL https://docs.staging.whagons.com/install.sh | sh",
                }
            });
            opts.print_value(&payload, &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
        Command::Config { action } => match action {
            ConfigCommand::Path => {
                if opts.wants_json() {
                    opts.print_value(&json!({ "path": ctx.store.path().display().to_string() }), &[])
                        .map_err(|e| CliError::general(e.to_string()))
                } else {
                    println!("{}", ctx.store.path().display());
                    Ok(())
                }
            }
            ConfigCommand::List => {
                let val = execute_tool(ctx, "auth_status", &json!({})).await?;
                opts.print_value(&val, &[])
                    .map_err(|e| CliError::general(e.to_string()))
            }
        },
        Command::Auth { action } => run_auth(cli, ctx, opts, action).await,
        Command::Tasks { action } => run_tasks(cli, ctx, opts, action).await,
        Command::Workspaces(a) => {
            run_ref_list(ctx, opts, "workspaces", None, None, None, a.search.as_deref(), a.all, &[
                Column::new("id", "_id", 36),
                Column::new("name", "name", 40),
                Column::new("type", "type", 16),
                Column::new("description", "description", 60),
            ]).await
        }
        Command::Categories(a) => {
            run_ref_list(ctx, opts, "categories", a.workspace.as_deref(), None, None, a.search.as_deref(), a.all, &[
                Column::new("id", "_id", 36),
                Column::new("name", "name", 40),
                Column::new("workspace", "workspaceId", 36),
                Column::new("enabled", "enabled", 8),
            ]).await
        }
        Command::Statuses(a) => {
            run_ref_list(ctx, opts, "statuses", None, a.category.as_deref(), None, a.search.as_deref(), a.all, &[
                Column::new("id", "_id", 36),
                Column::new("name", "name", 30),
                Column::new("action", "action", 16),
                Column::new("initial", "initial", 8),
                Column::new("final", "final", 8),
            ]).await
        }
        Command::Priorities(a) => {
            run_ref_list(ctx, opts, "priorities", None, a.category.as_deref(), None, a.search.as_deref(), a.all, &[
                Column::new("id", "_id", 36),
                Column::new("name", "name", 30),
                Column::new("category", "categoryId", 36),
                Column::new("order", "order", 8),
            ]).await
        }
        Command::Teams(a) => {
            run_ref_list(ctx, opts, "teams", None, None, None, a.search.as_deref(), a.all, &[
                Column::new("id", "_id", 36),
                Column::new("name", "name", 40),
                Column::new("slug", "slug", 24),
                Column::new("description", "description", 50),
            ]).await
        }
        Command::Users(a) => {
            run_ref_list(ctx, opts, "users", None, None, None, a.search.as_deref(), a.all, &[
                Column::new("id", "id", 36),
                Column::new("name", "name", 36),
                Column::new("email", "email", 40),
            ]).await
        }
        Command::Spots(a) => {
            run_ref_list(ctx, opts, "spots", None, None, None, a.search.as_deref(), a.all, &[
                Column::new("id", "_id", 36),
                Column::new("name", "name", 40),
                Column::new("parent", "parentId", 36),
                Column::new("branch", "isBranch", 8),
            ]).await
        }
        Command::Tags(a) => {
            run_ref_list(ctx, opts, "tags", None, None, None, a.search.as_deref(), a.all, &[
                Column::new("id", "_id", 36),
                Column::new("name", "name", 40),
                Column::new("color", "color", 14),
            ]).await
        }
        Command::Templates(a) => {
            run_ref_list(ctx, opts, "templates", a.workspace.as_deref(), a.category.as_deref(), None, a.search.as_deref(), a.all, &[
                Column::new("id", "_id", 36),
                Column::new("name", "name", 40),
                Column::new("category", "categoryId", 36),
                Column::new("priority", "priorityId", 36),
            ]).await
        }
        Command::CustomFields(a) => {
            run_ref_list(ctx, opts, "custom-fields", None, a.category.as_deref(), a.template.as_deref(), a.search.as_deref(), a.all, &[
                Column::new("id", "fieldId", 36),
                Column::new("name", "name", 36),
                Column::new("type", "fieldType", 16),
                Column::new("required", "isRequired", 8),
            ]).await
        }
        Command::Comments { action } => match action {
            CommentsCommand::List { task, all } => {
                run_task_subresource(ctx, opts, "task-comments", task, *all, &[
                    Column::new("author", "authorName", 22),
                    Column::new("user", "userId", 18),
                    Column::new("note", "note", 90),
                ]).await
            }
            CommentsCommand::Add { task, text } => {
                run_add_comment(ctx, opts, task, text).await
            }
        },
        Command::Assistant { action } => run_assistant(ctx, opts, action).await,
        Command::Functions { action } => run_functions(ctx, opts, action).await,
        Command::Call {
            path,
            json_args,
            data,
            args,
            kind,
            dry_run,
        } => {
            let parsed_args = parse_call_args(json_args.as_deref(), data.as_deref(), args)?;
            if *dry_run {
                let preview = json!({ "path": path, "args": parsed_args });
                return opts
                    .print_value(&preview, &[])
                    .map_err(|e| CliError::general(e.to_string()));
            }
            // If direct Gonvex profile or explicit kind, use whagons_call; otherwise use call_function with destructive check.
            let profile = ctx.resolve_profile(&json!({}))?;
            let val = match (&profile.auth, kind) {
                (ProfileAuth::GonvexDirect { .. }, _) | (_, Some(_)) => {
                    let mut payload = json!({ "path": path, "args": parsed_args });
                    if let Some(k) = kind {
                        payload["kind"] = json!(k);
                    }
                    execute_tool(ctx, "whagons_call", &payload).await?
                }
                _ => {
                    execute_tool(
                        ctx,
                        "call_function",
                        &json!({ "path": path, "args": parsed_args, "confirm": cli.yes }),
                    )
                    .await?
                }
            };
            opts.print_value(&val, &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
        Command::Api {
            method,
            path,
            data,
            args,
            query,
            headers,
            all,
            include,
        } => run_api(cli, ctx, opts, method, path, data.as_deref(), args, query, headers, *all, *include).await,
        Command::Docs { action } => run_docs(opts, action).await,
        Command::Vertical { action } => run_vertical(ctx, opts, action).await,
        Command::Skill { action } => match action {
            SkillCommand::List => {
                let val = execute_tool(ctx, "vertical_skill", &json!({})).await?;
                opts.print_value(&val, &[])
                    .map_err(|e| CliError::general(e.to_string()))
            }
            SkillCommand::Show { name } => {
                let skill = find_skill(name).ok_or_else(|| {
                    let names: Vec<&str> = SKILLS.iter().map(|s| s.name).collect();
                    CliError::not_found(
                        format!("unknown skill '{name}'"),
                        Some(&format!("available skills: {}", names.join(", "))),
                    )
                })?;
                if opts.force_json {
                    opts.print_value(
                        &json!({ "name": skill.name, "title": skill.title, "content": skill.content }),
                        &[],
                    )
                    .map_err(|e| CliError::general(e.to_string()))
                } else {
                    println!("{}", skill.content);
                    Ok(())
                }
            }
        },
    }
}

fn resolve_api_url(cli: &Cli) -> String {
    if let Some(ref url) = cli.api_url {
        return url.trim().trim_end_matches('/').to_owned();
    }
    if let Some(ref env_name) = cli.env {
        return default_api_url_for_env(Some(env_name));
    }
    default_api_url_from_env()
}

async fn run_auth(
    cli: &Cli,
    ctx: &ToolContext,
    opts: OutputOptions,
    action: &AuthCommand,
) -> Result<(), CliError> {
    match action {
        AuthCommand::Status | AuthCommand::List => {
            let val = execute_tool(ctx, "auth_status", &json!({})).await?;
            opts.print_value(&val, &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
        AuthCommand::Switch { profile } => {
            let ok = ctx
                .store
                .set_active_profile(profile)
                .map_err(|e| CliError::general(e.to_string()))?;
            if !ok {
                return Err(CliError::not_found(
                    format!("profile '{profile}' not found"),
                    Some("run `whagons auth list` to see saved profiles"),
                ));
            }
            opts.print_value(&json!({ "ok": true, "activeProfile": profile }), &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
        AuthCommand::Token => {
            let profile = ctx.resolve_profile(&json!({}))?;
            let secret = match profile.auth {
                ProfileAuth::Gateway { api_key, .. } => api_key,
                ProfileAuth::GonvexDirect { access_token, .. } => access_token,
            };
            println!("{secret}");
            Ok(())
        }
        AuthCommand::Logout => {
            let val = execute_tool(ctx, "auth_logout", &json!({})).await?;
            opts.print_value(&val, &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
        AuthCommand::Wait { timeout } => {
            let val = execute_tool(
                ctx,
                "auth_complete",
                &json!({ "wait": true, "timeoutSeconds": timeout }),
            )
            .await?;
            opts.print_value(&val, &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
        AuthCommand::Login {
            tenant,
            with_token,
            no_wait,
            timeout,
            gonvex_url,
            project,
            email,
            password_stdin,
            api_key,
        } => {
            let profile_name = cli
                .profile
                .clone()
                .unwrap_or_else(|| DEFAULT_PROFILE_NAME.to_owned());

            // Mode 1: Direct Cloudflare Workers / Gonvex v2 WebSocket login
            if let Some(gurl) = gonvex_url {
                let project_id = project
                    .as_deref()
                    .ok_or_else(|| CliError::usage("--project is required with --gonvex-url"))?;
                let tenant_id = tenant
                    .as_deref()
                    .ok_or_else(|| CliError::usage("--tenant is required with --gonvex-url"))?;
                let email = email
                    .as_deref()
                    .ok_or_else(|| CliError::usage("--email is required with --gonvex-url"))?;
                let password = if *password_stdin {
                    read_stdin_line()?
                } else {
                    std::env::var("WHAGONS_PASSWORD").map_err(|_| {
                        CliError::usage(
                            "pass --password-stdin (e.g. `printf '%s' \"$PASSWORD\" | whagons auth login ... --password-stdin`) or set WHAGONS_PASSWORD",
                        )
                    })?
                };
                let ws_url = normalize_gonvex_ws_url(gurl, project_id);
                let session = gonvex_ws::password_login(
                    &ws_url,
                    project_id,
                    email,
                    &password,
                    Some(tenant_id),
                )
                .await
                .map_err(|e| CliError::general(e.to_string()))?;
                let user = session.user.or_else(|| {
                    Some(AuthUser {
                        id: None,
                        email: Some(email.to_owned()),
                        name: None,
                    })
                });
                let profile = AuthProfile {
                    name: profile_name,
                    auth: ProfileAuth::GonvexDirect {
                        gonvex_url: ws_url,
                        project_id: project_id.to_owned(),
                        tenant_id: session.active_tenant_id.unwrap_or_else(|| tenant_id.to_owned()),
                        access_token: session.access_token,
                        refresh_token: session.refresh_token,
                        access_expires_at: session.access_expires_at,
                        refresh_expires_at: session.refresh_expires_at,
                        app_url: None,
                    },
                    user,
                    default_plugin: None,
                };
                ctx.store
                    .upsert_profile(profile.clone(), true)
                    .map_err(|e| CliError::general(e.to_string()))?;
                return opts
                    .print_value(&json!({ "status": "authenticated", "profile": profile.redacted_summary() }), &[])
                    .map_err(|e| CliError::general(e.to_string()));
            }

            // Mode 2: Existing API key (--with-token or --api-key)
            if *with_token || api_key.is_some() {
                let raw_key = match api_key {
                    Some(k) => k.trim().to_owned(),
                    None => read_stdin_line()?,
                };
                if raw_key.is_empty() {
                    return Err(CliError::usage("API key is empty"));
                }
                let tenant_id = tenant.as_deref().ok_or_else(|| {
                    CliError::usage("--tenant is required when logging in with an API key")
                })?;
                let api_url = resolve_api_url(cli);
                let client = GatewayClient::new(api_url.clone(), ctx.agent_label())
                    .map_err(|e| CliError::from_gateway(&e))?;
                let ident = client
                    .identity(&raw_key, tenant_id)
                    .await
                    .map_err(|e| CliError::from_gateway(&e))?;
                let user = Some(AuthUser {
                    id: ident.get("userId").and_then(Value::as_str).map(ToOwned::to_owned),
                    email: ident.get("email").and_then(Value::as_str).map(ToOwned::to_owned),
                    name: ident.get("name").and_then(Value::as_str).map(ToOwned::to_owned),
                });
                let profile = AuthProfile {
                    name: profile_name,
                    auth: ProfileAuth::Gateway {
                        api_url,
                        api_key: raw_key,
                        tenant_id: ident
                            .get("tenantId")
                            .and_then(Value::as_str)
                            .unwrap_or(tenant_id)
                            .to_owned(),
                        project_id: None,
                        tenant_domain: Some(tenant_id.to_owned()),
                        app_url: None,
                        key_id: ident.get("keyId").and_then(Value::as_str).map(ToOwned::to_owned),
                        key_name: ident.get("keyName").and_then(Value::as_str).map(ToOwned::to_owned),
                        expires_at: ident.get("expiresAt").and_then(Value::as_i64),
                    },
                    user,
                    default_plugin: None,
                };
                ctx.store
                    .upsert_profile(profile.clone(), true)
                    .map_err(|e| CliError::general(e.to_string()))?;
                return opts
                    .print_value(&json!({ "status": "authenticated", "profile": profile.redacted_summary() }), &[])
                    .map_err(|e| CliError::general(e.to_string()));
            }

            // Mode 3 (default): 8-letter browser device login via /cli/authorize
            let resolved_url = resolve_api_url(cli);
            let login_ctx = ToolContext::new(
                AuthStore::from_path(ctx.store.path().to_path_buf()),
                ctx.default_repo_dir.clone(),
                ctx.default_profile.clone(),
            )
            .with_allowed_api_url(resolved_url.clone())
            .with_agent(ctx.agent_label());

            let mut start_args = json!({ "profile": profile_name, "apiUrl": resolved_url });
            if let Some(t) = tenant {
                start_args["tenant"] = json!(t);
            }
            let started = execute_tool(&login_ctx, "auth_start", &start_args).await?;
            if *no_wait {
                return opts
                    .print_value(&started, &[])
                    .map_err(|e| CliError::general(e.to_string()));
            }
            let code = started["userCode"].as_str().unwrap_or("");
            let link = started["verificationUriComplete"].as_str().unwrap_or("");
            opts.info(&format!("\nOpen this link in your browser to approve login:\n  {link}\n  Code: {code}\n\nWaiting for approval..."));
            let completed = execute_tool(
                &login_ctx,
                "auth_complete",
                &json!({ "wait": true, "timeoutSeconds": timeout }),
            )
            .await?;
            opts.print_value(&completed, &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
    }
}

async fn run_tasks(
    cli: &Cli,
    ctx: &ToolContext,
    opts: OutputOptions,
    action: &TasksCommand,
) -> Result<(), CliError> {
    let profile = ctx.resolve_profile(&json!({}))?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;

    match action {
        TasksCommand::List {
            workspace,
            status,
            priority,
            category,
            team,
            spot,
            template,
            assigned_to,
            mine,
            search,
            limit,
            cursor,
            all,
        } => {
            let mut resolver = Resolver::new(&client, &api_key, &tenant_id);
            let mut query: Vec<(String, String)> = Vec::new();
            if let Some(ws) = workspace {
                query.push(("workspaceId".to_owned(), resolver.resolve("workspace", ws, &[]).await?));
            }
            let mut cat_scope: Vec<(String, String)> = Vec::new();
            if let Some(cat) = category {
                let id = resolver.resolve("category", cat, &[]).await?;
                query.push(("categoryId".to_owned(), id.clone()));
                cat_scope.push(("categoryId".to_owned(), id));
            }
            if let Some(st) = status {
                query.push(("statusId".to_owned(), resolver.resolve("status", st, &cat_scope).await?));
            }
            if let Some(pr) = priority {
                query.push(("priorityId".to_owned(), resolver.resolve("priority", pr, &cat_scope).await?));
            }
            if let Some(t) = team {
                query.push(("teamId".to_owned(), resolver.resolve("team", t, &[]).await?));
            }
            if let Some(sp) = spot {
                query.push(("spotId".to_owned(), resolver.resolve("spot", sp, &[]).await?));
            }
            if let Some(tpl) = template {
                query.push(("templateId".to_owned(), resolver.resolve("template", tpl, &[]).await?));
            }
            if let Some(u) = assigned_to {
                query.push(("assignedTo".to_owned(), resolver.resolve("user", u, &[]).await?));
            }
            if *mine {
                query.push(("assignedToMe".to_owned(), "true".to_owned()));
            }
            if let Some(s) = search {
                query.push(("search".to_owned(), s.clone()));
            }
            if let Some(n) = limit {
                query.push(("limit".to_owned(), n.to_string()));
            }
            if let Some(c) = cursor {
                query.push(("cursor".to_owned(), c.clone()));
            }
            let val = if *all {
                Value::Array(
                    client
                        .paginate(&api_key, &tenant_id, "/api/v1/tasks", &query)
                        .await
                        .map_err(|e| CliError::from_gateway(&e))?,
                )
            } else {
                client
                    .get_json(&api_key, &tenant_id, "/api/v1/tasks", &query)
                    .await
                    .map_err(|e| CliError::from_gateway(&e))?
            };
            opts.print_value(&val, &[
                Column::new("#", "id", 10),
                Column::new("name", "name", 60),
                Column::new("status", "statusId", 24),
                Column::new("priority", "priorityId", 18),
                Column::new("workspace", "workspaceId", 24),
            ])
            .map_err(|e| CliError::general(e.to_string()))
        }
        TasksCommand::Get { task } => {
            let val = get_task(&client, &api_key, &tenant_id, task).await?;
            opts.print_value(&val, &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
        TasksCommand::Create {
            name,
            workspace,
            description,
            category,
            priority,
            team,
            spot,
            template,
            due,
            start,
            assign,
            tags,
            fields,
        } => {
            let mut resolver = Resolver::new(&client, &api_key, &tenant_id);
            let mut body = Map::new();
            body.insert("name".to_owned(), json!(name.trim()));
            body.insert("workspaceId".to_owned(), json!(resolver.resolve("workspace", workspace, &[]).await?));
            if let Some(d) = description {
                body.insert("description".to_owned(), json!(d));
            }
            let mut cat_scope: Vec<(String, String)> = Vec::new();
            let mut cat_id: Option<String> = None;
            if let Some(c) = category {
                let id = resolver.resolve("category", c, &[]).await?;
                body.insert("categoryId".to_owned(), json!(id.clone()));
                cat_scope.push(("categoryId".to_owned(), id.clone()));
                cat_id = Some(id);
            }
            if let Some(p) = priority {
                body.insert("priorityId".to_owned(), json!(resolver.resolve("priority", p, &cat_scope).await?));
            }
            if let Some(t) = team {
                body.insert("teamId".to_owned(), json!(resolver.resolve("team", t, &[]).await?));
            }
            if let Some(sp) = spot {
                body.insert("spotId".to_owned(), json!(resolver.resolve("spot", sp, &[]).await?));
            }
            if let Some(tpl) = template {
                body.insert("templateId".to_owned(), json!(resolver.resolve("template", tpl, &[]).await?));
            }
            if let Some(d) = due {
                body.insert("dueDate".to_owned(), json!(parse_when(d)?));
            }
            if let Some(s) = start {
                body.insert("startDate".to_owned(), json!(parse_when(s)?));
            }
            if !assign.is_empty() {
                body.insert("userIds".to_owned(), json!(resolver.resolve_many("user", assign, &[]).await?));
            }
            if !tags.is_empty() {
                body.insert("tagIds".to_owned(), json!(resolver.resolve_many("tag", tags, &[]).await?));
            }
            if !fields.is_empty() {
                let cf = build_custom_field_values(&client, &api_key, &tenant_id, fields, cat_id.as_deref()).await?;
                body.insert("customFieldValues".to_owned(), json!(cf));
            }
            let val = client
                .send_json(&api_key, &tenant_id, Method::POST, "/api/v1/tasks", &[], Some(&Value::Object(body)))
                .await
                .map_err(|e| CliError::from_gateway(&e))?;
            opts.print_value(&val, &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
        TasksCommand::Update {
            task,
            name,
            description,
            status,
            priority,
            category,
            team,
            spot,
            template,
            due,
            start,
        } => {
            let existing = get_task(&client, &api_key, &tenant_id, task).await?;
            let task_id = value_text(existing.get("_id"));
            let mut cat_id = value_text(existing.get("categoryId"));
            let mut resolver = Resolver::new(&client, &api_key, &tenant_id);
            let mut updates = Map::new();
            if let Some(n) = name {
                updates.insert("name".to_owned(), json!(n));
            }
            if let Some(d) = description {
                updates.insert("description".to_owned(), json!(d));
            }
            if let Some(c) = category {
                let id = resolver.resolve("category", c, &[]).await?;
                updates.insert("categoryId".to_owned(), json!(id.clone()));
                cat_id = id;
            }
            let cat_scope: Vec<(String, String)> = if cat_id.is_empty() {
                Vec::new()
            } else {
                vec![("categoryId".to_owned(), cat_id)]
            };
            if let Some(st) = status {
                updates.insert("statusId".to_owned(), json!(resolver.resolve("status", st, &cat_scope).await?));
            }
            if let Some(p) = priority {
                updates.insert("priorityId".to_owned(), json!(resolver.resolve("priority", p, &cat_scope).await?));
            }
            if let Some(t) = team {
                updates.insert("teamId".to_owned(), json!(resolver.resolve("team", t, &[]).await?));
            }
            if let Some(sp) = spot {
                updates.insert("spotId".to_owned(), json!(resolver.resolve("spot", sp, &[]).await?));
            }
            if let Some(tpl) = template {
                updates.insert("templateId".to_owned(), json!(resolver.resolve("template", tpl, &[]).await?));
            }
            if let Some(d) = due {
                updates.insert("dueDate".to_owned(), json!(parse_when(d)?));
            }
            if let Some(s) = start {
                updates.insert("startDate".to_owned(), json!(parse_when(s)?));
            }
            if updates.is_empty() {
                return Err(CliError::usage("nothing to update; pass at least one flag"));
            }
            let val = client
                .send_json(&api_key, &tenant_id, Method::PATCH, "/api/v1/tasks", &[], Some(&json!({ "taskId": task_id, "updates": updates })))
                .await
                .map_err(|e| CliError::from_gateway(&e))?;
            opts.print_value(&val, &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
        TasksCommand::Delete { task } => {
            if !cli.yes {
                return Err(CliError::usage(format!(
                    "deleting task '{task}' is destructive; re-run with --yes to confirm"
                )));
            }
            let id = resolve_task_id(&client, &api_key, &tenant_id, task).await?;
            let val = client
                .send_json(
                    &api_key,
                    &tenant_id,
                    Method::DELETE,
                    "/api/v1/tasks",
                    &[("taskId".to_owned(), id.clone())],
                    Some(&json!({ "taskId": id })),
                )
                .await
                .map_err(|e| CliError::from_gateway(&e))?;
            opts.print_value(&val, &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
        TasksCommand::Comment { task, text } => run_add_comment(ctx, opts, task, text).await,
        TasksCommand::Comments { task, all } => {
            run_task_subresource(ctx, opts, "task-comments", task, *all, &[
                Column::new("author", "authorName", 22),
                Column::new("user", "userId", 18),
                Column::new("note", "note", 90),
            ])
            .await
        }
        TasksCommand::Assign { task, users, remove, replace } => {
            run_task_links(&client, &api_key, &tenant_id, opts, "task-assignments", "user", "userIds", task, users, *remove, *replace).await
        }
        TasksCommand::Tag { task, tags, remove, replace } => {
            run_task_links(&client, &api_key, &tenant_id, opts, "task-tags", "tag", "tagIds", task, tags, *remove, *replace).await
        }
        TasksCommand::Logs { task, all } => {
            run_task_subresource(ctx, opts, "task-logs", task, *all, &[
                Column::new("action", "action", 22),
                Column::new("user", "userId", 18),
                Column::new("agent", "newValues.agentName", 24),
                Column::new("new", "newValues", 70),
            ])
            .await
        }
        TasksCommand::Approve { task, reject, comment, context } => {
            let id = resolve_task_id(&client, &api_key, &tenant_id, task).await?;
            let mut body = json!({
                "taskId": id,
                "decision": if *reject { "rejected" } else { "approved" },
            });
            if let Some(c) = comment {
                body["comment"] = json!(c);
            }
            if let Some(c) = context {
                body["contextId"] = json!(c);
            }
            let val = client
                .send_json(&api_key, &tenant_id, Method::POST, "/api/v1/task-approval", &[], Some(&body))
                .await
                .map_err(|e| CliError::from_gateway(&e))?;
            opts.print_value(&val, &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
        TasksCommand::Acknowledge { task, comment } => {
            let id = resolve_task_id(&client, &api_key, &tenant_id, task).await?;
            let mut body = json!({ "taskId": id });
            if let Some(c) = comment {
                body["comment"] = json!(c);
            }
            let val = client
                .send_json(&api_key, &tenant_id, Method::POST, "/api/v1/task-acknowledgment", &[], Some(&body))
                .await
                .map_err(|e| CliError::from_gateway(&e))?;
            opts.print_value(&val, &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
        TasksCommand::Fields { task, sets } => {
            if sets.is_empty() {
                return run_task_subresource(ctx, opts, "task-custom-field-values", task, true, &[
                    Column::new("field", "name", 30),
                    Column::new("type", "type", 16),
                    Column::new("value", "value", 60),
                ])
                .await;
            }
            let existing = get_task(&client, &api_key, &tenant_id, task).await?;
            let task_id = value_text(existing.get("_id"));
            let cat_id = value_text(existing.get("categoryId"));
            let values = build_custom_field_values(
                &client,
                &api_key,
                &tenant_id,
                sets,
                if cat_id.is_empty() { None } else { Some(cat_id.as_str()) },
            )
            .await?;
            let val = client
                .send_json(
                    &api_key,
                    &tenant_id,
                    Method::POST,
                    "/api/v1/task-custom-field-values",
                    &[],
                    Some(&json!({ "taskId": task_id, "customFieldValues": values })),
                )
                .await
                .map_err(|e| CliError::from_gateway(&e))?;
            opts.print_value(&val, &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
        TasksCommand::Open { task } => {
            let cleaned = task.trim().trim_start_matches('#');
            if cleaned.is_empty() {
                return Err(CliError::usage("missing task number or id"));
            }
            let param = if is_numeric_task_ref(cleaned) {
                format!("search={cleaned}&taskOpen=details")
            } else {
                format!("task={cleaned}&taskOpen=details")
            };
            let url = format!("{}/workspace/all?{param}", profile.tenant_app_url());
            opts.print_value(&json!({ "url": url }), &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
    }
}

async fn run_add_comment(
    ctx: &ToolContext,
    opts: OutputOptions,
    task: &str,
    words: &[String],
) -> Result<(), CliError> {
    let mut note = words.join(" ");
    if note.trim() == "-" {
        let mut buf = String::new();
        io::stdin()
            .take(1 << 20)
            .read_to_string(&mut buf)
            .map_err(|e| CliError::general(e.to_string()))?;
        note = buf;
    }
    let note = note.trim();
    if note.is_empty() {
        return Err(CliError::usage("the comment is empty"));
    }
    let val = execute_tool(
        ctx,
        "comment_on_task",
        &json!({ "task": task, "text": note }),
    )
    .await?;
    opts.print_value(&val, &[])
        .map_err(|e| CliError::general(e.to_string()))
}

async fn run_task_subresource(
    ctx: &ToolContext,
    opts: OutputOptions,
    endpoint: &str,
    task: &str,
    all: bool,
    columns: &[Column],
) -> Result<(), CliError> {
    let profile = ctx.resolve_profile(&json!({}))?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;
    let task_id = resolve_task_id(&client, &api_key, &tenant_id, task).await?;
    let path = format!("/api/v1/{endpoint}");
    let query = vec![("taskId".to_owned(), task_id)];
    let val = if all {
        Value::Array(
            client
                .paginate(&api_key, &tenant_id, &path, &query)
                .await
                .map_err(|e| CliError::from_gateway(&e))?,
        )
    } else {
        client
            .get_json(&api_key, &tenant_id, &path, &query)
            .await
            .map_err(|e| CliError::from_gateway(&e))?
    };
    opts.print_value(&val, columns)
        .map_err(|e| CliError::general(e.to_string()))
}

#[allow(clippy::too_many_arguments)]
async fn run_task_links(
    client: &GatewayClient,
    api_key: &str,
    tenant_id: &str,
    opts: OutputOptions,
    endpoint: &str,
    kind: &str,
    field: &str,
    task: &str,
    values: &[String],
    remove: bool,
    replace: bool,
) -> Result<(), CliError> {
    if remove && replace {
        return Err(CliError::usage("--remove and --replace cannot be combined"));
    }
    let task_id = resolve_task_id(client, api_key, tenant_id, task).await?;
    let mut resolver = Resolver::new(client, api_key, tenant_id);
    let ids = resolver.resolve_many(kind, values, &[]).await?;
    let mode = if remove {
        "remove"
    } else if replace {
        "set"
    } else {
        "add"
    };
    let val = client
        .send_json(
            api_key,
            tenant_id,
            Method::POST,
            &format!("/api/v1/{endpoint}"),
            &[],
            Some(&json!({ "taskId": task_id, "mode": mode, field: ids })),
        )
        .await
        .map_err(|e| CliError::from_gateway(&e))?;
    opts.print_value(&val, &[])
        .map_err(|e| CliError::general(e.to_string()))
}

#[allow(clippy::too_many_arguments)]
async fn run_ref_list(
    ctx: &ToolContext,
    opts: OutputOptions,
    endpoint: &str,
    workspace: Option<&str>,
    category: Option<&str>,
    template: Option<&str>,
    search: Option<&str>,
    all: bool,
    columns: &[Column],
) -> Result<(), CliError> {
    let profile = ctx.resolve_profile(&json!({}))?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;
    let mut resolver = Resolver::new(&client, &api_key, &tenant_id);
    let mut query = vec![("limit".to_owned(), "500".to_owned())];
    if let Some(ws) = workspace {
        query.push(("workspaceId".to_owned(), resolver.resolve("workspace", ws, &[]).await?));
    }
    if let Some(cat) = category {
        query.push(("categoryId".to_owned(), resolver.resolve("category", cat, &[]).await?));
    }
    if let Some(tpl) = template {
        query.push(("templateId".to_owned(), resolver.resolve("template", tpl, &[]).await?));
    }
    let mut rows = client
        .paginate(&api_key, &tenant_id, &format!("/api/v1/{endpoint}"), &query)
        .await
        .map_err(|e| CliError::from_gateway(&e))?;
    if !all && rows.len() > 500 {
        rows.truncate(500);
    }
    if let Some(s) = search {
        let needle = fold(s);
        rows.retain(|r| {
            ["name", "email", "apodo", "slug"]
                .iter()
                .any(|f| fold(&value_text(r.get(*f))).contains(&needle))
        });
    }
    opts.print_value(&Value::Array(rows), columns)
        .map_err(|e| CliError::general(e.to_string()))
}

async fn run_assistant(
    ctx: &ToolContext,
    opts: OutputOptions,
    action: &AssistantCommand,
) -> Result<(), CliError> {
    let profile = ctx.resolve_profile(&json!({}))?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;
    match action {
        AssistantCommand::Conversations { status, search, limit } => {
            let mut query = Vec::new();
            if let Some(s) = status {
                query.push(("status".to_owned(), s.clone()));
            }
            if let Some(s) = search {
                query.push(("search".to_owned(), s.clone()));
            }
            if let Some(n) = limit {
                query.push(("limit".to_owned(), n.to_string()));
            }
            let val = client
                .get_json(&api_key, &tenant_id, "/api/v1/assistant-conversations", &query)
                .await
                .map_err(|e| CliError::from_gateway(&e))?;
            opts.print_value(&val, &[
                Column::new("id", "conversationId", 36),
                Column::new("title", "title", 50),
                Column::new("status", "status", 14),
                Column::new("messages", "messageCount", 10),
            ])
            .map_err(|e| CliError::general(e.to_string()))
        }
        AssistantCommand::Messages { conversation_id, all } => {
            let query = vec![("conversationId".to_owned(), conversation_id.clone())];
            let val = if *all {
                Value::Array(
                    client
                        .paginate(&api_key, &tenant_id, "/api/v1/assistant-messages", &query)
                        .await
                        .map_err(|e| CliError::from_gateway(&e))?,
                )
            } else {
                client
                    .get_json(&api_key, &tenant_id, "/api/v1/assistant-messages", &query)
                    .await
                    .map_err(|e| CliError::from_gateway(&e))?
            };
            opts.print_value(&val, &[
                Column::new("role", "role", 14),
                Column::new("content", "content", 100),
            ])
            .map_err(|e| CliError::general(e.to_string()))
        }
    }
}

async fn run_functions(
    ctx: &ToolContext,
    opts: OutputOptions,
    action: &FunctionsCommand,
) -> Result<(), CliError> {
    let profile = ctx.resolve_profile(&json!({}))?;
    let (client, api_key, tenant_id) = gateway_from_profile(ctx, &profile)?;
    let fn_cols = [
        Column::new("path", "path", 48),
        Column::new("kind", "kind", 12),
        Column::new("confirm", "confirmation", 14),
        Column::new("description", "description", 76),
    ];
    match action {
        FunctionsCommand::List { search, kind, schema } => {
            let list = client
                .list_functions(&api_key, &tenant_id, search.as_deref(), kind.as_deref(), *schema)
                .await
                .map_err(|e| CliError::from_gateway(&e))?;
            opts.print_value(&Value::Array(list), &fn_cols)
                .map_err(|e| CliError::general(e.to_string()))
        }
        FunctionsCommand::Search { words, kind } => {
            let q = words.join(" ");
            let list = client
                .list_functions(&api_key, &tenant_id, Some(&q), kind.as_deref(), false)
                .await
                .map_err(|e| CliError::from_gateway(&e))?;
            opts.print_value(&Value::Array(list), &fn_cols)
                .map_err(|e| CliError::general(e.to_string()))
        }
        FunctionsCommand::Describe { path } => {
            let val = client
                .get_function(&api_key, &tenant_id, path)
                .await
                .map_err(|e| CliError::from_gateway(&e))?;
            opts.print_value(&val, &[])
                .map_err(|e| CliError::general(e.to_string()))
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_api(
    cli: &Cli,
    ctx: &ToolContext,
    opts: OutputOptions,
    method_raw: &str,
    raw_path: &str,
    data: Option<&str>,
    args: &[String],
    query_pairs: &[String],
    header_pairs: &[String],
    all: bool,
    include: bool,
) -> Result<(), CliError> {
    let method = match method_raw.trim().to_ascii_uppercase().as_str() {
        "GET" => Method::GET,
        "POST" => Method::POST,
        "PATCH" => Method::PATCH,
        "PUT" => Method::PUT,
        "DELETE" => Method::DELETE,
        "HEAD" => Method::HEAD,
        other => return Err(CliError::usage(format!("unsupported method '{other}'"))),
    };
    let path = normalize_api_path(raw_path);
    let mut query = Vec::new();
    for pair in query_pairs {
        let Some((k, v)) = pair.split_once('=') else {
            return Err(CliError::usage(format!("-Q expects key=value, got {pair:?}")));
        };
        query.push((k.to_owned(), v.to_owned()));
    }
    let mut extra_headers = Vec::new();
    for pair in header_pairs {
        let Some((k, v)) = pair.split_once(':') else {
            return Err(CliError::usage(format!("-H expects 'Name: Value', got {pair:?}")));
        };
        extra_headers.push((k.trim().to_owned(), v.trim().to_owned()));
    }
    let body = if data.is_some() || !args.is_empty() {
        Some(parse_call_args(None, data, args)?)
    } else {
        None
    };

    let is_public = path.starts_with("/api/v1/meta") || path.starts_with("/api/v1/cli/login");
    let (client, api_key, tenant_id) = match ctx.resolve_profile(&json!({})) {
        Ok(profile) => {
            let (c, k, t) = gateway_from_profile(ctx, &profile)?;
            (c, Some(k), Some(t))
        }
        Err(_) if is_public => {
            let c = GatewayClient::new(resolve_api_url(cli), ctx.agent_label())
                .map_err(|e| CliError::from_gateway(&e))?;
            (c, None, None)
        }
        Err(e) => return Err(CliError::from(e)),
    };

    if all && method == Method::GET {
        let rows = client
            .paginate(
                api_key.as_deref().unwrap_or(""),
                tenant_id.as_deref().unwrap_or(""),
                &path,
                &query,
            )
            .await
            .map_err(|e| CliError::from_gateway(&e))?;
        return opts
            .print_value(&Value::Array(rows), &[])
            .map_err(|e| CliError::general(e.to_string()));
    }

    let resp = client
        .raw_request(
            method,
            &path,
            &query,
            body.as_ref(),
            api_key.as_deref(),
            tenant_id.as_deref(),
            &extra_headers,
        )
        .await
        .map_err(|e| CliError::from_gateway(&e))?;
    if include {
        eprintln!("HTTP {}", resp.status);
        for (k, v) in &resp.headers {
            if let Ok(s) = v.to_str() {
                eprintln!("{k}: {s}");
            }
        }
        eprintln!();
    }
    if resp.body.trim().is_empty() {
        return opts
            .print_value(&json!({ "status": resp.status }), &[])
            .map_err(|e| CliError::general(e.to_string()));
    }
    if let Ok(parsed) = serde_json::from_str::<Value>(&resp.body) {
        opts.print_value(&parsed, &[])
            .map_err(|e| CliError::general(e.to_string()))
    } else {
        print!("{}", resp.body);
        Ok(())
    }
}

async fn run_docs(opts: OutputOptions, action: &DocsCommand) -> Result<(), CliError> {
    let base = docs_base_url();
    match action {
        DocsCommand::Search { query, limit } => {
            let val = search_docs(&base, &query.join(" "), *limit).await?;
            opts.print_value(&val, &[
                Column::new("path", "path", 44),
                Column::new("title", "title", 40),
                Column::new("matches", "snippets", 60),
            ])
            .map_err(|e| CliError::general(e.to_string()))
        }
        DocsCommand::Read { path } => {
            let content = read_doc(&base, path).await?;
            if opts.force_json {
                opts.print_value(&json!({ "path": path, "content": content }), &[])
                    .map_err(|e| CliError::general(e.to_string()))
            } else {
                print!("{content}");
                Ok(())
            }
        }
    }
}

async fn run_vertical(
    ctx: &ToolContext,
    opts: OutputOptions,
    action: &VerticalCommand,
) -> Result<(), CliError> {
    let val = match action {
        VerticalCommand::Check { path } => {
            let report = check_vertical_repo(path);
            serde_json::to_value(report).map_err(|e| CliError::general(e.to_string()))?
        }
        VerticalCommand::Config { plugin } => {
            let mut args = json!({});
            if let Some(p) = plugin {
                args["plugin"] = json!(p);
            }
            execute_tool(ctx, "vertical_get_config", &args).await?
        }
        VerticalCommand::SetPolicies { plugin, collections } => {
            let parsed: Value = serde_json::from_str(collections)
                .map_err(|e| CliError::usage(format!("invalid --collections JSON: {e}")))?;
            execute_tool(
                ctx,
                "vertical_set_collection_policies",
                &json!({ "plugin": plugin, "collections": parsed }),
            )
            .await?
        }
        VerticalCommand::Stats { plugin, collection } => {
            let mut args = json!({ "plugin": plugin });
            if let Some(c) = collection {
                args["collection"] = json!(c);
            }
            execute_tool(ctx, "vertical_collection_stats", &args).await?
        }
        VerticalCommand::Records { plugin, collection, key_prefix, limit } => {
            let mut args = json!({ "plugin": plugin, "collection": collection, "limit": limit });
            if let Some(kp) = key_prefix {
                args["keyPrefix"] = json!(kp);
            }
            execute_tool(ctx, "vertical_list_records", &args).await?
        }
        VerticalCommand::Upsert { plugin, collection, key, data } => {
            let parsed: Value = serde_json::from_str(data)
                .map_err(|e| CliError::usage(format!("invalid --data JSON: {e}")))?;
            execute_tool(
                ctx,
                "vertical_upsert_record",
                &json!({ "plugin": plugin, "collection": collection, "key": key, "data": parsed }),
            )
            .await?
        }
        VerticalCommand::Remove { plugin, collection, key } => {
            execute_tool(
                ctx,
                "vertical_remove_record",
                &json!({ "plugin": plugin, "collection": collection, "key": key }),
            )
            .await?
        }
        VerticalCommand::Migrate {
            plugin,
            source,
            target,
            operation,
            key_prefix,
            strip_key_prefix,
            add_key_prefix,
            backup,
            apply,
        } => {
            let mut args = json!({
                "plugin": plugin,
                "sourceCollection": source,
                "operation": operation,
                "dryRun": !apply,
            });
            if let Some(t) = target {
                args["targetCollection"] = json!(t);
            }
            if let Some(kp) = key_prefix {
                args["keyPrefix"] = json!(kp);
            }
            if let Some(s) = strip_key_prefix {
                args["stripKeyPrefix"] = json!(s);
            }
            if let Some(a) = add_key_prefix {
                args["addKeyPrefix"] = json!(a);
            }
            if let Some(b) = backup {
                args["backupPath"] = json!(b);
            }
            execute_tool(ctx, "vertical_migrate_records", &args).await?
        }
    };
    opts.print_value(&val, &[])
        .map_err(|e| CliError::general(e.to_string()))
}

fn normalize_api_path(raw: &str) -> String {
    let mut path = raw.trim().to_owned();
    if path.starts_with("http://") || path.starts_with("https://") {
        if let Ok(u) = url::Url::parse(&path) {
            path = match u.query() {
                Some(q) => format!("{}?{q}", u.path()),
                None => u.path().to_owned(),
            };
        }
    }
    if !path.starts_with('/') {
        path = format!("/{path}");
    }
    if !path.starts_with("/api/") && path != "/healthz" && path != "/readyz" {
        path = format!("/api/v1{path}");
    }
    path
}

fn parse_call_args(
    inline: Option<&str>,
    data: Option<&str>,
    pairs: &[String],
) -> Result<Value, CliError> {
    let mut obj = Map::new();
    let raw_src = data.or(inline);
    if let Some(src) = raw_src {
        let raw_text = if src == "-" {
            let mut buf = String::new();
            io::stdin()
                .take(16 << 20)
                .read_to_string(&mut buf)
                .map_err(|e| CliError::usage(format!("read stdin: {e}")))?;
            buf
        } else if let Some(file_path) = src.strip_prefix('@') {
            std::fs::read_to_string(file_path)
                .map_err(|e| CliError::usage(format!("read {file_path}: {e}")))?
        } else {
            src.to_owned()
        };
        let parsed: Value = serde_json::from_str(&raw_text)
            .map_err(|e| CliError::usage(format!("arguments must be valid JSON: {e}")))?;
        if pairs.is_empty() {
            return Ok(parsed);
        }
        match parsed {
            Value::Object(map) => obj = map,
            _ => {
                return Err(CliError::usage(
                    "--data must be a JSON object when combined with -a",
                ))
            }
        }
    }
    for pair in pairs {
        if let Some((key, val)) = pair.split_once(":=") {
            let parsed: Value = serde_json::from_str(val)
                .map_err(|e| CliError::usage(format!("-a {key}:=… must be valid JSON: {e}")))?;
            insert_nested(&mut obj, key.trim(), parsed);
        } else if let Some((key, val)) = pair.split_once('=') {
            insert_nested(&mut obj, key.trim(), json!(val));
        } else {
            return Err(CliError::usage(format!(
                "-a expects key=value or key:=json, got {pair:?}"
            )));
        }
    }
    Ok(Value::Object(obj))
}

fn insert_nested(root: &mut Map<String, Value>, dotted_key: &str, value: Value) {
    let parts: Vec<&str> = dotted_key.split('.').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return;
    }
    let mut current = root;
    for part in &parts[..parts.len() - 1] {
        let entry = current
            .entry((*part).to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(Map::new());
        }
        current = entry.as_object_mut().expect("object inserted");
    }
    current.insert(parts[parts.len() - 1].to_owned(), value);
}

fn read_stdin_line() -> Result<String, CliError> {
    let mut buf = String::new();
    io::stdin()
        .read_to_string(&mut buf)
        .map_err(|e| CliError::general(format!("failed to read stdin: {e}")))?;
    Ok(buf.trim_end_matches(&['\r', '\n'][..]).to_owned())
}
