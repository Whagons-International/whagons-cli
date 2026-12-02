//! Persistent auth profile storage and environment resolution.
//!
//! Credentials are stored in `~/.config/whagons/mcp-auth.json` (or
//! `WHAGONS_CONFIG_DIR` / `%AppData%\whagons` on Windows) with mode `0600` on
//! Unix, written atomically via temp file + rename.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const DEFAULT_STAGING_API_URL: &str = "https://api.staging.whagons.com";
pub const DEFAULT_PRODUCTION_API_URL: &str = "https://gonvex.whagons.com";
pub const DEFAULT_PROFILE_NAME: &str = "default";

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("could not determine config directory (set WHAGONS_CONFIG_DIR or HOME)")]
    NoConfigDir,
    #[error("failed to read config file {path}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse config file {path}: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("failed to write config file {path}: {source}")]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AuthUser {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Transport-specific credentials stored in a profile.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ProfileAuth {
    /// Standard Whagons API Gateway (`/api/v1`) authenticated by a revocable API key
    /// minted via `/cli/authorize` browser device login or Settings -> API keys.
    Gateway {
        api_url: String,
        api_key: String,
        tenant_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tenant_domain: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        app_url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expires_at: Option<i64>,
    },
    /// Direct Gonvex v2 WebSocket connection (Cloudflare Workers stacks without
    /// `whagons-api-gateway`, or local development stacks).
    GonvexDirect {
        gonvex_url: String,
        project_id: String,
        tenant_id: String,
        access_token: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refresh_token: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        access_expires_at: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refresh_expires_at: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        app_url: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AuthProfile {
    pub name: String,
    #[serde(flatten)]
    pub auth: ProfileAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<AuthUser>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_plugin: Option<String>,
}

impl AuthProfile {
    /// Returns a redacted summary safe for MCP tool outputs and logs.
    pub fn redacted_summary(&self) -> serde_json::Value {
        match &self.auth {
            ProfileAuth::Gateway {
                api_url,
                api_key,
                tenant_id,
                project_id,
                tenant_domain,
                app_url,
                key_id,
                key_name,
                expires_at,
            } => serde_json::json!({
                "profile": self.name,
                "mode": "gateway",
                "apiUrl": api_url,
                "tenantId": tenant_id,
                "projectId": project_id,
                "tenantDomain": tenant_domain,
                "appUrl": app_url,
                "keyId": key_id,
                "keyName": key_name,
                "keyHint": key_hint(api_key),
                "expiresAt": expires_at,
                "user": self.user,
                "defaultPlugin": self.default_plugin,
            }),
            ProfileAuth::GonvexDirect {
                gonvex_url,
                project_id,
                tenant_id,
                access_token,
                refresh_token,
                access_expires_at,
                refresh_expires_at,
                app_url,
            } => serde_json::json!({
                "profile": self.name,
                "mode": "gonvex_direct",
                "gonvexUrl": gonvex_url,
                "projectId": project_id,
                "tenantId": tenant_id,
                "appUrl": app_url,
                "tokenHint": key_hint(access_token),
                "hasRefreshToken": refresh_token.as_deref().is_some_and(|t| !t.is_empty()),
                "accessExpiresAt": access_expires_at,
                "refreshExpiresAt": refresh_expires_at,
                "user": self.user,
                "defaultPlugin": self.default_plugin,
            }),
        }
    }
}

fn key_hint(secret: &str) -> String {
    let trimmed = secret.trim();
    if trimmed.len() <= 4 {
        "****".to_owned()
    } else {
        format!("...{}", &trimmed[trimmed.len() - 4..])
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AuthStoreFile {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_profile: Option<String>,
    #[serde(default)]
    pub profiles: BTreeMap<String, AuthProfile>,
}

fn default_version() -> u32 {
    1
}

/// Manages reading and writing `~/.config/whagons/mcp-auth.json`.
#[derive(Debug, Clone)]
pub struct AuthStore {
    path: PathBuf,
}

impl AuthStore {
    pub fn default_store() -> Result<Self, ConfigError> {
        let dir = config_dir()?;
        Ok(Self {
            path: dir.join("mcp-auth.json"),
        })
    }

    pub fn from_path(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<AuthStoreFile, ConfigError> {
        match fs::read_to_string(&self.path) {
            Ok(raw) => serde_json::from_str(&raw).map_err(|source| ConfigError::Parse {
                path: self.path.clone(),
                source,
            }),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(AuthStoreFile {
                version: 1,
                active_profile: None,
                profiles: BTreeMap::new(),
            }),
            Err(source) => Err(ConfigError::Read {
                path: self.path.clone(),
                source,
            }),
        }
    }

    pub fn save(&self, data: &AuthStoreFile) -> Result<(), ConfigError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|source| ConfigError::Write {
                path: parent.to_path_buf(),
                source,
            })?;
            set_dir_permissions(parent);
        }
        let encoded = serde_json::to_vec_pretty(data).map_err(|source| ConfigError::Parse {
            path: self.path.clone(),
            source,
        })?;
        let tmp_path = self.path.with_extension(format!(
            "tmp.{}",
            uuid::Uuid::new_v4().simple()
        ));
        write_secret_file(&tmp_path, &encoded).map_err(|source| ConfigError::Write {
            path: tmp_path.clone(),
            source,
        })?;
        fs::rename(&tmp_path, &self.path).map_err(|source| {
            let _ = fs::remove_file(&tmp_path);
            ConfigError::Write {
                path: self.path.clone(),
                source,
            }
        })?;
        Ok(())
    }

    pub fn upsert_profile(
        &self,
        profile: AuthProfile,
        set_active: bool,
    ) -> Result<(), ConfigError> {
        let mut store = self.load()?;
        let name = profile.name.clone();
        store.profiles.insert(name.clone(), profile);
        if set_active || store.active_profile.is_none() {
            store.active_profile = Some(name);
        }
        self.save(&store)
    }

    pub fn remove_profile(&self, name: &str) -> Result<Option<AuthProfile>, ConfigError> {
        let mut store = self.load()?;
        let removed = store.profiles.remove(name);
        if store.active_profile.as_deref() == Some(name) {
            store.active_profile = store.profiles.keys().next().cloned();
        }
        self.save(&store)?;
        Ok(removed)
    }

    /// Resolves the active profile, applying environment variable overrides when set.
    pub fn resolve_active(&self, requested_profile: Option<&str>) -> Result<Option<AuthProfile>, ConfigError> {
        if let Some(env_profile) = profile_from_env() {
            return Ok(Some(env_profile));
        }
        let store = self.load()?;
        let env_profile_name = env::var("WHAGONS_PROFILE").ok().filter(|s| !s.trim().is_empty());
        let name = requested_profile
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(env_profile_name.as_deref())
            .or(store.active_profile.as_deref());
        let Some(name) = name else {
            return Ok(None);
        };
        Ok(store.profiles.get(name).cloned())
    }
}

/// Resolves an ephemeral profile directly from environment variables when
/// credentials are injected (CI, scripts, or direct Cloudflare Gonvex sessions).
pub fn profile_from_env() -> Option<AuthProfile> {
    let api_key = env_non_empty("WHAGONS_API_KEY");
    let tenant = env_non_empty("WHAGONS_TENANT").or_else(|| env_non_empty("GONVEX_TENANT"));
    let default_plugin = env_non_empty("WHAGONS_VERTICAL_PLUGIN");

    if let (Some(api_key), Some(tenant_id)) = (api_key, tenant.clone()) {
        let api_url = env_non_empty("WHAGONS_API_URL").unwrap_or_else(default_api_url_from_env);
        return Some(AuthProfile {
            name: "env".to_owned(),
            auth: ProfileAuth::Gateway {
                api_url,
                api_key,
                tenant_id,
                project_id: env_non_empty("GONVEX_PROJECT_ID"),
                tenant_domain: None,
                app_url: env_non_empty("WHAGONS_APP_URL"),
                key_id: None,
                key_name: None,
                expires_at: None,
            },
            user: None,
            default_plugin,
        });
    }

    let gonvex_url = env_non_empty("GONVEX_URL");
    let project_id = env_non_empty("GONVEX_PROJECT_ID");
    let access_token = env_non_empty("GONVEX_ACCESS_TOKEN").or_else(|| env_non_empty("GONVEX_TOKEN"));
    if let (Some(gonvex_url), Some(project_id), Some(tenant_id), Some(access_token)) =
        (gonvex_url, project_id, tenant, access_token)
    {
        return Some(AuthProfile {
            name: "env".to_owned(),
            auth: ProfileAuth::GonvexDirect {
                gonvex_url: normalize_gonvex_ws_url(&gonvex_url, &project_id),
                project_id,
                tenant_id,
                access_token,
                refresh_token: env_non_empty("GONVEX_REFRESH_TOKEN"),
                access_expires_at: None,
                refresh_expires_at: None,
                app_url: env_non_empty("WHAGONS_APP_URL"),
            },
            user: None,
            default_plugin,
        });
    }

    None
}

pub fn default_api_url_from_env() -> String {
    if let Some(url) = env_non_empty("WHAGONS_API_URL") {
        return url.trim_end_matches('/').to_owned();
    }
    match env_non_empty("WHAGONS_ENV").as_deref() {
        Some("production") | Some("prod") => DEFAULT_PRODUCTION_API_URL.to_owned(),
        _ => DEFAULT_STAGING_API_URL.to_owned(),
    }
}

/// Normalizes an `https://` or `wss://` Gonvex runtime URL into the exact
/// `wss://<host>/ws?project=<projectId>` WebSocket endpoint required by both
/// standalone Rust Gonvex and Cloudflare Workers Gonvex stacks.
pub fn normalize_gonvex_ws_url(raw: &str, project_id: &str) -> String {
    let trimmed = raw.trim();
    let ws_raw = if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        trimmed.to_owned()
    };
    let Ok(mut parsed) = url::Url::parse(&ws_raw) else {
        return ws_raw;
    };
    if parsed.path().is_empty() || parsed.path() == "/" {
        parsed.set_path("/ws");
    }
    let has_project = parsed.query_pairs().any(|(k, _)| k == "project");
    if !has_project && !project_id.trim().is_empty() {
        parsed
            .query_pairs_mut()
            .append_pair("project", project_id.trim());
    }
    parsed.to_string()
}

