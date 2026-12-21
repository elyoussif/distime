use std::path::Path;

use serde_json::Value;

use crate::Connection;

#[derive(Clone, Debug, Default)]
pub struct Field {
    pub name: String,
    pub kind: Option<String>,
    pub default: Option<String>,
    pub readonly: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Table {
    pub name: String,
    pub fields: Vec<Field>,
    pub indexes: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Schema {
    pub tables: Vec<Table>,
}

impl Schema {
    pub fn table(&self, name: &str) -> Option<&Table> {
        self.tables
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
    }
}

async fn one(db: &Connection, sql: &str) -> Result<Value, String> {
    let mut res = db.query(sql).await.map_err(|e| e.to_string())?;
    let value: Value = res
        .take::<surrealdb::types::Value>(0)
        .map_err(|e| e.to_string())?
        .into_json_value();
    Ok(value)
}

/// `STRUCTURE` gives JSON; older engines only give DEFINE strings. Try the
/// good form, fall back rather than losing intelligence entirely.
async fn info(db: &Connection, structured: &str, plain: &str) -> Result<Value, String> {
    match one(db, plain).await {
        Ok(v) if !v.is_null() => Ok(v),
        _ => one(db, structured).await,
    }
}

pub async fn introspect(db: &Connection) -> Result<Schema, String> {
    let root = info(db, "INFO FOR DB STRUCTURE", "INFO FOR DB").await?;
    let mut tables = Vec::new();
    match root.get("tables") {
        Some(Value::Object(map)) => {
            for name in map.keys() {
                let detail = info(
                    db,
                    &format!("INFO FOR TABLE `{name}` STRUCTURE"),
                    &format!("INFO FOR TABLE `{name}`"),
                )
                .await
                .unwrap_or(Value::Null);
                tables.push(table_from(name, &detail));
            }
        }
        Some(Value::Array(list)) => {
            for item in list {
                let Some(name) = item.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let detail = info(
                    db,
                    &format!("INFO FOR TABLE `{name}` STRUCTURE"),
                    &format!("INFO FOR TABLE `{name}`"),
                )
                .await
                .unwrap_or(Value::Null);
                tables.push(table_from(name, &detail));
            }
        }
        _ => {}
    }
    tables.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Schema { tables })
}

/// A system's schema, derived only from its migrations on a fresh Mem db.
pub async fn for_system(system_dir: &Path) -> Result<Schema, String> {
    let db = crate::connect_memory().await.map_err(|e| e.to_string())?;
    let scoped = crate::scoped(&db, "schema")
        .await
        .map_err(|e| e.to_string())?;
    crate::apply_schema(&scoped, system_dir, "schema").await?;
    introspect(&scoped).await
}

fn table_from(name: &str, detail: &Value) -> Table {
    let mut fields: Vec<Field> = match detail.get("fields") {
        Some(Value::Object(map)) => map
            .iter()
            .map(|(name, def)| field_from(name, def))
            .collect(),
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(|def| {
                def.get("name")
                    .and_then(Value::as_str)
                    .map(|name| field_from(name, def))
            })
            .collect(),
        _ => Vec::new(),
    };
    fields.sort_by(|a, b| a.name.cmp(&b.name));
    let mut indexes: Vec<String> = match detail.get("indexes") {
        Some(Value::Object(map)) => map.keys().cloned().collect(),
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(|v| v.get("name").and_then(Value::as_str).map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    };
    indexes.sort();
    Table {
        name: name.to_string(),
        fields,
        indexes,
    }
}

fn field_from(name: &str, def: &Value) -> Field {
    if let Some(obj) = def.as_object() {
        return Field {
            name: name.to_string(),
            kind: obj
                .get("type")
                .or_else(|| obj.get("kind"))
                .and_then(Value::as_str)
                .map(str::to_string),
            default: obj
                .get("default")
                .and_then(Value::as_str)
                .map(str::to_string),
            readonly: obj
                .get("readonly")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        };
    }
    let text = def.as_str().unwrap_or_default();
    Field {
        name: name.to_string(),
        kind: after_keyword(text, "TYPE"),
        default: after_keyword(text, "DEFAULT"),
        readonly: text.to_ascii_uppercase().contains("READONLY"),
    }
}

/// Pull one clause out of a `DEFINE FIELD ...` string.
fn after_keyword(text: &str, keyword: &str) -> Option<String> {
    let upper = text.to_ascii_uppercase();
    let at = upper.find(&format!(" {keyword} "))? + keyword.len() + 2;
    let rest = text.get(at..)?;
    const STOPS: &[&str] = &[
        " DEFAULT ",
        " VALUE ",
        " ASSERT ",
        " READONLY",
        " FLEXIBLE",
        " PERMISSIONS",
        " COMMENT",
        ";",
    ];
    let rest_upper = rest.to_ascii_uppercase();
    let end = STOPS
        .iter()
        .filter_map(|s| rest_upper.find(s))
        .min()
        .unwrap_or(rest.len());
    let out = rest[..end].trim();
    if out.is_empty() {
        None
    } else {
        Some(out.to_string())
    }
}
