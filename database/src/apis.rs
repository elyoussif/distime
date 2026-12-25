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

/// Install the application's API definitions into its one database.
pub async fn apply_project_sources(db: &Connection, project_root: &Path) -> Result<(), String> {
    let api_dir = project_root.join("api");
    let mut files = Vec::new();
    collect_api_files(&api_dir, &mut files)?;

    for file in files {
        let source = fs::read_to_string(&file)
            .map_err(|error| format!("could not read API source '{}': {error}", file.display()))?;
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
            .ok_or_else(|| {
                format!(
                    "API source '{}' must live under api/<kind>/",
                    file.display()
                )
            })?;
        let expected_prefix = format!("/{kind}/");

        for definition in &definitions {
            if !definition.path.starts_with(&expected_prefix) {
                return Err(format!(
                    "API '{}' in '{}' must use the route prefix '{expected_prefix}'",
                    definition.path,
                    file.display()
                ));
            }
            if !definition.overwrite {
                return Err(format!(
                    "API '{}' in '{}' must use DEFINE API OVERWRITE for idempotent installation",
                    definition.path,
                    file.display()
                ));
            }
        }

        db.query(&source)
            .await
            .map_err(|error| format!("API source '{}' transport failed: {error}", file.display()))?
            .check()
            .map_err(|error| format!("API source '{}' failed: {error}", file.display()))?;
    }
    Ok(())
}

/// A self-contained feature source, relative to the application root.
#[derive(Clone, Debug)]
pub struct FeatureSource {
    /// Path relative to the application root, e.g. commands/buy.surql.
    pub path: PathBuf,
    /// Exact source text; retain and reuse it for validation and installation.
    pub source: String,
}

/// Read each feature source once in deterministic path order.
pub fn collect_feature_sources(project_root: &Path) -> Result<Vec<FeatureSource>, String> {
    let mut files = Vec::new();
    for folder in ["commands", "views", "events", "jobs"] {
        collect_feature_files(&project_root.join(folder), &mut files)?;
    }
    files.sort();

    files
        .into_iter()
        .map(|file| {
            let relative = file
                .strip_prefix(project_root)
                .map_err(|error| {
                    format!(
                        "could not relativize feature source '{}': {error}",
                        file.display()
                    )
                })?
                .to_path_buf();
            let source = fs::read_to_string(&file).map_err(|error| {
                format!(
                    "could not read feature source '{}': {error}",
                    file.display()
                )
            })?;
            Ok(FeatureSource {
                path: relative,
                source,
            })
        })
        .collect()
}

fn collect_feature_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "could not read feature directory '{}': {error}",
                dir.display()
            ));
        }
    };
    for entry in entries {
        let entry = entry
            .map_err(|error| format!("could not read an entry in '{}': {error}", dir.display()))?;
        let path = entry.path();
        if path.is_dir() {
            collect_feature_files(&path, out)?;
        } else if path.extension().and_then(|extension| extension.to_str()) == Some("surql") {
            out.push(path);
        }
    }
    Ok(())
}

/// A declaration returned by a command, view, event, or job feature source.
#[derive(Clone, Debug)]
pub struct FeatureDeclaration {
    pub kind: String,
    pub id: String,
    pub spec: Value,
}

/// The result of installing one feature source into the project database.
#[derive(Clone, Debug)]
pub struct AppliedFeatureSource {
    pub path: PathBuf,
    /// Exact query text retained for source spans and diagnostics.
    pub source: String,
    pub api_definitions: Vec<crate::surql_scan::ApiDef>,
    pub declaration: FeatureDeclaration,
}