fn env_non_empty(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

fn config_dir() -> Result<PathBuf, ConfigError> {
    if let Some(custom) = env_non_empty("WHAGONS_CONFIG_DIR") {
        return Ok(PathBuf::from(custom));
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = env_non_empty("APPDATA") {
            return Ok(PathBuf::from(appdata).join("whagons"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = env_non_empty("HOME") {
            return Ok(PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("whagons"));
        }
    }
    if let Some(xdg) = env_non_empty("XDG_CONFIG_HOME") {
        return Ok(PathBuf::from(xdg).join("whagons"));
    }
    if let Some(home) = env_non_empty("HOME") {
        return Ok(PathBuf::from(home).join(".config").join("whagons"));
    }
    Err(ConfigError::NoConfigDir)
}

fn write_secret_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    }
}

fn set_dir_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_cloudflare_and_local_ws_urls() {
        assert_eq!(
            normalize_gonvex_ws_url("https://worker.example.workers.dev", "proj-123"),
            "wss://worker.example.workers.dev/ws?project=proj-123"
        );
        assert_eq!(
            normalize_gonvex_ws_url("wss://worker.example.workers.dev/ws?project=proj-123", "proj-123"),
            "wss://worker.example.workers.dev/ws?project=proj-123"
        );
        assert_eq!(
            normalize_gonvex_ws_url("http://127.0.0.1:8788", "local-proj"),
            "ws://127.0.0.1:8788/ws?project=local-proj"
        );
    }

    #[test]
    fn round_trips_profiles_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let store = AuthStore::from_path(dir.path().join("mcp-auth.json"));
        let profile = AuthProfile {
            name: "acme".to_owned(),
            auth: ProfileAuth::Gateway {
                api_url: DEFAULT_STAGING_API_URL.to_owned(),
                api_key: "whg_live_0123456789abcdef".to_owned(),
                tenant_id: "tenant-acme".to_owned(),
                project_id: Some("proj-1".to_owned()),
                tenant_domain: Some("acme".to_owned()),
                app_url: Some("https://acme.staging.whagons.com".to_owned()),
                key_id: Some("cli-login:abc".to_owned()),
                key_name: Some("whagons-mcp".to_owned()),
                expires_at: None,
            },
            user: Some(AuthUser {
                id: Some("member-1".to_owned()),
                email: Some("admin@acme.test".to_owned()),
                name: Some("Admin".to_owned()),
            }),
            default_plugin: Some("vertical-acme".to_owned()),
        };

        store.upsert_profile(profile.clone(), true).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.active_profile.as_deref(), Some("acme"));
        assert_eq!(loaded.profiles.get("acme"), Some(&profile));

        let summary = profile.redacted_summary();
        assert_eq!(summary["keyHint"], "...cdef");
        assert!(!summary.to_string().contains("0123456789"));

        let removed = store.remove_profile("acme").unwrap();
        assert_eq!(removed, Some(profile));
        assert!(store.load().unwrap().profiles.is_empty());
    }
}
