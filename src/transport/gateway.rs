//! HTTP client for `whagons-api-gateway` (`/api/v1`).
//!
//! Handles RFC-8628 browser device login (`/api/v1/cli/login` + `/token`),
//! `/api/v1/meta`, `/api/v1/me/tenants`, `/api/v1/functions` discovery & calls,
//! full REST CRUD with cursor pagination, and self-key revocation
//! (`DELETE /api/v1/me/key`).

use std::time::Duration;

use reqwest::header::HeaderMap;
use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;
use url::{Host, Url};

use crate::config::{AuthProfile, AuthUser, ProfileAuth};

const USER_AGENT: &str = concat!("whagons/", env!("CARGO_PKG_VERSION"));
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
pub struct RawResponse {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: String,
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

    pub fn agent_name(&self) -> &str {
        &self.agent_name
    }

    /// `GET /api/v1/meta`: public server version & feature info. Returns `None`
    /// on legacy servers that return 404/405.
    pub async fn meta(&self) -> Result<Option<Value>, GatewayError> {
        match self
            .raw_request(Method::GET, "/api/v1/meta", &[], None, None, None, &[])
            .await
        {
            Ok(resp) => Ok(serde_json::from_str(&resp.body).ok()),
            Err(GatewayError::Http {
                status: 404 | 405, ..
            }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// `GET /api/v1/me/tenants`: returns the authenticated user & tenant.
    pub async fn identity(
        &self,
        api_key: &str,
        tenant_id: &str,
    ) -> Result<Value, GatewayError> {
        let val = self
            .get_json(api_key, tenant_id, "/api/v1/me/tenants", &[])
            .await?;
        if let Some(arr) = val.as_array() {
            if let Some(first) = arr.first() {
                return Ok(first.clone());
            }
            return Err(GatewayError::Http {
                status: 401,
                code: "no_identity".to_owned(),
                message: "the server returned no identity for this key".to_owned(),
            });
        }
        Ok(val)
    }

    /// `GET /api/v1/functions`: lists & locally filters callable functions.
    pub async fn list_functions(
        &self,
        api_key: &str,
        tenant_id: &str,
        search: Option<&str>,
        kind: Option<&str>,
        include_schema: bool,
    ) -> Result<Vec<Value>, GatewayError> {
        let mut query: Vec<(String, String)> = Vec::new();
        if let Some(s) = search.map(str::trim).filter(|s| !s.is_empty()) {
            query.push(("q".to_owned(), s.to_owned()));
        }
        let norm_kind = kind.map(normalize_fn_kind).filter(|k| !k.is_empty());
        if let Some(ref k) = norm_kind {
            query.push(("kind".to_owned(), k.clone()));
        }
        if include_schema {
            query.push(("include".to_owned(), "schema".to_owned()));
        }
        let raw = self
            .get_json(api_key, tenant_id, "/api/v1/functions", &query)
            .await?;
        let mut items: Vec<Value> = if let Some(arr) = raw.as_array() {
            arr.clone()
        } else if let Some(arr) = raw.get("functions").and_then(Value::as_array) {
            arr.clone()
        } else {
            return Err(GatewayError::InvalidResponse(
                "unexpected /api/v1/functions response".to_owned(),
            ));
        };

        let search_terms: Vec<String> = search
            .unwrap_or("")
            .split_whitespace()
            .map(|w| w.to_lowercase())
            .collect();

        items.retain_mut(|item| {
            if let Some(obj) = item.as_object_mut() {
                if let Some(k) = obj.get("kind").and_then(Value::as_str) {
                    obj.insert("kind".to_owned(), json!(normalize_fn_kind(k)));
                }
            }
            if let Some(ref want_kind) = norm_kind {
                let got = item
                    .get("kind")
                    .and_then(Value::as_str)
                    .map(normalize_fn_kind)
                    .unwrap_or_default();
                if &got != want_kind {
                    return false;
                }
            }
            if !search_terms.is_empty() {
                let path = item.get("path").and_then(Value::as_str).unwrap_or("");
                let desc = item.get("description").and_then(Value::as_str).unwrap_or("");
                let module = item.get("module").and_then(Value::as_str).unwrap_or("");
                let tags = item
                    .get("tags")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default();
                let hay = format!("{path} {desc} {module} {tags}").to_lowercase();
                if !search_terms.iter().all(|t| hay.contains(t.as_str())) {
                    return false;
                }
            }
            true
        });

        items.sort_by(|a, b| {
            let pa = a.get("path").and_then(Value::as_str).unwrap_or("");
            let pb = b.get("path").and_then(Value::as_str).unwrap_or("");
            pa.cmp(pb)
        });
        Ok(items)
    }

    /// `GET /api/v1/functions/{path}` with catalog fallback.
    pub async fn get_function(
        &self,
        api_key: &str,
        tenant_id: &str,
        path: &str,
    ) -> Result<Value, GatewayError> {
        let trimmed = path.trim();
        let encoded: String = url::form_urlencoded::byte_serialize(trimmed.as_bytes()).collect();
        let endpoint = format!("/api/v1/functions/{encoded}");
        match self.get_json(api_key, tenant_id, &endpoint, &[]).await {
            Ok(mut val) => {
                if let Some(obj) = val.as_object_mut() {
                    if let Some(k) = obj.get("kind").and_then(Value::as_str) {
                        obj.insert("kind".to_owned(), json!(normalize_fn_kind(k)));
                    }
                }
                Ok(val)
            }
            Err(GatewayError::Http {
                status: 404 | 405, ..
            }) => {
                let all = self
                    .list_functions(api_key, tenant_id, None, None, true)
                    .await?;
                all.into_iter()
                    .find(|f| f.get("path").and_then(Value::as_str) == Some(trimmed))
                    .ok_or_else(|| GatewayError::Http {
                        status: 404,
                        code: "not_found".to_owned(),
                        message: format!("function '{trimmed}' is not available to this key"),
                    })
            }
            Err(e) => Err(e),
        }
    }

    /// Starts an 8-letter browser device login via `POST /api/v1/cli/login`.
    pub async fn start_device_login(
        &self,
        tenant_hint: Option<&str>,
        hostname: Option<&str>,
    ) -> Result<DeviceLoginStart, GatewayError> {
        let url = format!("{}/api/v1/cli/login", self.api_url);
        let mut body = json!({
            "client": "whagons",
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
        let parsed = self
            .send_json(
                api_key,
                tenant_id,
                Method::POST,
                "/api/v1/functions",
                &[],
                Some(&json!({ "path": path, "args": args })),
            )
            .await?;
        if let Some(obj) = parsed.as_object() {
            if obj.len() == 1 && obj.contains_key("value") {
                return Ok(obj["value"].clone());
            }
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

    /// Generic authenticated GET returning parsed JSON.
    pub async fn get_json(
        &self,
        api_key: &str,
        tenant_id: &str,
        path: &str,
        query: &[(String, String)],
    ) -> Result<Value, GatewayError> {
        let resp = self
            .raw_request(
                Method::GET,
                path,
                query,
                None,
                Some(api_key),
                Some(tenant_id),
                &[],
            )
            .await?;
        if resp.body.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&resp.body)
            .map_err(|e| GatewayError::InvalidResponse(format!("invalid JSON from {path}: {e}")))
    }

    /// Generic authenticated write (POST/PATCH/PUT/DELETE) returning parsed JSON.
    pub async fn send_json(
        &self,
        api_key: &str,
        tenant_id: &str,
        method: Method,
        path: &str,
        query: &[(String, String)],
        body: Option<&Value>,
    ) -> Result<Value, GatewayError> {
        let resp = self
            .raw_request(
                method,
                path,
                query,
                body,
                Some(api_key),
                Some(tenant_id),
                &[],
            )
            .await?;
        if resp.body.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&resp.body)
            .map_err(|e| GatewayError::InvalidResponse(format!("invalid JSON from {path}: {e}")))
    }

    /// Paginates a GET collection endpoint using `X-Next-Cursor` (max 200 pages).
    pub async fn paginate(
        &self,
        api_key: &str,
        tenant_id: &str,
        path: &str,
        base_query: &[(String, String)],
    ) -> Result<Vec<Value>, GatewayError> {
        let mut items: Vec<Value> = Vec::new();
        let mut cursor: Option<String> = None;

        for _ in 0..200 {
            let mut query: Vec<(String, String)> = base_query
                .iter()
                .filter(|(k, _)| k != "cursor")
                .cloned()
                .collect();
            if let Some(ref c) = cursor {
                query.push(("cursor".to_owned(), c.clone()));
            }
            let resp = self
                .raw_request(
                    Method::GET,
                    path,
                    &query,
                    None,
                    Some(api_key),
                    Some(tenant_id),
                    &[],
                )
                .await?;
            let parsed: Value = serde_json::from_str(&resp.body).map_err(|e| {
                GatewayError::InvalidResponse(format!("invalid JSON from {path}: {e}"))
            })?;
            match parsed {
                Value::Array(batch) => items.extend(batch),
                other => {
                    items.push(other);
                    return Ok(items);
                }
            }
            let next = resp
                .headers
                .get("x-next-cursor")
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            match next {
                Some(c) => cursor = Some(c),
                None => break,
            }
        }
        Ok(items)
    }

    /// Low-level HTTP request helper shared by all REST routes and `whagons api`.
    #[allow(clippy::too_many_arguments)]
    pub async fn raw_request(
        &self,
        method: Method,
        path: &str,
        query: &[(String, String)],
        body: Option<&Value>,
        api_key: Option<&str>,
        tenant_id: Option<&str>,
        extra_headers: &[(String, String)],
    ) -> Result<RawResponse, GatewayError> {
        let normalized_path = if path.starts_with('/') {
            path.to_owned()
        } else {
            format!("/{path}")
        };
        let mut url = Url::parse(&format!("{}{}", self.api_url, normalized_path))
            .map_err(|e| GatewayError::InvalidResponse(format!("invalid URL path '{path}': {e}")))?;
        if !query.is_empty() {
            let mut pairs = url.query_pairs_mut();
            for (k, v) in query {
                pairs.append_pair(k, v);
            }
        }
        let url_str = url.to_string();
        let mut req = self
            .http
            .request(method.clone(), url)
            .header("X-Whagons-Agent", &self.agent_name)
            .header("X-Whagons-Client", USER_AGENT);
        if let Some(key) = api_key.filter(|s| !s.is_empty()) {
            req = req.header("Authorization", format!("Bearer {key}"));
        }
        if let Some(tenant) = tenant_id.filter(|s| !s.is_empty()) {
            req = req.header("X-Gonvex-Tenant-Id", tenant);
        }
        if matches!(method, Method::POST | Method::PATCH | Method::PUT | Method::DELETE) {
            req = req.header("Idempotency-Key", uuid::Uuid::new_v4().to_string());
        }
        for (name, value) in extra_headers {
            req = req.header(name.as_str(), value.as_str());
        }
        if let Some(b) = body {
            req = req.json(b);
        }

        let resp = req.send().await.map_err(|e| GatewayError::Network {
            url: url_str.clone(),
            message: e.to_string(),
        })?;
        let status = resp.status();
        let headers = resp.headers().clone();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            return Err(extract_http_error(status, &parsed, &text));
        }
        Ok(RawResponse {
            status: status.as_u16(),
            headers,
            body: text,
        })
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

pub fn normalize_fn_kind(kind: &str) -> String {
    match kind.trim().to_ascii_lowercase().as_str() {
        "reducer" | "mutation" | "write" => "mutation".to_owned(),
        "query" | "read" => "query".to_owned(),
        "action" => "action".to_owned(),
        other => other.to_owned(),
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
