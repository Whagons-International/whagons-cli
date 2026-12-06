//! Unified transport over both Whagons API Gateway (`/api/v1`) and direct
//! Gonvex v2 WebSocket stacks (e.g. isolated Cloudflare Workers deployments).

pub mod gateway;
pub mod gonvex_ws;

use serde_json::Value;
use thiserror::Error;

use crate::config::{AuthProfile, AuthStore, ProfileAuth};
use gateway::{GatewayClient, GatewayError};
use gonvex_ws::{CallKind, GonvexWsError};

#[derive(Debug, Error)]
pub enum TransportError {
    #[error("not authenticated. Run `auth_start` (browser 8-letter code) or `whagons-mcp auth login` first.")]
    NotAuthenticated,
    #[error(transparent)]
    Gateway(#[from] GatewayError),
    #[error(transparent)]
    GonvexWs(#[from] GonvexWsError),
    #[error("failed to persist refreshed session token: {0}")]
    Persist(String),
}

impl TransportError {
    /// True when the remote stack's deployed Gonvex module does not yet include
    /// the requested function (for example an isolated Cloudflare stack awaiting
    /// a backend module release).
    pub fn is_unknown_function(&self) -> bool {
        match self {
            Self::GonvexWs(GonvexWsError::Application { message, .. }) => {
                let lower = message.to_ascii_lowercase();
                lower.contains("unknown function")
                    || lower.contains("does not implement")
                    || lower.contains("not available")
            }
            Self::Gateway(GatewayError::Http { code, message, .. }) => {
                let lower = format!("{code} {message}").to_ascii_lowercase();
                lower.contains("unknown function")
                    || lower.contains("not available")
                    || lower.contains("function_not_found")
            }
            _ => false,
        }
    }
}

/// Calls a Whagons function using the active profile (Gateway HTTP or Direct
/// Gonvex WebSocket), transparently refreshing expired Cloudflare/direct
/// sessions when a `refreshToken` is present.
pub async fn invoke_with_profile(
    store: &AuthStore,
    profile: &AuthProfile,
    kind: CallKind,
    path: &str,
    args: &Value,
) -> Result<Value, TransportError> {
    match &profile.auth {
        ProfileAuth::Gateway {
            api_url,
            api_key,
            tenant_id,
            ..
        } => {
            let client = GatewayClient::new(api_url.clone(), None)?;
            Ok(client.invoke_function(api_key, tenant_id, path, args).await?)
        }
        ProfileAuth::GonvexDirect {
            gonvex_url,
            project_id,
            tenant_id,
            access_token,
            refresh_token,
            ..
        } => {
            match gonvex_ws::call_tenant_function(
                gonvex_url,
                project_id,
                tenant_id,
                access_token,
                kind,
                path,
                args,
            )
            .await
            {
                Ok(val) => Ok(val),
                Err(err) if err.is_session_expired() => {
                    let Some(rt) = refresh_token.as_deref().filter(|s| !s.is_empty()) else {
                        return Err(TransportError::GonvexWs(err));
                    };
                    let refreshed =
                        gonvex_ws::refresh_session(gonvex_url, project_id, rt).await?;
                    // Persist rotated refresh token immediately so subsequent
                    // calls never trigger refresh-token reuse revocation.
                    if profile.name != "env" {
                        let mut updated = profile.clone();
                        if let ProfileAuth::GonvexDirect {
                            access_token: ref mut at,
                            refresh_token: ref mut rtok,
                            access_expires_at: ref mut aexp,
                            refresh_expires_at: ref mut rexp,
                            ..
                        } = updated.auth
                        {
                            *at = refreshed.access_token.clone();
                            *rtok = refreshed.refresh_token.clone();
                            *aexp = refreshed.access_expires_at;
                            *rexp = refreshed.refresh_expires_at;
                        }
                        store
                            .upsert_profile(updated, false)
                            .map_err(|e| TransportError::Persist(e.to_string()))?;
                    }
                    Ok(gonvex_ws::call_tenant_function(
                        gonvex_url,
                        project_id,
                        tenant_id,
                        &refreshed.access_token,
                        kind,
                        path,
                        args,
                    )
                    .await?)
                }
                Err(err) => Err(TransportError::GonvexWs(err)),
            }
        }
    }
}

/// Infers the Gonvex execution kind for common Whagons functions when using
/// direct WebSocket mode via `whagons_call`.
pub fn infer_call_kind(path: &str, explicit: Option<&str>) -> CallKind {
    match explicit.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("replica") | Some("replicacollection") => return CallKind::Replica,
        Some("reducer") => return CallKind::Reducer,
        Some("action") => return CallKind::Action,
        Some("query") => return CallKind::Query,
        _ => {}
    }
    let lower = path.trim().to_ascii_lowercase();
    if lower == "settings.plugins"
        || lower.ends_with(".list")
        || lower.ends_with(".listplugin")
        || lower.ends_with(".listall")
    {
        CallKind::Replica
    } else if lower.contains("action") || lower.ends_with(".create") && lower.starts_with("apikeys.") {
        CallKind::Action
    } else {
        CallKind::Reducer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_missing_remote_function_counts_as_unknown() {
        let missing = TransportError::GonvexWs(GonvexWsError::Application {
            path: "settings.setVerticalCollectionPolicies".into(),
            message: "Unknown function settings.setVerticalCollectionPolicies".into(),
        });
        assert!(missing.is_unknown_function());
        // A host that cannot be resolved or a closed socket is a connection problem, not an old backend.
        let dns = TransportError::GonvexWs(GonvexWsError::Connect { url: "wss://x".into(), message: "host not found".into() });
        assert!(!dns.is_unknown_function());
        let http = TransportError::Gateway(GatewayError::Http { status: 404, code: "not_found".into(), message: "tenant not found".into() });
        assert!(!http.is_unknown_function());
    }
}
