//! API inventory, symmetric to functions::inventory. Tolerates both the
//! STRUCTURE object form and the DEFINE-string form.

use crate::Connection;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
};

use surrealdb::{engine::local::Db, method::Transaction};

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
            .any(|method| method.eq_ignore_ascii_case("post") || method.eq_ignore_ascii_case("any"))
    }
}

/// The complete response returned by a DEFINE API endpoint.
#[derive(Clone, Debug)]
pub struct Reply {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: surrealdb::types::Value,
}

impl Reply {
    /// Distime uses this optional header to correlate an API invocation with
    /// runtime diagnostics. Header names are matched case-insensitively.
    pub fn request_id(&self) -> Option<String> {
        self.headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("x-request-id"))
            .map(|(_, value)| value.clone())
    }
}

/// Invoke one DEFINE API endpoint within the caller's transaction.
///
/// This deliberately returns non-2xx responses as ordinary replies. The
/// endpoint's typed $distime response body decides commit vs rollback;
/// HTTP status alone never makes that decision.
pub async fn invoke(
    transaction: &Transaction<Db>,
    path: &str,
    request: Value,
) -> Result<Reply, String> {
    if !path.starts_with('/') || path.starts_with("//") {
        return Err(format!(
            "API path must be an absolute database-local path, got '{path}'"
        ));
    }

    let response = transaction
        .api()
        .post(path, request)
        .await
        .map_err(|error| format!("could not invoke API '{path}': {error}"))?;

    Ok(Reply {
        status: response.status,
        headers: response.headers,
        body: response.body,
    })
}

fn collect_api_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "could not read API directory '{}': {error}",
                dir.display()
            ));
        }
    };
    let mut paths = entries
        .map(|entry| {
            entry
                .map(|entry| entry.path())
                .map_err(|error| error.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_api_files(&path, out)?;
        } else if path.extension().and_then(|extension| extension.to_str()) == Some("surql") {
            out.push(path);
        }
    }
    Ok(())
}

