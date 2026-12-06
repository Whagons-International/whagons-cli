//! Output formatting, TTY-aware tables, structured JSON errors, and public
//! CLI exit codes (0–9).

use std::io::{self, IsTerminal, Write};

use serde::Serialize;
use serde_json::{json, Value};

use crate::transport::gateway::GatewayError;
use crate::transport::TransportError;

pub const EXIT_OK: i32 = 0;
pub const EXIT_GENERAL: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_AUTH: i32 = 3;
pub const EXIT_FORBIDDEN: i32 = 4;
pub const EXIT_NOT_FOUND: i32 = 5;
pub const EXIT_INVALID: i32 = 6;
pub const EXIT_RATE_LIMITED: i32 = 7;
pub const EXIT_SERVER: i32 = 8;
pub const EXIT_UPDATE_REQUIRED: i32 = 9;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub exit_code: i32,
}

impl CliError {
    pub fn usage(msg: impl Into<String>) -> Self {
        Self {
            code: "usage".to_owned(),
            message: msg.into(),
            hint: None,
            status: None,
            request_id: None,
            exit_code: EXIT_USAGE,
        }
    }

    pub fn auth(msg: impl Into<String>, hint: Option<&str>) -> Self {
        Self {
            code: "unauthenticated".to_owned(),
            message: msg.into(),
            hint: hint.map(ToOwned::to_owned),
            status: Some(401),
            request_id: None,
            exit_code: EXIT_AUTH,
        }
    }

    pub fn not_found(msg: impl Into<String>, hint: Option<&str>) -> Self {
        Self {
            code: "not_found".to_owned(),
            message: msg.into(),
            hint: hint.map(ToOwned::to_owned),
            status: Some(404),
            request_id: None,
            exit_code: EXIT_NOT_FOUND,
        }
    }

    pub fn invalid(msg: impl Into<String>, hint: Option<&str>) -> Self {
        Self {
            code: "invalid".to_owned(),
            message: msg.into(),
            hint: hint.map(ToOwned::to_owned),
            status: Some(400),
            request_id: None,
            exit_code: EXIT_INVALID,
        }
    }

    pub fn general(msg: impl Into<String>) -> Self {
        Self {
            code: "error".to_owned(),
            message: msg.into(),
            hint: None,
            status: None,
            request_id: None,
            exit_code: EXIT_GENERAL,
        }
    }

    pub fn from_gateway(err: &GatewayError) -> Self {
        match err {
            GatewayError::Network { message, .. } => Self {
                code: "network_error".to_owned(),
                message: err.to_string(),
                hint: Some(format!("check connectivity or WHAGONS_API_URL ({message})")),
                status: None,
                request_id: None,
                exit_code: EXIT_SERVER,
            },
            GatewayError::Http {
                status,
                code,
                message,
            } => {
                let exit_code = match *status {
                    401 => EXIT_AUTH,
                    403 => EXIT_FORBIDDEN,
                    404 | 410 => EXIT_NOT_FOUND,
                    400 | 409 | 422 => EXIT_INVALID,
                    426 => EXIT_UPDATE_REQUIRED,
                    429 => EXIT_RATE_LIMITED,
                    500..=599 => EXIT_SERVER,
                    _ => EXIT_GENERAL,
                };
                let hint = match *status {
                    401 => Some("run `whagons auth login` or verify WHAGONS_API_KEY".to_owned()),
                    426 => Some("run `whagons update` to install a newer version".to_owned()),
                    _ => None,
                };
                Self {
                    code: code.clone(),
                    message: message.clone(),
                    hint,
                    status: Some(*status),
                    request_id: None,
                    exit_code,
                }
            }
            GatewayError::InvalidResponse(msg) => Self::invalid(msg.clone(), None),
        }
    }

    pub fn from_transport(err: &TransportError) -> Self {
        match err {
            TransportError::NotAuthenticated => Self::auth(
                err.to_string(),
                Some("run `whagons auth login` or pass WHAGONS_API_KEY + WHAGONS_TENANT"),
            ),
            TransportError::Gateway(gw) => Self::from_gateway(gw),
            other => Self::general(other.to_string()),
        }
    }
}

