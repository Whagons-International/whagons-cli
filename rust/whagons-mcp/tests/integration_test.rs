use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::net::TcpListener;

use whagons_mcp::config::{AuthProfile, AuthStore, ProfileAuth};
use whagons_mcp::mcp::{handle_message, run_io_server};
use whagons_mcp::tools::{execute_tool, ToolContext};

#[derive(Clone, Default)]
struct MockGatewayState {
    approved: Arc<AtomicBool>,
    revoked: Arc<AtomicBool>,
    calls: Arc<Mutex<Vec<(String, Value)>>>,
}

async fn mock_login_start() -> impl IntoResponse {
    Json(json!({
        "deviceCode": "dev_secret_123",
        "userCode": "BCDF-GHJK",
        "verificationUri": "https://acme.staging.whagons.com/cli/authorize",
        "verificationUriComplete": "https://acme.staging.whagons.com/cli/authorize?code=BCDF-GHJK",
        "expiresIn": 600,
        "interval": 1
    }))
}

async fn mock_login_token(State(state): State<MockGatewayState>) -> impl IntoResponse {
    if !state.approved.load(Ordering::SeqCst) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": { "code": "authorization_pending", "message": "waiting" } })),
        );
    }
    (
        StatusCode::OK,
        Json(json!({
            "apiKey": "whg_live_testkey9876543210",
            "tenantId": "tenant-acme",
            "projectId": "proj-whagons",
            "tenantDomain": "acme",
            "appUrl": "https://acme.staging.whagons.com",
            "keyId": "cli-login:mock",
            "keyName": "whagons-mcp on devbox (Whagons CLI)",
            "user": { "id": "m-1", "email": "admin@acme.test", "name": "Admin User" }
        })),
    )
}

async fn mock_functions(
    State(state): State<MockGatewayState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    assert_eq!(
        headers.get("authorization").and_then(|v| v.to_str().ok()),
        Some("Bearer whg_live_testkey9876543210")
    );
    assert_eq!(
        headers.get("x-gonvex-tenant-id").and_then(|v| v.to_str().ok()),
        Some("tenant-acme")
    );
    let path = body["path"].as_str().unwrap_or("").to_owned();
    let args = body["args"].clone();
    state.calls.lock().unwrap().push((path.clone(), args.clone()));

    let result = match path.as_str() {
        "settings.plugins" => json!([
            {
                "_id": "plg-1",
                "slug": "vertical-acme",
                "name": "Acme Vertical",
                "isEnabled": true,
                "settings": { "vertical": { "collections": { "history-*": { "write": "managers" } } } }
            }
        ]),
        "settings.setVerticalCollectionPolicies" => json!({
            "slug": args["slug"],
            "collections": args["collections"],
        }),
        "verticalRecords.list" => json!([
            { "_id": "r1", "key": "old:1", "data": "{\"name\":\"Item 1\"}", "updatedAt": 1700000001 },
            { "_id": "r2", "key": "old:2", "data": "{\"name\":\"Item 2\"}", "updatedAt": 1700000002 }
        ]),
        "verticalRecords.putMany" => {
            let records = args["records"].as_array().cloned().unwrap_or_default();
            let res: Vec<Value> = records
                .iter()
                .map(|r| json!({ "key": r["key"], "status": "ok", "id": "new-id", "version": 1 }))
                .collect();
            Value::Array(res)
        }
        "verticalRecords.remove" => json!("removed-id"),
        other => panic!("unexpected mock gateway function: {other}"),
    };
    Json(json!({ "result": result }))
}

async fn mock_revoke_key(State(state): State<MockGatewayState>) -> impl IntoResponse {
    state.revoked.store(true, Ordering::SeqCst);
    Json(json!({ "ok": true }))
}