/// Install all project API definitions into the single selected database.
/// Each source is checked for namespace ownership and idempotent OVERWRITE.
pub async fn apply_project_sources(db: &Connection, project_root: &Path) -> Result<(), String> {
    if project_root.join("api").is_dir() {
        let api_dir = project_root.join("api");
        let mut files = Vec::new();
        collect_api_files(&api_dir, &mut files)?;
        for file in files {
            let source = fs::read_to_string(&file).map_err(|error| {
                format!("could not read API source '{}': {error}", file.display())
            })?;
            let definitions = crate::surql_scan::api_definitions(&source);
            if definitions.is_empty() {
                return Err(format!(
                    "API source '{}' contains no DEFINE API statement",
                    file.display()
                ));
            }
            let relative = file.strip_prefix(&api_dir).unwrap_or(&file);
            let kind = relative
                .components()
                .next()
                .and_then(|component| component.as_os_str().to_str())
                .ok_or_else(|| format!("API source '{}' must live under api/<kind>/", file.display()))?;
            let expected_prefix = format!("/{kind}/");
            for definition in &definitions {
                if !definition.path.starts_with(&expected_prefix) {
                    return Err(format!(
                        "API '{}' in '{}' must use the project route prefix '{expected_prefix}'",
                        definition.path, file.display()
                    ));
                }
                if !definition.overwrite {
                    return Err(format!(
                        "API '{}' in '{}' must use DEFINE API OVERWRITE for idempotent installation",
                        definition.path, file.display()
                    ));
                }
            }
            db.query(&source)
                .await
                .map_err(|error| format!("API source '{}' transport failed: {error}", file.display()))?
                .check()
                .map_err(|error| format!("API source '{}' failed: {error}", file.display()))?;
        }
        return Ok(());
    }

    // Compatibility for existing multi-directory projects.
    let legacy_root = if project_root.join("systems").is_dir() {
        project_root.join("systems")
    } else {
        project_root.to_path_buf()
    };
    let entries = fs::read_dir(&legacy_root).map_err(|error| {
        format!(
            "failed to read legacy project source directory '{}': {error}",
            legacy_root.display()
        )
    })?;
    let mut system_dirs = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect::<Vec<_>>();
    system_dirs.sort();

    for system_dir in system_dirs {
        let Some(system) = system_dir.file_name().and_then(|name| name.to_str()) else {
            return Err(format!("legacy source directory '{}' is not valid UTF-8", system_dir.display()));
        };
        let api_dir = system_dir.join("api");
        let mut files = Vec::new();
        collect_api_files(&api_dir, &mut files)?;
        for file in files {
            let source = fs::read_to_string(&file).map_err(|error| {
                format!("could not read API source '{}': {error}", file.display())
            })?;
            let definitions = crate::surql_scan::api_definitions(&source);
            if definitions.is_empty() {
                return Err(format!("API source '{}' contains no DEFINE API statement", file.display()));
            }
            let expected_prefix = format!("/{system}/");
            for definition in &definitions {
                if !definition.path.starts_with(&expected_prefix) {
                    return Err(format!(
                        "API '{}' in '{}' is outside its owning system namespace '{expected_prefix}'",
                        definition.path, file.display()
                    ));
                }
                if !definition.overwrite {
                    return Err(format!(
                        "API '{}' in '{}' must use DEFINE API OVERWRITE for idempotent installation",
                        definition.path, file.display()
                    ));
                }
            }
            db.query(&source).await
                .map_err(|error| format!("API source '{}' transport failed: {error}", file.display()))?
                .check()
                .map_err(|error| format!("API source '{}' failed: {error}", file.display()))?;
        }
    }
    Ok(())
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

#[cfg(test)]
mod api_ref_tests {
    use super::ApiRef;
    use serde_json::json;

    #[test]
    fn post_and_any_methods_are_case_insensitive() {
        assert!(
            ApiRef {
                methods: vec!["POST".into()],
                ..Default::default()
            }
            .accepts_post()
        );
        assert!(
            ApiRef {
                methods: vec!["ANY".into()],
                ..Default::default()
            }
            .accepts_post()
        );
        assert!(
            !ApiRef {
                methods: vec!["GET".into()],
                ..Default::default()
            }
            .accepts_post()
        );
    }

    #[test]
    fn structured_security_values_are_case_insensitive() {
        let api = super::from_value(
            "/economy/commands/buy",
            &json!({ "permissions": "none", "security": "invoker" }),
        );
        assert!(api.permissions_none);
        assert!(api.security_invoker);
    }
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
        api.permissions_none = obj
            .get("permissions")
            .and_then(Value::as_str)
            .is_some_and(|value| value.eq_ignore_ascii_case("NONE"));
        api.security_invoker = obj
            .get("security")
            .and_then(Value::as_str)
            .is_some_and(|value| value.eq_ignore_ascii_case("INVOKER"));
        return api;
    }
    // DEFINE-string fallback. Best-effort; STRUCTURE is the supported path.
    let text = def.as_str().unwrap_or_default();
    let up = text.to_ascii_uppercase();
    if let Some(at) = up.find(" FOR ") {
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

#[cfg(test)]
mod invoke_tests {
    use super::invoke;
    use serde_json::json;
    use surrealdb::Surreal;

    #[tokio::test]
    async fn invokes_defined_api_inside_the_callers_transaction() {
        let db = Surreal::new::<surrealdb::engine::local::Mem>(surrealdb::opt::Config::default())
            .await
            .expect("in-memory database should start");
        db.use_ns("distime")
            .use_db("distime")
            .await
            .expect("test namespace and database should be selected");
        db.query(
            r#"
            DEFINE API "/test/echo"
                FOR post
                PERMISSIONS NONE
                THEN {
                    {
                        status: 201,
                        headers: { "x-request-id": "req-123" },
                        body: {
                            "$distime": "reply",
                            "tx": "commit",
                            payload: $request.body,
                        }
                    }
                };
            DEFINE API "/test/rollback"
                FOR post
                PERMISSIONS NONE
                THEN {
                    {
                        status: 429,
                        body: {
                            "$distime": "deny",
                            "tx": "rollback",
                            message: "cooldown",
                        }
                    }
                };
            "#,
        )
        .await
        .expect("test API should be defined")
        .check()
        .expect("test API definition should succeed");

        let apis = super::inventory(&db)
            .await
            .expect("API inventory should read structured database metadata");
        let echo = apis
            .get("/test/echo")
            .expect("the echo API should be present in the inventory");
        assert!(echo.accepts_post());
        assert!(echo.permissions_none);
        let rollback = apis
            .get("/test/rollback")
            .expect("the rollback API should be present in the inventory");
        assert!(rollback.accepts_post());
        assert!(rollback.permissions_none);

        let transaction = db.clone().begin().await.expect("transaction should begin");
        let reply = invoke(&transaction, "/test/echo", json!({"message": "hello"}))
            .await
            .expect("defined API should be invoked");

        assert_eq!(reply.status, 201);
        assert_eq!(reply.request_id().as_deref(), Some("req-123"));
        assert_eq!(
            reply.body.into_json_value(),
            json!({
                "$distime": "reply",
                "tx": "commit",
                "payload": {"message": "hello"}
            })
        );

        transaction
            .commit()
            .await
            .expect("transaction should commit");

        let transaction = db
            .clone()
            .begin()
            .await
            .expect("second transaction should begin");
        let rejected = invoke(&transaction, "/test/rollback", json!({"attempt": 1}))
            .await
            .expect("non-2xx API response should remain an ordinary reply");
        assert_eq!(rejected.status, 429);
        assert_eq!(
            rejected.body.into_json_value(),
            json!({
                "$distime": "deny",
                "tx": "rollback",
                "message": "cooldown"
            })
        );
        transaction
            .cancel()
            .await
            .expect("the caller should own the rollback decision");
    }

    #[tokio::test]
    async fn rejects_non_absolute_and_network_paths_before_invocation() {
        let db = Surreal::new::<surrealdb::engine::local::Mem>(surrealdb::opt::Config::default())
            .await
            .expect("in-memory database should start");
        db.use_ns("distime")
            .use_db("distime")
            .await
            .expect("test namespace and database should be selected");
        let transaction = db.begin().await.expect("transaction should begin");

        assert!(invoke(&transaction, "test/echo", json!({})).await.is_err());
        assert!(
            invoke(&transaction, "//other/path", json!({}))
                .await
                .is_err()
        );

        transaction
            .cancel()
            .await
            .expect("transaction should cancel");
    }
}
