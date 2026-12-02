//! Direct Gonvex v2 WebSocket client for Cloudflare Workers stacks (without
//! `whagons-api-gateway`) and local Gonvex development stacks.
//!
//! Speaks the published Gonvex v2 wire protocol (`auth`, `replica.open`,
//! `reducer.call`, `action.call`, `query.subscribe`, `client.updateRequired`,
//! `control.auth.passwordLogin`, and `control.auth.refreshSession`).

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use thiserror::Error;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

use crate::config::{normalize_gonvex_ws_url, AuthUser};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Error)]
pub enum GonvexWsError {
    #[error("could not connect to Gonvex WebSocket {url}: {message}")]
    Connect { url: String, message: String },
    #[error("Gonvex authentication rejected: {0}")]
    AuthRejected(String),
    #[error("Gonvex session expired")]
    SessionExpired,
    #[error("Gonvex function error ({path}): {message}")]
    Application { path: String, message: String },
    #[error("Gonvex WebSocket call timed out")]
    Timeout,
    #[error("Gonvex WebSocket closed unexpectedly: {0}")]
    Closed(String),
}

impl GonvexWsError {
    pub fn is_session_expired(&self) -> bool {
        match self {
            Self::SessionExpired => true,
            Self::AuthRejected(msg) => {
                let lower = msg.to_ascii_lowercase();
                lower.contains("expired") || lower.contains("invalid") || lower.contains("session")
            }
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallKind {
    Replica,
    Reducer,
    Action,
    Query,
}

#[derive(Debug, Clone)]
pub struct DirectSessionGrant {
    pub access_token: String,
    pub access_expires_at: Option<i64>,
    pub refresh_token: Option<String>,
    pub refresh_expires_at: Option<i64>,
    pub user: Option<AuthUser>,
    pub active_tenant_id: Option<String>,
    pub tenants: Vec<Value>,
}

/// Logs in with email + password against a direct Gonvex runtime (Cloudflare
/// or local) via `control.auth.passwordLogin` and returns a dedicated,
/// 30-day refreshable session family.
pub async fn password_login(
    gonvex_url: &str,
    project_id: &str,
    email: &str,
    password: &str,
    tenant_hint: Option<&str>,
) -> Result<DirectSessionGrant, GonvexWsError> {
    let ws_url = normalize_gonvex_ws_url(gonvex_url, project_id);
    let mut args = json!({
        "email": email.trim(),
        "password": password,
    });
    if let Some(tenant) = tenant_hint.filter(|t| !t.trim().is_empty()) {
        args["tenant"] = json!(tenant.trim());
    }
    let result = call_control_action(&ws_url, project_id, "control.auth.passwordLogin", &args).await?;
    parse_session_grant(&result)
}

/// Rotates a refresh token via `control.auth.refreshSession`.
pub async fn refresh_session(
    gonvex_url: &str,
    project_id: &str,
    refresh_token: &str,
) -> Result<DirectSessionGrant, GonvexWsError> {
    let ws_url = normalize_gonvex_ws_url(gonvex_url, project_id);
    let args = json!({ "refreshToken": refresh_token.trim() });
    let result = call_control_action(&ws_url, project_id, "control.auth.refreshSession", &args).await?;
    parse_session_grant(&result)
}

/// Invokes a single tenant function over a direct Gonvex v2 WebSocket,
/// automatically retrying once if the runtime advertises a required `clientContract`.
pub async fn call_tenant_function(
    gonvex_url: &str,
    project_id: &str,
    tenant_id: &str,
    access_token: &str,
    kind: CallKind,
    path: &str,
    args: &Value,
) -> Result<Value, GonvexWsError> {
    let ws_url = normalize_gonvex_ws_url(gonvex_url, project_id);
    match call_tenant_once(
        &ws_url,
        project_id,
        tenant_id,
        access_token,
        None,
        kind,
        path,
        args,
    )
    .await
    {
        Ok(value) => Ok(value),
        Err(CallAttemptError::UpdateRequired(contract)) => call_tenant_once(
            &ws_url,
            project_id,
            tenant_id,
            access_token,
            Some(contract),
            kind,
            path,
            args,
        )
        .await
        .map_err(CallAttemptError::into_ws_error),
        Err(other) => Err(other.into_ws_error()),
    }
}

enum CallAttemptError {
    UpdateRequired(u64),
    Fatal(GonvexWsError),
}

impl CallAttemptError {
    fn into_ws_error(self) -> GonvexWsError {
        match self {
            Self::UpdateRequired(c) => {
                GonvexWsError::AuthRejected(format!("runtime requires client contract {c}"))
            }
            Self::Fatal(err) => err,
        }
    }
}

async fn call_control_action(
    ws_url: &str,
    project_id: &str,
    path: &str,
    args: &Value,
) -> Result<Value, GonvexWsError> {
    let (socket, _) = timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async(ws_url))
        .await
        .map_err(|_| GonvexWsError::Timeout)?
        .map_err(|e| GonvexWsError::Connect {
            url: ws_url.to_owned(),
            message: e.to_string(),
        })?;
    let (mut sink, mut stream) = socket.split();

    let auth_id = format!("auth-{}", uuid::Uuid::new_v4().simple());
    let auth_frame = json!({
        "type": "auth",
        "id": auth_id,
        "project": project_id,
        "controlOnly": true,
    });
    sink.send(Message::Text(auth_frame.to_string().into()))
        .await
        .map_err(|e| GonvexWsError::Closed(e.to_string()))?;

    wait_for_auth(&mut stream, &auth_id)
        .await
        .map_err(CallAttemptError::into_ws_error)?;

    let call_id = format!("act-{}", uuid::Uuid::new_v4().simple());
    let call_frame = json!({
        "type": "action.call",
        "id": call_id,
        "path": path,
        "args": args,
        "scope": "control",
    });
    sink.send(Message::Text(call_frame.to_string().into()))
        .await
        .map_err(|e| GonvexWsError::Closed(e.to_string()))?;

    let result = wait_for_call(&mut stream, &mut sink, CallKind::Action, &call_id, path).await;
    let _ = sink.close().await;
    result
}

#[allow(clippy::too_many_arguments)]
async fn call_tenant_once(
    ws_url: &str,
    project_id: &str,
    tenant_id: &str,
    access_token: &str,
    client_contract: Option<u64>,
    kind: CallKind,
    path: &str,
    args: &Value,
) -> Result<Value, CallAttemptError> {
    let (socket, _) = timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async(ws_url))
        .await
        .map_err(|_| CallAttemptError::Fatal(GonvexWsError::Timeout))?
        .map_err(|e| {
            CallAttemptError::Fatal(GonvexWsError::Connect {
                url: ws_url.to_owned(),
                message: e.to_string(),
            })
        })?;
    let (mut sink, mut stream) = socket.split();

    let auth_id = format!("auth-{}", uuid::Uuid::new_v4().simple());
    let mut auth_frame = json!({
        "type": "auth",
        "id": auth_id,
        "token": access_token,
        "project": project_id,
        "tenant": tenant_id,
    });
    if let Some(contract) = client_contract {
        auth_frame["clientContract"] = json!(contract);
    }
    sink.send(Message::Text(auth_frame.to_string().into()))
        .await
        .map_err(|e| CallAttemptError::Fatal(GonvexWsError::Closed(e.to_string())))?;

    wait_for_auth(&mut stream, &auth_id).await?;

    let call_id = format!("call-{}", uuid::Uuid::new_v4().simple());
    let frame = match kind {
        CallKind::Replica => json!({
            "type": "replica.open",
            "id": call_id,
            "path": path,
            "args": args,
        }),
        CallKind::Reducer => {
            let mut f = json!({
                "type": "reducer.call",
                "id": call_id,
                "path": path,
                "args": args,
                "scope": "tenant",
                "idempotencyKey": uuid::Uuid::new_v4().to_string(),
            });
            if let Some(contract) = client_contract {
                f["clientContract"] = json!(contract);
            }
            f
        }
        CallKind::Action => json!({
            "type": "action.call",
            "id": call_id,
            "path": path,
            "args": args,
            "scope": "tenant",
        }),
        CallKind::Query => json!({
            "type": "query.subscribe",
            "id": call_id,
            "path": path,
            "args": args,
            "scope": "tenant",
        }),
    };

    sink.send(Message::Text(frame.to_string().into()))
        .await
        .map_err(|e| CallAttemptError::Fatal(GonvexWsError::Closed(e.to_string())))?;

    let result = wait_for_call(&mut stream, &mut sink, kind, &call_id, path)
        .await
        .map_err(CallAttemptError::Fatal);
    let _ = sink.close().await;
    result
}

async fn wait_for_auth<S>(stream: &mut S, auth_id: &str) -> Result<Value, CallAttemptError>
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    timeout(CONNECT_TIMEOUT, async {
        while let Some(item) = stream.next().await {
            let text = match item {
                Ok(Message::Text(t)) => t,
                Ok(Message::Close(_)) => break,
                Ok(_) => continue,
                Err(e) => return Err(CallAttemptError::Fatal(GonvexWsError::Closed(e.to_string()))),
            };
            let Ok(value) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let Some(kind) = value.get("type").and_then(Value::as_str) else {
                continue;
            };
            match kind {
                "auth.result" if value.get("id").and_then(Value::as_str) == Some(auth_id) => {
                    return Ok(value.get("result").cloned().unwrap_or(Value::Null));
                }
                "auth.error" => {
                    let msg = value
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("authentication failed")
                        .to_owned();
                    let id = value.get("id").and_then(Value::as_str).unwrap_or("");
                    if id == "session-expired" {
                        return Err(CallAttemptError::Fatal(GonvexWsError::SessionExpired));
                    }
                    return Err(CallAttemptError::Fatal(GonvexWsError::AuthRejected(msg)));
                }
                "client.updateRequired" => {
                    let contract = value.get("contract").and_then(Value::as_u64).unwrap_or(1);
                    return Err(CallAttemptError::UpdateRequired(contract));
                }
                _ => {}
            }
        }
        Err(CallAttemptError::Fatal(GonvexWsError::Closed(
            "socket closed before auth.result".to_owned(),
        )))
    })
    .await
    .map_err(|_| CallAttemptError::Fatal(GonvexWsError::Timeout))?
}