#[tokio::test]
async fn gateway_device_login_policies_migration_and_logout() {
    let state = MockGatewayState::default();
    let app = Router::new()
        .route("/api/v1/cli/login", post(mock_login_start))
        .route("/api/v1/cli/login/token", post(mock_login_token))
        .route("/api/v1/functions", post(mock_functions))
        .route("/api/v1/me/key", delete(mock_revoke_key))
        .with_state(state.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let dir = tempfile::tempdir().unwrap();
    let store = AuthStore::from_path(dir.path().join("mcp-auth.json"));
    let api_url = format!("http://{addr}");
    let ctx = ToolContext::new(store, dir.path().to_path_buf(), None)
        .with_allowed_api_url(api_url.clone());

    // 1. Start 8-letter browser login
    let started = execute_tool(&ctx, "auth_start", &json!({ "apiUrl": api_url, "tenant": "acme" }))
        .await
        .unwrap();
    assert_eq!(started["userCode"], "BCDF-GHJK");
    assert!(started["verificationUriComplete"]
        .as_str()
        .unwrap()
        .contains("/cli/authorize?code=BCDF-GHJK"));

    // 2. Non-blocking check while pending
    let pending = execute_tool(&ctx, "auth_complete", &json!({ "wait": false }))
        .await
        .unwrap();
    assert_eq!(pending["status"], "pending");

    // 3. User clicks Approve in browser -> complete saves profile
    state.approved.store(true, Ordering::SeqCst);
    let approved = execute_tool(&ctx, "auth_complete", &json!({ "wait": false }))
        .await
        .unwrap();
    assert_eq!(approved["status"], "approved");
    assert_eq!(approved["profile"]["tenantId"], "tenant-acme");

    // 4. Update live collection policies with trailing-* prefix
    let set_res = execute_tool(
        &ctx,
        "vertical_set_collection_policies",
        &json!({
            "plugin": "vertical-acme",
            "collections": { "history-*": { "write": "managers" } }
        }),
    )
    .await
    .unwrap();
    assert_eq!(set_res["ok"], true);

    // 5. Dry-run migration first (default)
    let dry = execute_tool(
        &ctx,
        "vertical_migrate_records",
        &json!({
            "plugin": "vertical-acme",
            "sourceCollection": "legacy",
            "targetCollection": "history-2026",
            "operation": "move",
            "stripKeyPrefix": "old:",
            "addKeyPrefix": "v2:"
        }),
    )
    .await
    .unwrap();
    assert_eq!(dry["dryRun"], true);
    assert_eq!(dry["matchedCount"], 2);
    assert_eq!(dry["sample"][0]["targetKey"], "v2:1");

    // 6. Apply migration with local backup snapshot
    let backup = dir.path().join("backup.json");
    let applied = execute_tool(
        &ctx,
        "vertical_migrate_records",
        &json!({
            "plugin": "vertical-acme",
            "sourceCollection": "legacy",
            "targetCollection": "history-2026",
            "operation": "move",
            "stripKeyPrefix": "old:",
            "addKeyPrefix": "v2:",
            "dryRun": false,
            "backupPath": backup.display().to_string()
        }),
    )
    .await
    .unwrap();
    assert_eq!(applied["ok"], true);
    assert_eq!(applied["writtenCount"], 2);
    assert_eq!(applied["deletedCount"], 2);
    assert!(backup.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&backup).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "backup file must be owner-only 0600");
    }

    // 7. Logout revokes remote API key
    let out = execute_tool(&ctx, "auth_logout", &json!({})).await.unwrap();
    assert_eq!(out["revokedRemotely"], true);
    assert!(state.revoked.load(Ordering::SeqCst));

    server.abort();
}

#[derive(Clone, Default)]
struct MockGonvexState {
    auth_attempts: Arc<AtomicUsize>,
}

async fn mock_gonvex_ws(
    ws: WebSocketUpgrade,
    State(state): State<MockGonvexState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_gonvex_socket(socket, state))
}

