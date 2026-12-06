//! Accent- and case-insensitive reference resolution (workspaces, statuses,
//! priorities, categories, teams, spots, templates, tags, users), task board
//! number resolution, and natural date parsing (`tomorrow`, `+3d`, etc.).

use std::collections::HashMap;

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, TimeZone};
use serde_json::{json, Value};

use crate::transport::gateway::GatewayClient;

#[derive(Debug, Clone, Copy)]
pub struct RefKind {
    pub name: &'static str,
    pub endpoint: &'static str,
    pub id_field: &'static str,
    pub labels: &'static [&'static str],
    pub command: &'static str,
}

pub const REF_KINDS: &[(&str, RefKind)] = &[
    (
        "workspace",
        RefKind {
            name: "workspace",
            endpoint: "workspaces",
            id_field: "_id",
            labels: &["name"],
            command: "whagons workspaces",
        },
    ),
    (
        "category",
        RefKind {
            name: "category",
            endpoint: "categories",
            id_field: "_id",
            labels: &["name"],
            command: "whagons categories",
        },
    ),
    (
        "status",
        RefKind {
            name: "status",
            endpoint: "statuses",
            id_field: "_id",
            labels: &["name", "action"],
            command: "whagons statuses",
        },
    ),
    (
        "priority",
        RefKind {
            name: "priority",
            endpoint: "priorities",
            id_field: "_id",
            labels: &["name"],
            command: "whagons priorities",
        },
    ),
    (
        "team",
        RefKind {
            name: "team",
            endpoint: "teams",
            id_field: "_id",
            labels: &["name", "slug"],
            command: "whagons teams",
        },
    ),
    (
        "spot",
        RefKind {
            name: "spot",
            endpoint: "spots",
            id_field: "_id",
            labels: &["name"],
            command: "whagons spots",
        },
    ),
    (
        "template",
        RefKind {
            name: "template",
            endpoint: "templates",
            id_field: "_id",
            labels: &["name"],
            command: "whagons templates",
        },
    ),
    (
        "tag",
        RefKind {
            name: "tag",
            endpoint: "tags",
            id_field: "_id",
            labels: &["name"],
            command: "whagons tags",
        },
    ),
    (
        "user",
        RefKind {
            name: "user",
            endpoint: "users",
            id_field: "id",
            labels: &["name", "email", "apodo"],
            command: "whagons users",
        },
    ),
];

pub fn ref_kind(name: &str) -> Option<RefKind> {
    REF_KINDS
        .iter()
        .find(|(k, _)| *k == name)
        .map(|(_, spec)| *spec)
}

pub struct Resolver<'a> {
    client: &'a GatewayClient,
    api_key: &'a str,
    tenant_id: &'a str,
    cache: HashMap<String, Vec<Value>>,
    me_id: Option<String>,
}

impl<'a> Resolver<'a> {
    pub fn new(client: &'a GatewayClient, api_key: &'a str, tenant_id: &'a str) -> Self {
        Self {
            client,
            api_key,
            tenant_id,
            cache: HashMap::new(),
            me_id: None,
        }
    }

    pub async fn rows(
        &mut self,
        kind: RefKind,
        scope: &[(String, String)],
    ) -> Result<Vec<Value>, String> {
        let mut query = vec![("limit".to_owned(), "500".to_owned())];
        query.extend(scope.iter().cloned());
        query.sort();
        let cache_key = format!("{}?{:?}", kind.endpoint, query);
        if let Some(hit) = self.cache.get(&cache_key) {
            return Ok(hit.clone());
        }
        let path = format!("/api/v1/{}", kind.endpoint);
        let items = self
            .client
            .paginate(self.api_key, self.tenant_id, &path, &query)
            .await
            .map_err(|e| e.to_string())?;
        self.cache.insert(cache_key, items.clone());
        Ok(items)
    }

    pub async fn me_id(&mut self) -> Result<String, String> {
        if let Some(ref id) = self.me_id {
            return Ok(id.clone());
        }
        let ident = self
            .client
            .identity(self.api_key, self.tenant_id)
            .await
            .map_err(|e| e.to_string())?;
        let id = value_text(ident.get("userId").or_else(|| ident.get("id")));
        if id.is_empty() {
            return Err("unable to resolve current user id from /api/v1/me/tenants".to_owned());
        }
        self.me_id = Some(id.clone());
        Ok(id)
    }