async fn wait_for_call<S, W>(
    stream: &mut S,
    sink: &mut W,
    kind: CallKind,
    call_id: &str,
    path: &str,
) -> Result<Value, GonvexWsError>
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
    W: SinkExt<Message> + Unpin,
{
    timeout(CALL_TIMEOUT, async {
        let mut replica_rows: Vec<Value> = Vec::new();
        while let Some(item) = stream.next().await {
            let text = match item {
                Ok(Message::Text(t)) => t,
                Ok(Message::Close(_)) => break,
                Ok(_) => continue,
                Err(e) => return Err(GonvexWsError::Closed(e.to_string())),
            };
            let Ok(value) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            for msg in flatten_frames(value) {
                let Some(frame_type) = msg.get("type").and_then(Value::as_str) else {
                    continue;
                };
                if frame_type == "auth.error" {
                    let id = msg.get("id").and_then(Value::as_str).unwrap_or("");
                    if id == "session-expired" {
                        return Err(GonvexWsError::SessionExpired);
                    }
                    let err = msg
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("auth error")
                        .to_owned();
                    return Err(GonvexWsError::AuthRejected(err));
                }
                if msg.get("id").and_then(Value::as_str) != Some(call_id) {
                    continue;
                }
                match frame_type {
                    "reducer.result" | "action.result" => {
                        return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
                    }
                    "query.result" => {
                        let _ = sink
                            .send(Message::Text(
                                json!({ "type": "query.unsubscribe", "id": call_id })
                                    .to_string()
                                    .into(),
                            ))
                            .await;
                        return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
                    }
                    "replica.snapshot" => {
                        if let Some(arr) = msg.get("result").and_then(Value::as_array) {
                            replica_rows.extend(arr.iter().cloned());
                        }
                    }
                    "replica.delta" => {
                        if let Some(arr) = msg.get("upserts").and_then(Value::as_array) {
                            replica_rows.extend(arr.iter().cloned());
                        }
                    }
                    "replica.ready" if kind == CallKind::Replica => {
                        let _ = sink
                            .send(Message::Text(
                                json!({ "type": "replica.close", "id": call_id })
                                    .to_string()
                                    .into(),
                            ))
                            .await;
                        return Ok(Value::Array(replica_rows));
                    }
                    "reducer.error" | "action.error" | "query.error" | "replica.error" => {
                        let message = msg
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("function failed")
                            .to_owned();
                        return Err(GonvexWsError::Application {
                            path: path.to_owned(),
                            message,
                        });
                    }
                    _ => {}
                }
            }
        }
        Err(GonvexWsError::Closed(format!(
            "socket closed waiting for {path}"
        )))
    })
    .await
    .map_err(|_| GonvexWsError::Timeout)?
}