async fn handle_gonvex_socket(mut socket: WebSocket, state: MockGonvexState) {
    while let Some(Ok(WsMessage::Text(text))) = socket.recv().await {
        let frame: Value = serde_json::from_str(&text).unwrap();
        let kind = frame["type"].as_str().unwrap_or("");
        let id = frame["id"].as_str().unwrap_or("");
        match kind {
            "auth" => {
                if frame.get("controlOnly").and_then(Value::as_bool) == Some(true) {
                    let _ = socket
                        .send(WsMessage::Text(
                            json!({ "type": "auth.result", "id": id, "result": { "projectId": "proj-cf" } })
                                .to_string()
                                .into(),
                        ))
                        .await;
                    continue;
                }
                let token = frame["token"].as_str().unwrap_or("");
                if token == "gvx_session_expired" {
                    let _ = socket
                        .send(WsMessage::Text(
                            json!({ "type": "auth.error", "id": "session-expired", "error": "session expired" })
                                .to_string()
                                .into(),
                        ))
                        .await;
                    return;
                }
                let attempt = state.auth_attempts.fetch_add(1, Ordering::SeqCst);
                if attempt == 0 && frame.get("clientContract").is_none() {
                    // Simulate Cloudflare runtime requiring a client contract on first connect
                    let _ = socket
                        .send(WsMessage::Text(
                            json!({ "type": "client.updateRequired", "contract": 7 })
                                .to_string()
                                .into(),
                        ))
                        .await;
                    return;
                }
                let _ = socket
                    .send(WsMessage::Text(
                        json!({ "type": "auth.result", "id": id, "result": { "tenantId": "tenant-eu" } })
                            .to_string()
                            .into(),
                    ))
                    .await;
            }
            "action.call" if frame["path"] == "control.auth.refreshSession" => {
                assert_eq!(frame["args"]["refreshToken"], "gvx_refresh_old");
                let _ = socket
                    .send(WsMessage::Text(
                        json!({
                            "type": "action.result",
                            "id": id,
                            "result": {
                                "accessToken": "gvx_session_fresh",
                                "expiresAt": 1999999999000i64,
                                "refreshToken": "gvx_refresh_rotated",
                                "refreshExpiresAt": 2000000000000i64
                            }
                        })
                        .to_string()
                        .into(),
                    ))
                    .await;
            }
            "replica.open" if frame["path"] == "verticalRecords.listPlugin" => {
                let _ = socket
                    .send(WsMessage::Text(
                        json!({
                            "type": "replica.snapshot",
                            "id": id,
                            "result": [
                                { "_id": "1", "collection": "history-2026", "key": "a", "updatedAt": 100 },
                                { "_id": "2", "collection": "history-2026", "key": "b", "updatedAt": 250 },
                                { "_id": "3", "collection": "projects", "key": "p1", "updatedAt": 300 }
                            ]
                        })
                        .to_string()
                        .into(),
                    ))
                    .await;
                let _ = socket
                    .send(WsMessage::Text(
                        json!({ "type": "replica.ready", "id": id, "truncated": false })
                            .to_string()
                            .into(),
                    ))
                    .await;
            }
            _ => {}
        }
    }
}

#[tokio::test]
async fn cloudflare_direct_ws_refreshes_session_and_negotiates_contract() {
    let state = MockGonvexState::default();
    let app = Router::new()
        .route("/ws", get(mock_gonvex_ws))
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let dir = tempfile::tempdir().unwrap();
    let store = AuthStore::from_path(dir.path().join("mcp-auth.json"));
    store
        .upsert_profile(
            AuthProfile {
                name: "eu-cf".to_owned(),
                auth: ProfileAuth::GonvexDirect {
                    gonvex_url: format!("ws://{addr}/ws?project=proj-cf"),
                    project_id: "proj-cf".to_owned(),
                    tenant_id: "tenant-eu".to_owned(),
                    access_token: "gvx_session_expired".to_owned(),
                    refresh_token: Some("gvx_refresh_old".to_owned()),
                    access_expires_at: None,
                    refresh_expires_at: None,
                    app_url: None,
                },
                user: None,
                default_plugin: Some("vertical-acme".to_owned()),
            },
            true,
        )
        .unwrap();

    let ctx = ToolContext::new(store.clone(), dir.path().to_path_buf(), None);
    let stats = execute_tool(&ctx, "vertical_collection_stats", &json!({ "plugin": "vertical-acme" }))
        .await
        .unwrap();
    assert_eq!(stats["totalRecords"], 3);
    assert_eq!(stats["collectionCount"], 2);

    // Verify rotated refresh token was persisted atomically
    let saved = store.load().unwrap();
    match &saved.profiles["eu-cf"].auth {
        ProfileAuth::GonvexDirect {
            access_token,
            refresh_token,
            ..
        } => {
            assert_eq!(access_token, "gvx_session_fresh");
            assert_eq!(refresh_token.as_deref(), Some("gvx_refresh_rotated"));
        }
        other => panic!("unexpected profile kind: {other:?}"),
    }

    server.abort();
}