impl From<String> for CliError {
    fn from(message: String) -> Self {
        if message.contains("not authenticated") || message.contains("HTTP 401") {
            Self::auth(message, Some("run `whagons auth login`"))
        } else if message.contains("HTTP 403") {
            Self {
                code: "forbidden".to_owned(),
                message,
                hint: None,
                status: Some(403),
                request_id: None,
                exit_code: EXIT_FORBIDDEN,
            }
        } else if message.contains("HTTP 404") {
            Self::not_found(message, None)
        } else if message.contains("HTTP 429") {
            Self {
                code: "rate_limited".to_owned(),
                message,
                hint: Some("retry after a short wait".to_owned()),
                status: Some(429),
                request_id: None,
                exit_code: EXIT_RATE_LIMITED,
            }
        } else {
            Self::general(message)
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Column {
    pub header: &'static str,
    pub path: &'static str,
    pub max_width: usize,
}

impl Column {
    pub const fn new(header: &'static str, path: &'static str, max_width: usize) -> Self {
        Self {
            header,
            path,
            max_width,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct OutputOptions {
    pub force_json: bool,
    pub pretty: bool,
    pub quiet: bool,
}

impl OutputOptions {
    pub fn wants_json(&self) -> bool {
        self.force_json || !io::stdout().is_terminal()
    }

    pub fn print_value(&self, value: &Value, columns: &[Column]) -> io::Result<()> {
        let mut out = io::stdout().lock();
        if self.wants_json() || columns.is_empty() {
            let encoded = if self.pretty || io::stdout().is_terminal() {
                serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
            } else {
                serde_json::to_string(value).unwrap_or_else(|_| value.to_string())
            };
            writeln!(out, "{encoded}")?;
            return Ok(());
        }

        if let Some(arr) = value.as_array() {
            if arr.is_empty() {
                writeln!(out, "(no results)")?;
                return Ok(());
            }
            let table = render_table(arr, columns);
            write!(out, "{table}")?;
            return Ok(());
        }

        let encoded = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
        writeln!(out, "{encoded}")
    }

    pub fn print_error(&self, err: &CliError) -> i32 {
        let mut stderr = io::stderr().lock();
        if self.wants_json() {
            let payload = json!({ "error": err });
            let _ = writeln!(stderr, "{}", payload);
        } else {
            let _ = writeln!(stderr, "error: {}", err.message);
            if let Some(hint) = &err.hint {
                let _ = writeln!(stderr, "hint: {hint}");
            }
            if let Some(req_id) = &err.request_id {
                let _ = writeln!(stderr, "request id: {req_id}");
            }
        }
        err.exit_code
    }

    pub fn info(&self, msg: &str) {
        if !self.quiet {
            let _ = writeln!(io::stderr(), "{msg}");
        }
    }
}

pub fn render_table(rows: &[Value], columns: &[Column]) -> String {
    let mut widths: Vec<usize> = columns.iter().map(|c| c.header.len()).collect();
    let mut matrix: Vec<Vec<String>> = Vec::with_capacity(rows.len());

    for row in rows {
        let mut cells = Vec::with_capacity(columns.len());
        for (i, col) in columns.iter().enumerate() {
            let raw = lookup_path(row, col.path);
            let cell = truncate(&raw, col.max_width);
            widths[i] = widths[i].max(cell.chars().count());
            cells.push(cell);
        }
        matrix.push(cells);
    }

    let mut out = String::new();
    for (i, col) in columns.iter().enumerate() {
        if i > 0 {
            out.push_str("  ");
        }
        let header = col.header.to_ascii_uppercase();
        if i + 1 < columns.len() {
            out.push_str(&pad_right(&header, widths[i]));
        } else {
            out.push_str(&header);
        }
    }
    out.push('\n');

    for cells in &matrix {
        for (i, cell) in cells.iter().enumerate() {
            if i > 0 {
                out.push_str("  ");
            }
            if i + 1 < cells.len() {
                out.push_str(&pad_right(cell, widths[i]));
            } else {
                out.push_str(cell);
            }
        }
        out.push('\n');
    }
    out
}

fn lookup_path(row: &Value, path: &str) -> String {
    let mut cur = row;
    for part in path.split('.') {
        cur = match cur.get(part) {
            Some(v) => v,
            None => return String::new(),
        };
    }
    match cur {
        Value::Null => String::new(),
        Value::String(s) => s.replace(['\r', '\n'], " "),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Array(arr) => arr
            .iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(", "),
        Value::Object(_) => cur.to_string(),
    }
}

fn truncate(s: &str, max: usize) -> String {
    if max == 0 || s.chars().count() <= max {
        return s.to_owned();
    }
    let keep = max.saturating_sub(1);
    let mut out: String = s.chars().take(keep).collect();
    out.push('…');
    out
}

fn pad_right(s: &str, width: usize) -> String {
    let len = s.chars().count();
    if len >= width {
        s.to_owned()
    } else {
        format!("{s}{}", " ".repeat(width - len))
    }
}
