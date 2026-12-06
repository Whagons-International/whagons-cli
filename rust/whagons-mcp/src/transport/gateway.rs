//! HTTP client for `whagons-api-gateway` (`/api/v1`).
//!
//! Handles RFC-8628 browser device login (`/api/v1/cli/login` + `/token`),
//! generic function calls (`POST /api/v1/functions`), and self-key revocation
//! (`DELETE /api/v1/me/key`).

use std::time::Duration;

use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;
use url::{Host, Url};

use crate::config::{AuthProfile, AuthUser, ProfileAuth};

const USER_AGENT: &str = concat!("whagons-mcp/", env!("CARGO_PKG_VERSION"));
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

fn is_loopback_host(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

fn is_trusted_whagons_host(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(domain)) => {
            let lower = domain.to_ascii_lowercase();
            lower == "whagons.com" || lower.ends_with(".whagons.com")
        }
        _ => false,
    }
}

fn origin_tuple(url: &Url) -> Option<(String, String, Option<u16>)> {
    let host = url.host_str()?.to_ascii_lowercase();
    Some((
        url.scheme().to_ascii_lowercase(),
        host,
        url.port_or_known_default(),
    ))
}

fn parse_base_url(raw: &str) -> Result<Url, GatewayError> {
    let parsed = Url::parse(raw.trim())
        .map_err(|e| GatewayError::InvalidResponse(format!("invalid API URL '{raw}': {e}")))?;
    if !matches!(parsed.scheme(), "https" | "http") {
        return Err(GatewayError::InvalidResponse(format!(
            "API URL must use https:// (or http:// only for explicit loopback testing): {raw}"
        )));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(GatewayError::InvalidResponse(
            "API URL must not contain embedded credentials".to_owned(),
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(GatewayError::InvalidResponse(
            "API URL must not contain query parameters or fragments".to_owned(),
        ));
    }
    if parsed.host().is_none() {
        return Err(GatewayError::InvalidResponse(
            "API URL must include a host".to_owned(),
        ));
    }
    Ok(parsed)
}

/// Validates an API gateway URL supplied by an MCP tool call.
///
/// Only `https://whagons.com` / `https://*.whagons.com` are accepted by default.
/// An operator-configured `allowed_override` (from `WHAGONS_API_URL` or CLI `--api-url`)
/// may authorize one specific custom origin (including loopback `http://127.0.0.1:*` for
/// local development), while remote cleartext `http://` is always rejected.
pub fn validate_mcp_api_url(
    raw: &str,
    allowed_override: Option<&str>,
) -> Result<String, GatewayError> {
    let parsed = parse_base_url(raw)?;
    if parsed.scheme() == "http" && !is_loopback_host(&parsed) {
        return Err(GatewayError::InvalidResponse(
            "refusing cleartext http:// API URL for a non-loopback host; use https://".to_owned(),
        ));
    }
    let matches_override = allowed_override
        .and_then(|o| parse_base_url(o).ok())
        .and_then(|o| origin_tuple(&o))
        .is_some_and(|allowed| origin_tuple(&parsed).as_ref() == Some(&allowed));

    if !matches_override && !(parsed.scheme() == "https" && is_trusted_whagons_host(&parsed)) {
        return Err(GatewayError::InvalidResponse(format!(
            "untrusted API URL '{}': only https://*.whagons.com or the operator-configured WHAGONS_API_URL is allowed",
            parsed.as_str().trim_end_matches('/')
        )));
    }

    Ok(parsed.as_str().trim_end_matches('/').to_owned())
}

/// Validates browser verification URLs returned by the gateway during device login.
pub fn validate_verification_urls(
    verification_uri: &str,
    verification_uri_complete: &str,
    allowed_override: Option<&str>,
) -> Result<(), GatewayError> {
    let check_one = |label: &str, raw: &str| -> Result<Url, GatewayError> {
        let parsed = Url::parse(raw.trim()).map_err(|e| {
            GatewayError::InvalidResponse(format!("invalid {label} URL from gateway: {e}"))
        })?;
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(GatewayError::InvalidResponse(format!(
                "{label} must not contain embedded credentials"
            )));
        }
        let matches_override = allowed_override
            .and_then(|o| parse_base_url(o).ok())
            .and_then(|o| origin_tuple(&o))
            .is_some_and(|allowed| origin_tuple(&parsed).as_ref() == Some(&allowed));
        let trusted_whagons = parsed.scheme() == "https" && is_trusted_whagons_host(&parsed);
        if !trusted_whagons && !matches_override {
            return Err(GatewayError::InvalidResponse(format!(
                "gateway returned untrusted {label} origin: {}",
                parsed.as_str()
            )));
        }
        Ok(parsed)
    };

    let base = check_one("verificationUri", verification_uri)?;
    let complete = check_one("verificationUriComplete", verification_uri_complete)?;
    if origin_tuple(&base) != origin_tuple(&complete) || base.path() != complete.path() {
        return Err(GatewayError::InvalidResponse(
            "verificationUriComplete origin/path does not match verificationUri".to_owned(),
        ));
    }
    Ok(())
}

#[derive(Debug, Error)]
pub enum GatewayError {
    #[error("network error contacting {url}: {message}")]
    Network { url: String, message: String },
    #[error("gateway returned HTTP {status} ({code}): {message}")]
    Http {
        status: u16,
        code: String,
        message: String,
    },
    #[error("invalid response from gateway: {0}")]
    InvalidResponse(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceLoginStart {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Debug, Clone)]
pub enum DeviceLoginPoll {
    Pending,
    SlowDown,
    Denied,
    Expired,
    Approved(Box<AuthProfile>),
}

#[derive(Debug, Clone)]
pub struct GatewayClient {
    http: reqwest::Client,
    api_url: String,
    agent_name: String,
}

impl GatewayClient {
    pub fn new(api_url: impl Into<String>, agent_name: Option<String>) -> Result<Self, GatewayError> {
        let raw = api_url.into();
        let parsed = parse_base_url(&raw)?;
        if parsed.scheme() == "http" && !is_loopback_host(&parsed) {
            return Err(GatewayError::InvalidResponse(
                "refusing cleartext http:// API URL for a non-loopback host; use https://"
                    .to_owned(),
            ));
        }
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|e| GatewayError::InvalidResponse(e.to_string()))?;
        let cleaned = parsed.as_str().trim_end_matches('/').to_owned();
        let agent = agent_name
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| USER_AGENT.to_owned());
        Ok(Self {
            http,
            api_url: cleaned,
            agent_name: agent,
        })
    }

    pub fn api_url(&self) -> &str {
        &self.api_url
    }

    /// Starts an 8-letter browser device login via `POST /api/v1/cli/login`.
    pub async fn start_device_login(
        &self,
        tenant_hint: Option<&str>,
        hostname: Option<&str>,
    ) -> Result<DeviceLoginStart, GatewayError> {
        let url = format!("{}/api/v1/cli/login", self.api_url);
        let mut body = json!({
            "client": "whagons-mcp",
            "clientVersion": env!("CARGO_PKG_VERSION"),
            "agent": self.agent_name,
            "os": std::env::consts::OS,
        });
        if let Some(host) = hostname.filter(|h| !h.trim().is_empty()) {
            body["hostname"] = json!(host.trim());
        }
        if let Some(tenant) = tenant_hint.filter(|t| !t.trim().is_empty()) {
            body["tenant"] = json!(tenant.trim());
        }

        let resp = self
            .http
            .post(&url)
            .json(&body)
            .send()
            .await
            .map_err(|e| GatewayError::Network {
                url: url.clone(),
                message: e.to_string(),
            })?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(extract_http_error(status, &parsed, &text));
        }
        serde_json::from_value(parsed)
            .map_err(|e| GatewayError::InvalidResponse(format!("unexpected device login payload: {e}")))
    }

    /// Polls `POST /api/v1/cli/login/token` once for browser approval.
    pub async fn poll_device_login(
        &self,
        device_code: &str,
        profile_name: &str,
    ) -> Result<DeviceLoginPoll, GatewayError> {
        let url = format!("{}/api/v1/cli/login/token", self.api_url);
        let resp = self
            .http
            .post(&url)
            .json(&json!({ "deviceCode": device_code }))
            .send()
            .await
            .map_err(|e| GatewayError::Network {
                url: url.clone(),
                message: e.to_string(),
            })?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);

        if status == StatusCode::BAD_REQUEST {
            let code = error_code(&parsed);
            return match code.as_deref() {
                Some("authorization_pending") => Ok(DeviceLoginPoll::Pending),
                Some("slow_down") => Ok(DeviceLoginPoll::SlowDown),
                Some("access_denied") => Ok(DeviceLoginPoll::Denied),
                Some("expired_token") => Ok(DeviceLoginPoll::Expired),
                _ => Err(extract_http_error(status, &parsed, &text)),
            };
        }
        if !status.is_success() {
            return Err(extract_http_error(status, &parsed, &text));
        }

        let api_key = parsed
            .get("apiKey")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| GatewayError::InvalidResponse("missing apiKey in token response".to_owned()))?
            .to_owned();
        let tenant_id = parsed
            .get("tenantId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| GatewayError::InvalidResponse("missing tenantId in token response".to_owned()))?
            .to_owned();

        let user = parsed.get("user").and_then(Value::as_object).map(|u| AuthUser {
            id: u.get("id").and_then(Value::as_str).map(ToOwned::to_owned),
            email: u.get("email").and_then(Value::as_str).map(ToOwned::to_owned),
            name: u.get("name").and_then(Value::as_str).map(ToOwned::to_owned),
        });

        let profile = AuthProfile {
            name: profile_name.to_owned(),
            auth: ProfileAuth::Gateway {
                api_url: self.api_url.clone(),
                api_key,
                tenant_id,
                project_id: parsed.get("projectId").and_then(Value::as_str).map(ToOwned::to_owned),
                tenant_domain: parsed.get("tenantDomain").and_then(Value::as_str).map(ToOwned::to_owned),
                app_url: parsed.get("appUrl").and_then(Value::as_str).map(ToOwned::to_owned),
                key_id: parsed.get("keyId").and_then(Value::as_str).map(ToOwned::to_owned),
                key_name: parsed.get("keyName").and_then(Value::as_str).map(ToOwned::to_owned),
                expires_at: parsed.get("expiresAt").and_then(Value::as_i64),
            },
            user,
            default_plugin: None,
        };
        Ok(DeviceLoginPoll::Approved(Box::new(profile)))
    }

    /// Invokes any interactive Whagons function via `POST /api/v1/functions`.
    pub async fn invoke_function(
        &self,
        api_key: &str,
        tenant_id: &str,
        path: &str,
        args: &Value,
    ) -> Result<Value, GatewayError> {
        let url = format!("{}/api/v1/functions", self.api_url);
        let resp = self
            .http
            .post(&url)
            .header("Authorization", format!("Bearer {api_key}"))
            .header("X-Gonvex-Tenant-Id", tenant_id)
            .header("X-Whagons-Agent", &self.agent_name)
            .json(&json!({ "path": path, "args": args }))
            .send()
            .await
            .map_err(|e| GatewayError::Network {
                url: url.clone(),
                message: e.to_string(),
            })?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(extract_http_error(status, &parsed, &text));
        }
        // Gateway returns `{ "result": ... }` or the raw value depending on route version.
        if let Some(obj) = parsed.as_object() {
            if obj.len() == 1 && obj.contains_key("result") {
                return Ok(obj["result"].clone());
            }
            if let Some(data) = obj.get("data") {
                if obj.get("ok").and_then(Value::as_bool) == Some(true) {
                    return Ok(data.clone());
                }
            }
        }
        Ok(parsed)
    }

    /// Revokes the currently authenticated API key via `DELETE /api/v1/me/key`.
    pub async fn revoke_own_key(
        &self,
        api_key: &str,
        tenant_id: &str,
    ) -> Result<(), GatewayError> {
        let url = format!("{}/api/v1/me/key", self.api_url);
        let resp = self
            .http
            .delete(&url)
            .header("Authorization", format!("Bearer {api_key}"))
            .header("X-Gonvex-Tenant-Id", tenant_id)
            .header("X-Whagons-Agent", &self.agent_name)
            .send()
            .await
            .map_err(|e| GatewayError::Network {
                url: url.clone(),
                message: e.to_string(),
            })?;
        let status = resp.status();
        if status.is_success() || status == StatusCode::UNAUTHORIZED {
            return Ok(());
        }
        let text = resp.text().await.unwrap_or_default();
        let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        Err(extract_http_error(status, &parsed, &text))
    }
}

fn error_code(body: &Value) -> Option<String> {
    body.get("error")
        .and_then(|e| e.get("code"))
        .and_then(Value::as_str)
        .or_else(|| body.get("code").and_then(Value::as_str))
        .map(ToOwned::to_owned)
}

fn extract_http_error(status: StatusCode, body: &Value, raw: &str) -> GatewayError {
    let code = error_code(body).unwrap_or_else(|| format!("http_{}", status.as_u16()));
    let message = body
        .get("error")
        .and_then(|e| e.get("message").and_then(Value::as_str).or_else(|| e.as_str()))
        .or_else(|| body.get("message").and_then(Value::as_str))
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            if raw.trim().is_empty() {
                status.canonical_reason().unwrap_or("request failed").to_owned()
            } else {
                raw.trim().chars().take(240).collect()
            }
        });
    GatewayError::Http {
        status: status.as_u16(),
        code,
        message,
    }
}