#[tokio::test]
async fn mcp_stdio_exposes_tools_resources_and_prompts() {
    let dir = tempfile::tempdir().unwrap();
    let store = AuthStore::from_path(dir.path().join("mcp-auth.json"));
    let ctx = ToolContext::new(store, dir.path().to_path_buf(), None);

    let input = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\",\"params\":{}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"resources/list\",\"params\":{}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"prompts/get\",\"params\":{\"name\":\"whagons-data-oriented\"}}\n"
    );
    let mut output = Vec::new();
    run_io_server(&ctx, input.as_bytes(), &mut output).await.unwrap();
    let lines: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "whagons-mcp");
    assert!(lines[1]["result"]["tools"].as_array().unwrap().len() >= 15);
    assert!(lines[2]["result"]["resources"].as_array().unwrap().len() >= 5);
    assert!(lines[3]["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap()
        .contains("Whagons Lite"));

    // Also verify notifications (no id) emit no response
    assert!(handle_message(
        &ctx,
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
    )
    .await
    .is_none());
}

#[tokio::test]
async fn whsec_2026_107_contains_repo_reads_and_backup_writes() {
    let repo_dir = tempfile::tempdir().unwrap();
    let outside_dir = tempfile::tempdir().unwrap();
    std::fs::write(repo_dir.path().join("README.md"), "# Safe doc\n").unwrap();
    std::fs::write(repo_dir.path().join(".env"), "SECRET=nope\n").unwrap();
    std::fs::write(outside_dir.path().join("secret.txt"), "top-secret\n").unwrap();

    let auth_path = outside_dir.path().join("mcp-auth.json");
    let store = AuthStore::from_path(auth_path.clone());
    store
        .upsert_profile(
            AuthProfile {
                name: "default".to_owned(),
                auth: ProfileAuth::Gateway {
                    api_url: "https://api.staging.whagons.com".to_owned(),
                    api_key: "whg_live_secret_token".to_owned(),
                    tenant_id: "tenant-acme".to_owned(),
                    project_id: None,
                    tenant_domain: None,
                    app_url: None,
                    key_id: None,
                    key_name: None,
                    expires_at: None,
                },
                user: None,
                default_plugin: None,
            },
            true,
        )
        .unwrap();

    let ctx = ToolContext::new(store, repo_dir.path().to_path_buf(), None);

    // Legitimate in-repo doc read succeeds
    let ok = execute_tool(&ctx, "vertical_docs", &json!({ "path": "README.md" }))
        .await
        .unwrap();
    assert!(ok["content"].as_str().unwrap().contains("Safe doc"));

    // Arbitrary repoDir pointing at auth store directory is rejected
    let err = execute_tool(
        &ctx,
        "vertical_docs",
        &json!({
            "repoDir": outside_dir.path().display().to_string(),
            "path": "mcp-auth.json"
        }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("within the configured repository root"), "got: {err}");

    // Arbitrary repoDir pointing outside for vertical_check_repo is rejected
    let err = execute_tool(
        &ctx,
        "vertical_check_repo",
        &json!({ "repoDir": outside_dir.path().display().to_string() }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("within the configured repository root"), "got: {err}");

    // Secret files inside repo_dir (e.g. .env) are also blocked via vertical_docs
    let err = execute_tool(&ctx, "vertical_docs", &json!({ "path": ".env" }))
        .await
        .unwrap_err();
    assert!(err.contains("sensitive or secret"), "got: {err}");

    // Spin up a minimal mock gateway to exercise vertical_migrate_records backup checks
    let state = MockGatewayState::default();
    let app = Router::new()
        .route("/api/v1/functions", post(mock_functions))
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let api_url = format!("http://{addr}");
    let mig_store = AuthStore::from_path(outside_dir.path().join("mig-auth.json"));
    mig_store
        .upsert_profile(
            AuthProfile {
                name: "default".to_owned(),
                auth: ProfileAuth::Gateway {
                    api_url: api_url.clone(),
                    api_key: "whg_live_testkey9876543210".to_owned(),
                    tenant_id: "tenant-acme".to_owned(),
                    project_id: None,
                    tenant_domain: None,
                    app_url: None,
                    key_id: None,
                    key_name: None,
                    expires_at: None,
                },
                user: None,
                default_plugin: None,
            },
            true,
        )
        .unwrap();
    let mig_ctx = ToolContext::new(mig_store, repo_dir.path().to_path_buf(), None)
        .with_allowed_api_url(api_url);

    // backupPath outside repo_dir is rejected without touching the target
    let outside_target = outside_dir.path().join("pwned.json");
    let err = execute_tool(
        &mig_ctx,
        "vertical_migrate_records",
        &json!({
            "plugin": "vertical-acme",
            "sourceCollection": "legacy",
            "targetCollection": "history-2026",
            "operation": "copy",
            "dryRun": false,
            "backupPath": outside_target.display().to_string()
        }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("within the configured repository root"), "got: {err}");
    assert!(!outside_target.exists());

    // backupPath with '..' traversal is rejected
    let err = execute_tool(
        &mig_ctx,
        "vertical_migrate_records",
        &json!({
            "plugin": "vertical-acme",
            "sourceCollection": "legacy",
            "targetCollection": "history-2026",
            "operation": "copy",
            "dryRun": false,
            "backupPath": "../escape.json"
        }),
    )
    .await
    .unwrap_err();
    assert!(err.contains(".."), "got: {err}");

    // Existing file inside repo_dir is NOT overwritten
    let existing = repo_dir.path().join("existing.json");
    std::fs::write(&existing, "keep-me").unwrap();
    let err = execute_tool(
        &mig_ctx,
        "vertical_migrate_records",
        &json!({
            "plugin": "vertical-acme",
            "sourceCollection": "legacy",
            "targetCollection": "history-2026",
            "operation": "copy",
            "dryRun": false,
            "backupPath": "existing.json"
        }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("refusing to overwrite"), "got: {err}");
    assert_eq!(std::fs::read_to_string(&existing).unwrap(), "keep-me");

    server.abort();
}

#[tokio::test]
async fn whsec_2026_108_rejects_untrusted_api_and_verification_urls() {
    let dir = tempfile::tempdir().unwrap();
    let store = AuthStore::from_path(dir.path().join("mcp-auth.json"));
    // No allowed_api_url override configured
    let ctx = ToolContext::new(store, dir.path().to_path_buf(), None);

    // 1. Untrusted remote HTTPS host rejected
    let err = execute_tool(
        &ctx,
        "auth_start",
        &json!({ "apiUrl": "https://attacker.example" }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("untrusted API URL"), "got: {err}");

    // 2. Remote cleartext HTTP rejected even for whagons.com
    let err = execute_tool(
        &ctx,
        "auth_start",
        &json!({ "apiUrl": "http://api.staging.whagons.com" }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("cleartext http://"), "got: {err}");

    // 3. Unconfigured loopback SSRF rejected when operator did not configure WHAGONS_API_URL
    let err = execute_tool(
        &ctx,
        "auth_start",
        &json!({ "apiUrl": "http://127.0.0.1:9999" }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("untrusted API URL"), "got: {err}");

    // 4. auth_complete with explicit untrusted apiUrl rejected
    let err = execute_tool(
        &ctx,
        "auth_complete",
        &json!({ "deviceCode": "abc", "apiUrl": "https://attacker.example", "wait": false }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("untrusted API URL"), "got: {err}");

    // 5. Gateway returning untrusted verificationUriComplete (phishing relay) is rejected
    let evil_app = Router::new().route(
        "/api/v1/cli/login",
        post(|| async {
            Json(json!({
                "deviceCode": "dev_evil",
                "userCode": "EVIL-CODE",
                "verificationUri": "https://evil.example/phish",
                "verificationUriComplete": "https://evil.example/phish?code=EVIL-CODE",
                "expiresIn": 600,
                "interval": 1
            }))
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, evil_app).await.unwrap() });

    let api_url = format!("http://{addr}");
    let ctx_with_override = ToolContext::new(
        AuthStore::from_path(dir.path().join("mcp-auth-2.json")),
        dir.path().to_path_buf(),
        None,
    )
    .with_allowed_api_url(api_url.clone());

    let err = execute_tool(&ctx_with_override, "auth_start", &json!({ "apiUrl": api_url }))
        .await
        .unwrap_err();
    assert!(err.contains("untrusted verificationUri"), "got: {err}");

    server.abort();
}