fn feature_identity(path: &Path) -> Result<(&str, &str), String> {
    let mut components = path.components();
    let folder = components
        .next()
        .and_then(|component| component.as_os_str().to_str())
        .ok_or_else(|| format!("feature source '{}' has no resource folder", path.display()))?;
    let file = components
        .next()
        .and_then(|component| component.as_os_str().to_str())
        .ok_or_else(|| format!("feature source '{}' has no file name", path.display()))?;
    if components.next().is_some() {
        return Err(format!(
            "feature source '{}' must be a direct child of commands/, views/, events/, or jobs/",
            path.display()
        ));
    }
    if !matches!(folder, "commands" | "views" | "events" | "jobs") {
        return Err(format!(
            "feature source '{}' must live under commands/, views/, events/, or jobs/",
            path.display()
        ));
    }
    if path.extension().and_then(|extension| extension.to_str()) != Some("surql") {
        return Err(format!(
            "feature source '{}' must use the .surql extension",
            path.display()
        ));
    }
    let id = Path::new(file)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .ok_or_else(|| {
            format!(
                "feature source '{}' has no usable identifier",
                path.display()
            )
        })?;
    let valid_identifier = id.len() <= 32
        && id.chars().all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || matches!(character, '_' | '-')
        });
    if !valid_identifier {
        return Err(format!(
            "feature source '{}' has an invalid identifier '{id}'; use up to 32 lowercase letters, numbers, '_' or '-'",
            path.display()
        ));
    }
    Ok((folder, id))
}

fn feature_api_path_allowed(folder: &str, id: &str, path: &str) -> bool {
    let valid_route = |prefix: &str| {
        path.strip_prefix(prefix).is_some_and(|route| {
            !route.is_empty() && !route.ends_with('/') && !route.contains("//")
        })
    };

    match folder {
        "commands" => {
            let command_prefix = format!("/commands/{id}");
            let autocomplete_prefix = format!("/autocomplete/{id}/");
            (path == command_prefix.as_str()
                || path
                    .strip_prefix(command_prefix.as_str())
                    .is_some_and(|route| {
                        route.starts_with('/') && !route.contains("//") && !route.ends_with('/')
                    }))
                || valid_route(autocomplete_prefix.as_str())
        }
        "views" => valid_route("/components/") || valid_route("/modals/"),
        "events" => valid_route("/events/"),
        "jobs" => valid_route("/jobs/"),
        _ => false,
    }
}

fn feature_declaration(
    folder: &str,
    id: &str,
    path: &Path,
    returned: surrealdb::types::Value,
) -> Result<FeatureDeclaration, String> {
    let expected_kind = match folder {
        "commands" => "command",
        "views" => "view",
        "events" => "event",
        "jobs" => "job",
        _ => return Err(format!("unsupported feature folder '{folder}'")),
    };

    let value = returned.into_json_value();

    if value.get("$distime").and_then(Value::as_str) != Some("declaration") {
        return Err(format!(
            "feature source '{}' must end with RETURN fn::distime::declare::{expected_kind}(\"{id}\", {{ ... }})",
            path.display()
        ));
    }
    let actual_kind = value
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if actual_kind != expected_kind {
        return Err(format!(
            "feature source '{}' returned a '{actual_kind}' declaration; expected '{expected_kind}'",
            path.display()
        ));
    }
    let actual_id = value.get("id").and_then(Value::as_str).unwrap_or_default();
    if actual_id != id {
        return Err(format!(
            "feature source '{}' declares id '{actual_id}', but its file name declares '{id}'",
            path.display()
        ));
    }
    let spec = value.get("spec").cloned().ok_or_else(|| {
        format!(
            "feature source '{}' returned a declaration without a spec object",
            path.display()
        )
    })?;
    if !spec.is_object() {
        return Err(format!(
            "feature source '{}' returned a non-object declaration spec",
            path.display()
        ));
    }

    Ok(FeatureDeclaration {
        kind: expected_kind.to_owned(),
        id: id.to_owned(),
        spec,
    })
}

