use crate::Connection;
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default)]
pub struct FnArg {
    pub name: String,
    pub kind: String,
    pub optional: bool,
}

#[derive(Clone, Debug, Default)]
pub struct FunctionRef {
    /// Bare name, no `fn::` — e.g. "greet" or "pub::get_balance".
    pub name: String,
    pub public: bool,
    pub args: Vec<FnArg>,
    pub returns: Option<String>,
    pub comment: Option<String>,
    /// SurrealQL source file that defines it, for error help.
    pub source: Option<PathBuf>,
}

impl FunctionRef {
    /// A pipeline step target: one opaque ctx argument, not pub.
    pub fn is_step_shaped(&self) -> bool {
        !self.public
            && self.args.len() == 1
            && matches!(self.args[0].kind.as_str(), "object" | "any")
    }
}

/// `[a-z_][a-z0-9_]*`, optionally namespaced with `::`. No hyphens.
pub fn is_fn_name(name: &str) -> bool {
    !name.is_empty()
        && name.split("::").all(|seg| {
            let mut c = seg.chars();
            matches!(c.next(), Some('a'..='z' | '_'))
                && c.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
}

pub async fn inventory(db: &Connection) -> Result<HashMap<String, FunctionRef>, String> {
    let root = crate::info(db, "INFO FOR DB STRUCTURE", "INFO FOR DB").await?;
    let mut out = HashMap::new();
    if let Some(map) = root.get("functions").and_then(Value::as_object) {
        for (name, def) in map {
            let bare = name.strip_prefix("fn::").unwrap_or(name).to_string();
            out.insert(bare.clone(), function_from(&bare, def));
        }
    } else if let Some(list) = root.get("functions").and_then(Value::as_array) {
        // SurrealDB's STRUCTURE form uses a list of named definitions, while
        // the plain INFO form uses a map from name to DEFINE string.
        for def in list {
            let Some(name) = def.get("name").and_then(Value::as_str) else {
                continue;
            };
            let bare = name.strip_prefix("fn::").unwrap_or(name).to_string();
            out.insert(bare.clone(), function_from(&bare, def));
        }
    }
    Ok(out)
}

/// Tolerant of both the STRUCTURE object form and the DEFINE-string form.
fn function_from(name: &str, def: &Value) -> FunctionRef {
    let mut f = FunctionRef {
        name: name.to_string(),
        public: name.starts_with("pub::"),
        ..Default::default()
    };
    if let Some(obj) = def.as_object() {
        f.comment = obj.get("comment").and_then(Value::as_str).map(String::from);
        f.returns = obj
            .get("returns")
            .or_else(|| obj.get("return_type"))
            .and_then(Value::as_str)
            .map(String::from);
        let args = obj
            .get("args")
            .or_else(|| obj.get("arguments"))
            .or_else(|| obj.get("params"));
        match args {
            Some(Value::Array(list)) => {
                for a in list {
                    if let Some(ao) = a.as_object() {
                        let kind = ao
                            .get("type")
                            .or_else(|| ao.get("kind"))
                            .and_then(Value::as_str)
                            .unwrap_or("any")
                            .to_string();
                        f.args.push(FnArg {
                            name: ao
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string(),
                            optional: kind.starts_with("option<"),
                            kind,
                        });
                    }
                }
            }
            Some(Value::Object(map)) => {
                for (n, k) in map {
                    let kind = k.as_str().unwrap_or("any").to_string();
                    f.args.push(FnArg {
                        name: n.clone(),
                        optional: kind.starts_with("option<"),
                        kind,
                    });
                }
            }
            _ => {}
        }
        return f;
    }
    // DEFINE-string fallback: pull ($a: type, ...) and -> type out by hand.
    let text = def.as_str().unwrap_or_default();
    if let Some(open) = text.find('(')
        && let Some(close) = text[open..].find(')').map(|i| open + i)
    {
        for part in text[open + 1..close].split(',') {
            let part = part.trim();
            let Some(rest) = part.strip_prefix('$') else {
                continue;
            };
            let (n, k) = rest.split_once(':').unwrap_or((rest, "any"));
            let kind = k.trim().to_string();
            f.args.push(FnArg {
                name: n.trim().to_string(),
                optional: kind.starts_with("option<"),
                kind,
            });
        }
    }
    if let Some(at) = text.find("->") {
        let rest = &text[at + 2..];
        f.returns = Some(rest.split('{').next().unwrap_or(rest).trim().to_string());
    }
    f
}

/// Crude but honest: every `fn::<name>` a SurrealQL source DEFINEs, for source mapping.
fn defined_names(sql: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = sql;
    while let Some(at) = rest.find("DEFINE FUNCTION") {
        rest = &rest[at..];
        if let Some(f) = rest.find("fn::") {
            let name: String = rest[f + 4..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ':')
                .collect();
            if !name.is_empty() {
                out.push(name);
            }
        }
        rest = &rest[1..];
    }
    out
}

/// The application's functions, derived from migrations and self-contained
/// feature sources on an isolated database.
pub async fn for_application(project_root: &Path) -> Result<HashMap<String, FunctionRef>, String> {
    let db = crate::connect_memory()
        .await
        .map_err(|error| error.to_string())?;
    crate::stdlib::bootstrap(&db).await?;
    crate::apply_schema(&db, project_root, "app").await?;

    let feature_sources = crate::apis::collect_feature_sources(project_root)?;
    if !feature_sources.is_empty() {
        crate::apis::apply_feature_sources(&db, &feature_sources).await?;
    }

    let mut fns = inventory(&db).await?;
    let migrations_dir = project_root.join("migrations");
    if let Ok(entries) = fs::read_dir(&migrations_dir) {
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .collect();
        paths.sort();
        for path in paths {
            if path.extension().and_then(|extension| extension.to_str()) != Some("surql") {
                continue;
            }
            let Ok(sql) = fs::read_to_string(&path) else {
                continue;
            };
            for name in defined_names(&sql) {
                if let Some(function) = fns.get_mut(&name) {
                    function.source = Some(path.clone());
                }
            }
        }
    }

    for source in feature_sources {
        let path = project_root.join(&source.path);
        for name in defined_names(&source.source) {
            if let Some(function) = fns.get_mut(&name) {
                function.source = Some(path.clone());
            }
        }
    }

    Ok(fns)
}
