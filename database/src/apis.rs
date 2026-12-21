//! API inventory, symmetric to functions::inventory. Tolerates both the
//! STRUCTURE object form and the DEFINE-string form.

use crate::Connection;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct ApiRef {
    pub path: String,
    pub methods: Vec<String>,
    pub comment: Option<String>,
    pub permissions_none: bool,
    pub security_invoker: bool,
}

impl ApiRef {
    pub fn accepts_post(&self) -> bool {
        self.methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case("post") || m == "any")
    }
}

pub async fn inventory(db: &Connection) -> Result<HashMap<String, ApiRef>, String> {
    let root = crate::info(db, "INFO FOR DB STRUCTURE", "INFO FOR DB").await?;
    let mut out = HashMap::new();
    match root.get("apis") {
        Some(Value::Object(map)) => {
            for (path, def) in map {
                out.insert(path.clone(), from_value(path, def));
            }
        }
        Some(Value::Array(list)) => {
            for def in list {
                if let Some(path) = def.get("name").and_then(Value::as_str) {
                    out.insert(path.to_owned(), from_value(path, def));
                }
            }
        }
        _ => {}
    }
    Ok(out)
}

fn from_value(path: &str, def: &Value) -> ApiRef {
    let mut api = ApiRef {
        path: path.to_owned(),
        ..Default::default()
    };
    if let Some(obj) = def.as_object() {
        api.comment = obj.get("comment").and_then(Value::as_str).map(String::from);
        if let Some(Value::Array(ms)) = obj.get("methods").or_else(|| obj.get("for")) {
            api.methods = ms
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
        }
        api.permissions_none = obj.get("permissions").and_then(Value::as_str) == Some("NONE");
        api.security_invoker = obj.get("security").and_then(Value::as_str) == Some("INVOKER");
        return api;
    }
    // DEFINE-string fallback. Best-effort; STRUCTURE is the supported path.
    let text = def.as_str().unwrap_or_default();
    let up = text.to_ascii_uppercase();
    if let Some(at) = up.find(" FOR ") {
        let rest = &text[at + 5..];
        let end = ["MIDDLEWARE", "THEN", "PERMISSIONS", "SECURITY", "COMMENT"]
            .iter()
            .filter_map(|k| up[at + 5..].find(k).map(|i| at + 5 + i))
            .min()
            .unwrap_or(text.len());
        api.methods = text[at + 5..end]
            .split(',')
            .map(|s| s.trim().trim_end_matches(';').to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
    }
    api.permissions_none = up.contains("PERMISSIONS NONE");
    api.security_invoker = up.contains("SECURITY INVOKER");
    if let Some(at) = up.find("COMMENT ") {
        api.comment = crate::surql_scan::first_string(&text[at + 8..]);
    }
    api
}
