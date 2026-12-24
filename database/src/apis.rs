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
    pub path: PathBuf,
    pub source: String,
}

/// A declaration returned by a command or view feature source.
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
    pub api_definitions: Vec<crate::surql_scan::ApiDef>,
    pub declaration: Option<FeatureDeclaration>,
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
        .ok_or_else(|| format!("feature source '{}' has no usable identifier", path.display()))?;
    Ok((folder, id))
}

fn feature_api_path_allowed(folder: &str, path: &str) -> bool {
    let prefixes: &[&str] = match folder {
        "commands" => &["/commands/", "/autocomplete/"],
        "views" => &["/components/", "/modals/"],
        "events" => &["/events/"],
        "jobs" => &["/jobs/"],
        _ => return false,
    };
    prefixes.iter().any(|prefix| {
        path.strip_prefix(prefix)
            .is_some_and(|route| !route.is_empty() && !route.ends_with('/') && !route.contains("//"))
    })
}

fn feature_declaration(
    folder: &str,
    id: &str,
    path: &Path,
    source: &str,
    response: &mut surrealdb::Response,
) -> Result<Option<FeatureDeclaration>, String> {
    if !matches!(folder, "commands" | "views") {
        return Ok(None);
    }
    let expected_kind = if folder == "commands" {
        "command"
    } else {
        "view"
    };
    let statement_count = response.num_statements();
    let Some(last_statement) = statement_count.checked_sub(1) else {
        return Err(format!(
            "feature source '{}' did not return a declaration",
            path.display()
        ));
    };
    let value: surrealdb::types::Value = response
        .take(last_statement)
        .map_err(|error| {
            format!(
                "could not read the final declaration from '{}': {error}",
                path.display()
            )
        })?;
    let value = value.into_json_value();

    if value.get("$distime").and_then(Value::as_str) != Some("declaration") {
        return Err(format!(
            "feature source '{}' must end with RETURN fn::distime::declare::{expected_kind}("{id}", {{ ... }})",
            path.display()
        ));
    }
    let actual_kind = value.get("kind").and_then(Value::as_str).unwrap_or_default();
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

    // The source text is included in all errors above; keep this parameter in
    // the function contract so later declaration validation can add spans
    // without reading the file a second time.
    let _ = source;
    Ok(Some(FeatureDeclaration {
        kind: expected_kind.to_owned(),
        id: id.to_owned(),
        spec,
    }))
}

/// Install feature sources as one atomic database change.
///
/// Commands and views return their manifest payload through the final RETURN
/// statement. Events and jobs are API-only sources whose route metadata lives
/// on DEFINE API COMMENT. Every source is executed once, and the returned API
/// paths and declaration values are retained for the manifest resolver.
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

        if matches!(folder, "events" | "jobs") && definitions.is_empty() {
            return Err(format!(
                "feature source '{}' contains no DEFINE API statement",
                feature.path.display()
            ));
        }
        for definition in &definitions {
            if !feature_api_path_allowed(folder, &definition.path) {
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
            if let Some(previous) = api_paths.insert(definition.path.clone(), feature.path.clone()) {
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

        let declaration = feature_declaration(
            &folder,
            &id,
            &feature.path,
            &feature.source,
            &mut response,
        )?;

        applied.push(AppliedFeatureSource {
            path: feature.path.clone(),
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
    use super::{FeatureSource, apply_feature_sources, inventory};
    use std::path::PathBuf;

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
                        THEN {
                            { status: 200, body: { "$distime": "none", "tx": "commit" } }
                        }
                        PERMISSIONS NONE;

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
            .find_map(|source| source.declaration.as_ref())
            .filter(|declaration| declaration.kind == "command")
            .expect("the command source should return a declaration");
        assert_eq!(command.id, "hello");
        assert_eq!(command.spec["description"], "Say hello");

        let view = applied
            .iter()
            .filter_map(|source| source.declaration.as_ref())
            .find(|declaration| declaration.kind == "view")
            .expect("the view source should return a declaration");
        assert_eq!(view.id, "shop");
        assert_eq!(view.spec["type"], "container");

        let apis = inventory(&db)
            .await
            .expect("the installed API inventory should be readable");
        assert!(
            apis.contains_key("/commands/hello"),
            "the feature source should install its API definition"
        );
    }

    #[tokio::test]
    async fn validates_feature_folder_api_path_before_installation() {
        let db = database().await;
        let sources = vec![FeatureSource {
            path: PathBuf::from("commands/hello.surql"),
            source: r#"
                DEFINE API OVERWRITE "/components/hello"
                    FOR post
                    THEN {
                        { status: 200, body: { "$distime": "none", "tx": "commit" } }
                    }
                    PERMISSIONS NONE;
                RETURN fn::distime::declare::command("hello", {
                    description: "Say hello",
                    options: []
                });
            "#
            .to_owned(),
        }];

        let error = apply_feature_sources(&db, &sources)
            .await
            .expect_err("a command source must not own component routes");
        assert!(error.contains("/components/hello"));
        assert!(error.contains("commands"));

        let apis = inventory(&db)
            .await
            .expect("the API inventory should remain readable");
        assert!(!apis.contains_key("/components/hello"));
    }

    #[tokio::test]
    async fn event_sources_can_be_api_only_without_a_declaration_return() {
        let db = database().await;
        let sources = vec![FeatureSource {
            path: PathBuf::from("events/message_create.surql"),
            source: r#"
                DEFINE FUNCTION OVERWRITE fn::app::observe_message($ctx: object) {
                    RETURN NONE;
                };

                DEFINE API OVERWRITE "/events/message_create"
                    FOR post
                    THEN {
                        { status: 200, body: { "$distime": "none", "tx": "commit" } }
                    }
                    PERMISSIONS NONE;
            "#
            .to_owned(),
        }];

        let applied = apply_feature_sources(&db, &sources)
            .await
            .expect("event sources should not need command/view declarations");
        assert_eq!(applied.len(), 1);
        assert!(applied[0].declaration.is_none());
        assert_eq!(
            applied[0].api_definitions[0].path,
            "/events/message_create"
        );
    }
}