    pub async fn resolve(
        &mut self,
        kind_name: &str,
        value: &str,
        scope: &[(String, String)],
    ) -> Result<String, String> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Ok(String::new());
        }
        let kind = ref_kind(kind_name)
            .ok_or_else(|| format!("unknown reference kind '{kind_name}'"))?;
        if kind_name == "user"
            && (trimmed.eq_ignore_ascii_case("me") || trimmed.eq_ignore_ascii_case("@me"))
        {
            return self.me_id().await;
        }
        let rows = self.rows(kind, scope).await?;
        for row in &rows {
            if value_text(row.get(kind.id_field)) == trimmed {
                return Ok(trimmed.to_owned());
            }
        }
        let needle = fold(trimmed);
        let mut exact = Vec::new();
        let mut partial = Vec::new();
        for row in &rows {
            let mut matched_exact = false;
            for label in kind.labels {
                let cand = fold(&value_text(row.get(*label)));
                if !cand.is_empty() && cand == needle {
                    exact.push(row);
                    matched_exact = true;
                    break;
                }
            }
            if matched_exact {
                continue;
            }
            for label in kind.labels {
                let cand = fold(&value_text(row.get(*label)));
                if !cand.is_empty() && cand.contains(&needle) {
                    partial.push(row);
                    break;
                }
            }
        }
        let picks = if !exact.is_empty() { exact } else { partial };
        match picks.len() {
            1 => Ok(value_text(picks[0].get(kind.id_field))),
            0 => {
                if looks_like_id(trimmed) {
                    Ok(trimmed.to_owned())
                } else {
                    Err(format!(
                        "no {} matches {:?} (see `{}`)",
                        kind.name, trimmed, kind.command
                    ))
                }
            }
            n => {
                let names: Vec<String> = picks
                    .iter()
                    .take(8)
                    .map(|r| {
                        format!(
                            "{} ({})",
                            value_text(r.get(kind.labels[0])),
                            value_text(r.get(kind.id_field))
                        )
                    })
                    .collect();
                Err(format!(
                    "{:?} matches {n} {} entries: {}; pass the id instead",
                    trimmed,
                    kind.name,
                    names.join(", ")
                ))
            }
        }
    }

    pub async fn resolve_many(
        &mut self,
        kind_name: &str,
        values: &[String],
        scope: &[(String, String)],
    ) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for raw in values {
            for part in raw.split(',') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                let id = self.resolve(kind_name, part, scope).await?;
                out.push(id);
            }
        }
        Ok(out)
    }
}

pub fn is_numeric_task_ref(raw: &str) -> bool {
    let trimmed = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    !trimmed.is_empty() && trimmed.bytes().all(|b| b.is_ascii_digit())
}

pub fn task_lookup_query(task_ref: &str) -> Result<Vec<(String, String)>, String> {
    let trimmed = task_ref.trim();
    if trimmed.is_empty() {
        return Err("missing task number or id".to_owned());
    }
    if is_numeric_task_ref(trimmed) {
        let num = trimmed.strip_prefix('#').unwrap_or(trimmed);
        Ok(vec![("id".to_owned(), num.to_owned())])
    } else {
        Ok(vec![("taskId".to_owned(), trimmed.to_owned())])
    }
}

pub async fn get_task(
    client: &GatewayClient,
    api_key: &str,
    tenant_id: &str,
    task_ref: &str,
) -> Result<Value, String> {
    let query = task_lookup_query(task_ref)?;
    let raw = client
        .get_json(api_key, tenant_id, "/api/v1/tasks", &query)
        .await
        .map_err(|e| e.to_string())?;
    let task = match raw {
        Value::Object(map) => Value::Object(map),
        Value::Array(mut arr) if !arr.is_empty() => arr.remove(0),
        _ => return Err(format!("task '{task_ref}' not found")),
    };
    if value_text(task.get("_id")).is_empty() {
        return Err(format!("task '{task_ref}' not found"));
    }
    Ok(task)
}

pub async fn resolve_task_id(
    client: &GatewayClient,
    api_key: &str,
    tenant_id: &str,
    task_ref: &str,
) -> Result<String, String> {
    let trimmed = task_ref.trim();
    if !is_numeric_task_ref(trimmed) {
        return Ok(trimmed.to_owned());
    }
    let task = get_task(client, api_key, tenant_id, trimmed).await?;
    Ok(value_text(task.get("_id")))
}

pub async fn build_custom_field_values(
    client: &GatewayClient,
    api_key: &str,
    tenant_id: &str,
    pairs: &[String],
    category_id: Option<&str>,
) -> Result<Vec<Value>, String> {
    let mut query = vec![("limit".to_owned(), "500".to_owned())];
    if let Some(cat) = category_id.filter(|s| !s.is_empty()) {
        query.push(("categoryId".to_owned(), cat.to_owned()));
    }
    let fields = client
        .paginate(api_key, tenant_id, "/api/v1/custom-fields", &query)
        .await
        .map_err(|e| e.to_string())?;

    let mut out = Vec::with_capacity(pairs.len());
    for pair in pairs {
        let Some((name, val)) = pair.split_once('=') else {
            return Err(format!("--field/--set expects NAME=VALUE, got {pair:?}"));
        };
        let name = name.trim();
        if name.is_empty() {
            return Err(format!("--field/--set expects NAME=VALUE, got {pair:?}"));
        }
        let needle = fold(name);
        let matched = fields.iter().find(|f| {
            value_text(f.get("fieldId")) == name || fold(&value_text(f.get("name"))) == needle
        });
        let Some(field) = matched else {
            return Err(format!(
                "no custom field named {name:?} (see `whagons custom-fields`)"
            ));
        };
        let field_id = value_text(field.get("fieldId"));
        let field_type = value_text(field.get("fieldType")).to_ascii_lowercase();
        let mut obj = serde_json::Map::new();
        obj.insert("fieldId".to_owned(), json!(field_id));
        obj.insert("value".to_owned(), json!(val));
        match field_type.as_str() {
            "number" | "numeric" | "currency" | "decimal" | "integer" => {
                if let Ok(n) = val.trim().parse::<f64>() {
                    obj.insert("valueNumeric".to_owned(), json!(n));
                }
            }
            "date" | "datetime" => {
                if let Ok(ms) = parse_when(val) {
                    obj.insert("valueDate".to_owned(), json!(ms));
                    if let Some(dt) = DateTime::from_timestamp_millis(ms) {
                        obj.insert("value".to_owned(), json!(dt.format("%Y-%m-%d").to_string()));
                    }
                }
            }
            _ => {}
        }
        out.push(Value::Object(obj));
    }
    Ok(out)
}