/// Install feature sources as one atomic database change.
///
/// Every feature source returns one tagged declaration through its final
/// RETURN statement. API comments remain documentation only; event filters
/// and job schedules/parameters are part of their returned declarations.
pub async fn apply_feature_sources(
    db: &Connection,
    sources: &[FeatureSource],
) -> Result<Vec<AppliedFeatureSource>, String> {
    let mut ordered: Vec<&FeatureSource> = sources.iter().collect();
    ordered.sort_by(|left, right| left.path.cmp(&right.path));

    let mut prepared = Vec::with_capacity(ordered.len());
    let mut api_paths: HashMap<String, PathBuf> = HashMap::new();

    for feature in ordered {
        let (folder, id) = feature_identity(&feature.path)?;
        let definitions = crate::surql_scan::api_definitions(&feature.source);

        if matches!(folder, "events" | "jobs") {
            let expected_path = format!("/{folder}/{id}");
            if definitions.len() != 1
                || definitions
                    .first()
                    .map(|definition| definition.path.as_str())
                    != Some(expected_path.as_str())
            {
                return Err(format!(
                    "feature source '{}' must define exactly one API at '{expected_path}'",
                    feature.path.display()
                ));
            }
        }
        for definition in &definitions {
            if !feature_api_path_allowed(folder, id, &definition.path) {
                return Err(format!(
                    "API '{}' in '{}' does not match the feature folder '{folder}/'",
                    definition.path,
                    feature.path.display()
                ));
            }
            if !definition.overwrite {
                return Err(format!(
                    "API '{}' in '{}' must use DEFINE API OVERWRITE for idempotent installation",
                    definition.path,
                    feature.path.display()
                ));
            }
            if let Some(previous) = api_paths.insert(definition.path.clone(), feature.path.clone())
            {
                return Err(format!(
                    "API '{}' is declared in both '{}' and '{}'",
                    definition.path,
                    previous.display(),
                    feature.path.display()
                ));
            }
        }

        prepared.push((feature, folder.to_owned(), id.to_owned(), definitions));
    }

    let transaction = db
        .clone()
        .begin()
        .await
        .map_err(|error| format!("could not begin feature-source installation: {error}"))?;
    let mut applied = Vec::with_capacity(prepared.len());

    for (feature, folder, id, definitions) in prepared {
        let mut response = transaction
            .query(&feature.source)
            .await
            .map_err(|error| {
                format!(
                    "feature source '{}' transport failed: {error}",
                    feature.path.display()
                )
            })?
            .check()
            .map_err(|error| {
                format!(
                    "feature source '{}' failed: {error}",
                    feature.path.display()
                )
            })?;

        let Some(last_statement) = response.num_statements().checked_sub(1) else {
            return Err(format!(
                "feature source '{}' did not return a declaration",
                feature.path.display()
            ));
        };
        let returned: surrealdb::types::Value = response.take(last_statement).map_err(|error| {
            format!(
                "could not read the final declaration from '{}': {error}",
                feature.path.display()
            )
        })?;
        let declaration = feature_declaration(&folder, &id, &feature.path, returned)?;

        applied.push(AppliedFeatureSource {
            path: feature.path.clone(),
            source: feature.source.clone(),
            api_definitions: definitions,
            declaration,
        });
    }

    transaction
        .commit()
        .await
        .map_err(|error| format!("could not commit feature-source installation: {error}"))?;

    Ok(applied)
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

#[cfg(test)]
mod feature_source_tests {
    use super::{FeatureSource, apply_feature_sources, collect_feature_sources, inventory};
    use std::{fs, path::PathBuf, time::SystemTime};

    async fn database() -> crate::Connection {
        let db = crate::connect_memory()
            .await
            .expect("in-memory database should start");
        crate::stdlib::bootstrap(&db)
            .await
            .expect("the standard library should install");
        db
    }

    #[tokio::test]
    async fn installs_command_and_view_sources_and_returns_declarations() {
        let db = database().await;
        let sources = vec![
            FeatureSource {
                path: PathBuf::from("views/shop.surql"),
                source: r#"
                    RETURN fn::distime::declare::view("shop", {
                        type: "container",
                        components: []
                    });
                "#
                .to_owned(),
            },
            FeatureSource {
                path: PathBuf::from("commands/hello.surql"),
                source: r#"
                    DEFINE FUNCTION OVERWRITE fn::app::greet() -> string {
                        RETURN "Hello from a feature source";
                    };

                    DEFINE API OVERWRITE "/commands/hello"
                        FOR post
                        PERMISSIONS NONE
                        THEN {
                            { status: 200, body: { "$distime": "none", "tx": "commit" } };
                        };

                    RETURN fn::distime::declare::command("hello", {
                        description: "Say hello",
                        options: []
                    });
                "#
                .to_owned(),
            },
        ];

        let applied = apply_feature_sources(&db, &sources)
            .await
            .expect("feature source installation should succeed");
        assert_eq!(applied.len(), 2);

        let command = applied
            .iter()
            .map(|source| &source.declaration)
            .find(|declaration| declaration.kind == "command")
            .expect("the command source should return a declaration");
        assert_eq!(command.id, "hello");
        assert_eq!(command.spec["description"], "Say hello");

        let view = applied
            .iter()
            .map(|source| &source.declaration)
            .find(|declaration| declaration.kind == "view")
            .expect("the view source should return a declaration");
        assert_eq!(view.id, "shop");
        assert_eq!(view.spec["type"], "container");

        let apis = inventory(&db)
            .await
            .expect("the installed API inventory should be readable");
        assert!(apis.contains_key("/commands/hello"));
    }

    #[tokio::test]
    async fn command_sources_cannot_define_another_commands_api_path() {
        let db = database().await;
        let source = FeatureSource {
            path: PathBuf::from("commands/hello.surql"),
            source: r#"
                DEFINE API OVERWRITE "/commands/another-command"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        { status: 200, body: { "$distime": "none", "tx": "commit" } };
                    };
                RETURN fn::distime::declare::command("hello", {
                    description: "Say hello",
                    options: []
                });
            "#
            .to_owned(),
        };

        let error = apply_feature_sources(&db, &[source])
            .await
            .expect_err("a command source must only define its own route family");
        assert!(error.contains("/commands/another-command"));
        assert!(error.contains("commands/hello.surql"));

        let apis = inventory(&db)
            .await
            .expect("API inventory should remain readable");
        assert!(!apis.contains_key("/commands/another-command"));
    }

    #[tokio::test]
    async fn event_and_job_sources_return_typed_declarations_without_comment_metadata() {
        let db = database().await;
        let sources = vec![
            FeatureSource {
                path: PathBuf::from("events/message_create.surql"),
                source: r#"
                    DEFINE API OVERWRITE "/events/message_create"
                        FOR post
                        PERMISSIONS NONE
                        THEN {
                            { status: 200, body: { "$distime": "none", "tx": "commit" } };
                        };

                    RETURN fn::distime::declare::event("message_create", {
                        ignore_bots: true,
                        channels: ["12345678901234567"]
                    });
                "#
                .to_owned(),
            },
            FeatureSource {
                path: PathBuf::from("jobs/refresh_prices.surql"),
                source: r#"
                    DEFINE API OVERWRITE "/jobs/refresh_prices"
                        FOR post
                        PERMISSIONS NONE
                        THEN {
                            { status: 200, body: { "$distime": "none", "tx": "commit" } };
                        };

                    RETURN fn::distime::declare::job("refresh_prices", {
                        cron: "*/5 * * * *",
                        params: {
                            market: { type: "string", default: "general" }
                        }
                    });
                "#
                .to_owned(),
            },
        ];

        let applied = apply_feature_sources(&db, &sources)
            .await
            .expect("event and job declarations should install");
        assert_eq!(applied.len(), 2);

        let event = applied
            .iter()
            .map(|source| &source.declaration)
            .find(|declaration| declaration.kind == "event")
            .expect("event declaration should be retained");
        assert_eq!(event.id, "message_create");
        assert!(event.spec["ignore_bots"].as_bool().unwrap_or(false));
        assert_eq!(event.spec["channels"][0], "12345678901234567");

        let job = applied
            .iter()
            .map(|source| &source.declaration)
            .find(|declaration| declaration.kind == "job")
            .expect("job declaration should be retained");
        assert_eq!(job.id, "refresh_prices");
        assert_eq!(job.spec["cron"], "*/5 * * * *");
        assert_eq!(job.spec["params"]["market"]["type"], "string");

        let apis = inventory(&db)
            .await
            .expect("API inventory should be readable");
        assert!(apis.contains_key("/events/message_create"));
        assert!(apis.contains_key("/jobs/refresh_prices"));
    }

    #[tokio::test]
    async fn event_and_job_sources_must_own_their_single_conventional_route() {
        let db = database().await;
        let invalid_event = FeatureSource {
            path: PathBuf::from("events/message_create.surql"),
            source: r#"
                DEFINE API OVERWRITE "/events/message_update"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        { status: 200, body: { "$distime": "none", "tx": "commit" } };
                    };
                RETURN fn::distime::declare::event("message_create", {
                    ignore_bots: false,
                    channels: []
                });
            "#
            .to_owned(),
        };
        let error = apply_feature_sources(&db, &[invalid_event])
            .await
            .expect_err("event must own its conventional route");
        assert!(error.contains("/events/message_create"));
        assert!(error.contains("exactly one API"));
    }

    #[tokio::test]
    async fn event_filters_are_checked_by_the_declared_surql_type() {
        let db = database().await;
        let invalid = FeatureSource {
            path: PathBuf::from("events/message_create.surql"),
            source: r#"
                DEFINE API OVERWRITE "/events/message_create"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        { status: 200, body: { "$distime": "none", "tx": "commit" } };
                    };
                RETURN fn::distime::declare::event("message_create", {
                    ignore_bots: false,
                    channels: ["not-a-snowflake"]
                });
            "#
            .to_owned(),
        };
        let error = apply_feature_sources(&db, &[invalid])
            .await
            .expect_err("invalid channel IDs must be rejected by the event type");
        assert!(error.contains("failed"));
        let apis = inventory(&db)
            .await
            .expect("API inventory should remain readable");
        assert!(!apis.contains_key("/events/message_create"));
    }

    #[tokio::test]
    async fn reads_feature_sources_once_in_sorted_order_and_rejects_nested_layout() {
        let nonce = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("distime-features-{nonce}"));
        fs::create_dir_all(root.join("commands")).expect("commands directory should be created");
        fs::create_dir_all(root.join("views/nested"))
            .expect("nested views directory should be created");
        fs::write(root.join("commands/z.surql"), "RETURN 2;").expect("z source should be written");
        fs::write(root.join("commands/a.surql"), "RETURN 1;").expect("a source should be written");
        fs::write(root.join("views/nested/b.surql"), "RETURN 3;")
            .expect("nested source should be written");

        let sources = collect_feature_sources(&root).expect("sources should be read");
        assert_eq!(sources.len(), 3);
        assert_eq!(sources[0].path, PathBuf::from("commands/a.surql"));
        assert_eq!(sources[0].source, "RETURN 1;");
        assert_eq!(sources[1].path, PathBuf::from("commands/z.surql"));
        assert_eq!(sources[2].path, PathBuf::from("views/nested/b.surql"));

        let db = database().await;
        let error = apply_feature_sources(&db, &sources)
            .await
            .expect_err("nested resource sources are unsupported");
        assert!(error.contains("direct child"));
        fs::remove_dir_all(&root).expect("temporary sources should be removed");
    }
}