fn flatten_frames(frame: Value) -> Vec<Value> {
    if frame.get("type").and_then(Value::as_str) == Some("query.batch") {
        if let Some(arr) = frame.get("messages").and_then(Value::as_array) {
            return arr.clone();
        }
    }
    vec![frame]
}

fn parse_session_grant(result: &Value) -> Result<DirectSessionGrant, GonvexWsError> {
    let access_token = result
        .get("accessToken")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            GonvexWsError::AuthRejected("missing accessToken in Gonvex session response".to_owned())
        })?
        .to_owned();
    let user = result.get("account").and_then(Value::as_object).map(|a| AuthUser {
        id: a.get("id").and_then(Value::as_str).map(ToOwned::to_owned),
        email: a.get("email").and_then(Value::as_str).map(ToOwned::to_owned),
        name: a.get("name").and_then(Value::as_str).map(ToOwned::to_owned),
    });
    Ok(DirectSessionGrant {
        access_token,
        access_expires_at: result.get("expiresAt").and_then(Value::as_i64),
        refresh_token: result
            .get("refreshToken")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        refresh_expires_at: result.get("refreshExpiresAt").and_then(Value::as_i64),
        user,
        active_tenant_id: result
            .get("activeTenantId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        tenants: result
            .get("tenants")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
    })
}