pub fn looks_like_id(value: &str) -> bool {
    value.len() >= 16
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn value_text(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(other) => other.to_string(),
    }
}

pub fn fold(value: &str) -> String {
    let lower = value.trim().to_lowercase();
    let mut mapped = String::with_capacity(lower.len());
    for ch in lower.chars() {
        let repl = match ch {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            other => other,
        };
        mapped.push(repl);
    }
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parses natural due/start dates into Unix milliseconds:
/// `today`, `tomorrow`, `+3d`, `+4h`, `+30m`, `YYYY-MM-DD`, `YYYY-MM-DD HH:MM`,
/// RFC 3339, or Unix milliseconds.
pub fn parse_when(value: &str) -> Result<i64, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err("date cannot be empty".to_owned());
    }
    let now = Local::now();
    let end_of_day = |date: NaiveDate| -> Option<i64> {
        let naive = date.and_hms_opt(23, 59, 0)?;
        Local
            .from_local_datetime(&naive)
            .earliest()
            .map(|dt| dt.timestamp_millis())
    };
    let lower = trimmed.to_ascii_lowercase();
    if lower == "today" {
        return end_of_day(now.date_naive()).ok_or_else(|| "invalid local date".to_owned());
    }
    if lower == "tomorrow" {
        let next = now.date_naive() + Duration::days(1);
        return end_of_day(next).ok_or_else(|| "invalid local date".to_owned());
    }
    if let Some(rest) = lower.strip_prefix('+') {
        if let Some(days) = rest.strip_suffix('d').and_then(|n| n.parse::<i64>().ok()) {
            return Ok((now + Duration::days(days)).timestamp_millis());
        }
        if let Some(hours) = rest.strip_suffix('h').and_then(|n| n.parse::<i64>().ok()) {
            return Ok((now + Duration::hours(hours)).timestamp_millis());
        }
        if let Some(mins) = rest.strip_suffix('m').and_then(|n| n.parse::<i64>().ok()) {
            return Ok((now + Duration::minutes(mins)).timestamp_millis());
        }
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Ok(dt.timestamp_millis());
    }
    if let Ok(naive) = NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M") {
        if let Some(dt) = Local.from_local_datetime(&naive).earliest() {
            return Ok(dt.timestamp_millis());
        }
    }
    if let Ok(date) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        if let Some(ms) = end_of_day(date) {
            return Ok(ms);
        }
    }
    if let Ok(ms) = trimmed.parse::<i64>() {
        if ms > 1_000_000_000_000 {
            return Ok(ms);
        }
        if ms > 1_000_000_000 {
            return Ok(ms * 1000);
        }
    }
    Err(format!(
        "cannot parse date {trimmed:?}; expected YYYY-MM-DD, 'YYYY-MM-DD HH:MM', RFC 3339, today, tomorrow, or +3d/+4h/+30m"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_accents_and_whitespace() {
        assert_eq!(fold("  En   Revisión  "), "en revision");
        assert_eq!(fold("Mañana Çédilla"), "manana cedilla");
    }

    #[test]
    fn parses_natural_dates() {
        assert!(parse_when("today").unwrap() > 0);
        assert!(parse_when("tomorrow").unwrap() > parse_when("today").unwrap());
        assert!(parse_when("+3d").unwrap() > 0);
        assert!(parse_when("2026-10-01").unwrap() > 0);
        assert!(parse_when("2026-10-01 14:30").unwrap() > 0);
        assert!(parse_when("2026-10-01T14:30:00Z").unwrap() > 0);
        assert!(parse_when("not-a-date").is_err());
    }

    #[test]
    fn detects_numeric_task_refs() {
        assert!(is_numeric_task_ref("3465"));
        assert!(is_numeric_task_ref("#3465"));
        assert!(!is_numeric_task_ref("task_abc123"));
    }
}
