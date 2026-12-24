//! The API resolver: declarations + database inventory → one route table.
//! This is the symbol table every other subsystem reads.

use crate::types::{CooldownDef, Defer, ParamSchema};
use database::{Connection, apis::ApiRef};
use diagnostics::{Error, Result};
use serde_json::{Map, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default)]
pub struct Policy {
    pub defer: Option<Defer>,
    pub cooldown: Option<CooldownDef>,
    pub limit: Option<u64>,
    pub ttl_secs: Option<i64>,
    pub params: HashMap<String, ParamSchema>,
}

#[derive(Clone, Debug)]
pub struct CommandRoute {
    pub system: String,
    /// None = render-only: no API, no transaction, no DB round-trip.
    pub api: Option<String>,
    pub render: Option<String>,
    pub pinned: Map<String, Value>,
    pub policy: Policy,
}

#[derive(Clone, Debug)]
pub struct EventRoute {
    pub system: String,
    pub name: String,
    pub api: String,
    pub ignore_bots: bool,
    pub channels: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct JobRoute {
    pub system: String,
    pub name: String,
    pub api: String,
    pub cron: Option<cron::Schedule>,
    pub params: HashMap<String, ParamSchema>,
}

#[derive(Clone, Debug, Default)]
pub struct RouteTable {
    pub commands: HashMap<String, CommandRoute>,
    pub components: HashMap<String, CommandRoute>,
    pub modals: HashMap<String, CommandRoute>,
    pub autocomplete: HashMap<String, String>,
    pub events: Vec<EventRoute>,
    pub jobs: HashMap<String, JobRoute>,
    pub intents: u64,
}

/// API paths are global to the single application: /<kind>/<route>.
pub fn convention(_application: &str, kind: &str, route: &str) -> String {
    format!("/{kind}/{route}")
}

fn json_files(dir: &Path, errors: &mut Vec<Error>) -> Vec<PathBuf> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            errors.push(Error::project(
                format!(
                    "could not read declaration directory '{}': {error}",
                    dir.display()
                ),
                "check that the directory is readable",
            ));
            return Vec::new();
        }
    };

    let mut files = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                errors.push(Error::project(
                    format!("could not read an entry in '{}': {error}", dir.display()),
                    "check the directory and filesystem permissions",
                ));
                continue;
            }
        };
        let path = entry.path();
        let is_json_file = entry
            .file_type()
            .map(|kind| kind.is_file())
            .unwrap_or(false)
            && path.extension().and_then(|extension| extension.to_str()) == Some("json");
        if is_json_file {
            files.push(path);
        }
    }
    files.sort();
    files
}

/// Discover route names from the existing Discord declaration transforms.
/// The returned kind is one of commands, components, modals or autocomplete;
/// execution itself is resolved separately against DEFINE API inventory.
fn declared_routes(
    root: &Path,
    errors: &mut Vec<Error>,
) -> Vec<(String, String, String, PathBuf, Option<String>)> {
    let mut system_dirs: Vec<(String, PathBuf)> = Vec::new();
    if ["commands", "views", "api"]
        .iter()
        .any(|directory| root.join(directory).is_dir())
    {
        system_dirs.push((
            crate::project::APPLICATION_NAME.to_owned(),
            root.to_path_buf(),
        ));
    }

    let mut declared = Vec::new();
    for (system, system_dir) in system_dirs {
        let assets = match crate::build::scan_assets(&system_dir, &system) {
            Ok(assets) => assets,
            Err(error) => {
                errors.push(error);
                continue;
            }
        };

        for path in json_files(&system_dir.join("commands"), errors) {
            let Some(name) = path.file_stem().and_then(|name| name.to_str()) else {
                errors.push(Error::project(
                    format!("command file '{}' has no UTF-8 name", path.display()),
                    "rename the command file using a UTF-8 name",
                ));
                continue;
            };
            let source = match std::fs::read_to_string(&path) {
                Ok(source) => source,
                Err(error) => {
                    errors.push(Error::project(
                        format!("could not read command file '{}': {error}", path.display()),
                        "check that the file is readable",
                    ));
                    continue;
                }
            };
            let file = path.to_string_lossy().into_owned();
            match crate::commands::transform_command(name, &file, &source, &system) {
                Ok(transformed) => {
                    declared.extend(transformed.routes.into_iter().map(|(route, metadata)| {
                        (
                            system.clone(),
                            "commands".to_owned(),
                            route,
                            path.clone(),
                            metadata.render,
                        )
                    }));
                    declared.extend(transformed.autocomplete.into_keys().map(|route| {
                        (
                            system.clone(),
                            "autocomplete".to_owned(),
                            route,
                            path.clone(),
                            None,
                        )
                    }));
                }
                Err(error) => errors.push(error),
            }
        }

        for path in json_files(&system_dir.join("views"), errors) {
            let Some(name) = path.file_stem().and_then(|name| name.to_str()) else {
                errors.push(Error::project(
                    format!("view file '{}' has no UTF-8 name", path.display()),
                    "rename the view file using a UTF-8 name",
                ));
                continue;
            };
            let source = match std::fs::read_to_string(&path) {
                Ok(source) => source,
                Err(error) => {
                    errors.push(Error::project(
                        format!("could not read view file '{}': {error}", path.display()),
                        "check that the file is readable",
                    ));
                    continue;
                }
            };
            let file = path.to_string_lossy().into_owned();
            match crate::views::transform_view(name, &file, &source, &system, &assets) {
                Ok(view) => {
                    declared.extend(view.component_routes.into_keys().map(|route| {
                        (
                            system.clone(),
                            "components".to_owned(),
                            route,
                            path.clone(),
                            None,
                        )
                    }));
                    if let Some((route, _)) = view.modal_route {
                        declared.push((
                            system.clone(),
                            "modals".to_owned(),
                            route,
                            path.clone(),
                            None,
                        ));
                    }
                }
                Err(error) => errors.push(error),
            }
        }
    }

    declared
}

/// Parse the only supported API shape: /<kind>/<route>.
fn parse_path(path: &str) -> Option<(&str, &str, &str)> {
    let path = path.strip_prefix('/')?;
    if path.starts_with('/') {
        return None;
    }
    let (kind, route) = path.split_once('/')?;
    if route.is_empty() || route.ends_with('/') || route.contains("//") {
        return None;
    }
    const KINDS: &[&str] = &[
        "commands",
        "components",
        "modals",
        "autocomplete",
        "events",
        "jobs",
    ];
    KINDS
        .contains(&kind)
        .then_some((crate::project::APPLICATION_NAME, kind, route))
}

struct Sources {
    /// API path → where it was defined, for spans.
    loc: HashMap<String, (PathBuf, usize, usize)>,
    errors: Vec<Error>,
}

fn api_path_issue(path: &str, source_kind: &str) -> Option<String> {
    let Some((_, kind, _)) = parse_path(path) else {
        return Some(format!(
            "API path '{path}' must use /<kind>/<route> without an application or system prefix"
        ));
    };
    (kind != source_kind).then(|| {
        format!(
            "API path '{path}' does not match its source folder api/{source_kind}/; expected /{source_kind}/<route>"
        )
    })
}

fn scan_sources(root: &Path) -> Sources {
    let mut src = Sources {
        loc: HashMap::new(),
        errors: Vec::new(),
    };
    let api_dir = root.join("api");
    let mut files = Vec::new();
    walk_surql(&api_dir, &mut files);

    for file in files {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let source_kind = file
            .strip_prefix(&api_dir)
            .ok()
            .and_then(|path| path.components().next())
            .and_then(|component| component.as_os_str().to_str());

        for def in database::surql_scan::api_definitions(&text) {
            let issue = match source_kind {
                Some(kind) => api_path_issue(&def.path, kind),
                None => Some(format!(
                    "API source '{}' must live under api/<kind>/",
                    file.display()
                )),
            };
            if let Some(message) = issue {
                src.errors.push(Error::source(
                    &file,
                    &text,
                    def.span,
                    message,
                    "put the definition under api/<kind>/ and use /<kind>/<route> with no app-name prefix",
                ));
            }
            if let Some((prev, _, _)) = src.loc.get(&def.path) {
                src.errors.push(Error::project(
                    format!(
                        "API '{}' is defined twice: {} and {}",
                        def.path,
                        prev.display(),
                        file.display()
                    ),
                    "one path, one definition — remove or rename one",
                ));
            }
            src.loc
                .insert(def.path, (file.clone(), def.span.0, def.span.1));
        }
    }
    src
}

fn walk_surql(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            walk_surql(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("surql") {
            out.push(p);
        }
    }
}

/// Legacy API COMMENT policy support. The feature-source pipeline passes
/// its cached source text to the companion function below.
fn policy_of(api: &ApiRef, file: &Path, span: (usize, usize)) -> Result<(Policy, Value)> {
    let source = read(file);
    policy_of_source(api, file, &source, span)
}

fn policy_of_source(
    api: &ApiRef,
    file: &Path,
    source: &str,
    span: (usize, usize),
) -> Result<(Policy, Value)> {
    let raw = match api.comment.as_deref().map(str::trim) {
        Some(s) if s.starts_with('{') => s,
        _ => return Ok((Policy::default(), Value::Null)),
    };
    let meta: Value = serde_json::from_str(raw).map_err(|error| {
        Error::source(
            file,
            source,
            span,
            format!("API COMMENT is not valid JSON: {error}"),
            "API COMMENT is either prose or a JSON policy object for interaction routes",
        )
    })?;
    let policy = policy_from_meta(&meta).map_err(|message| {
        Error::source(
            file,
            source,
            span,
            message,
            "check the JSON policy fields and their value types",
        )
    })?;
    Ok((policy, meta))
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// Every executable route is invoked with POST and must be private to the
/// in-process runtime. Keep this contract common across all Discord route kinds.
fn invocation_contract_issues(api: &ApiRef) -> Vec<&'static str> {
    let mut issues = Vec::new();
    if !api.accepts_post() {
        issues.push("must accept POST");
    }
    if !api.permissions_none {
        issues.push("must declare PERMISSIONS NONE");
    }
    issues
}

fn validate_invocation_contract(
    path: &str,
    api: &ApiRef,
    file: &Path,
    span: (usize, usize),
    errors: &mut Vec<Error>,
) -> bool {
    let source = read(file);
    validate_invocation_contract_source(path, api, file, &source, span, errors)
}

fn validate_invocation_contract_source(
    path: &str,
    api: &ApiRef,
    file: &Path,
    source: &str,
    span: (usize, usize),
    errors: &mut Vec<Error>,
) -> bool {
    let issues = invocation_contract_issues(api);
    if issues.is_empty() {
        return true;
    }

    for issue in issues {
        errors.push(Error::contract_source(
            file,
            source,
            span,
            format!("API '{path}' {issue}"),
            "Every Distime API route must use FOR post and PERMISSIONS NONE.",
        ));
    }
    false
}

fn parse_event_options(spec: &Value) -> std::result::Result<(bool, Vec<String>), String> {
    let Some(object) = spec.as_object() else {
        return Err("event declaration spec must be an object".into());
    };

    let ignore_bots = match object.get("ignore_bots") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err("ignore_bots must be a boolean".into()),
    };

    let mut channels = Vec::new();
    match object.get("channels") {
        None | Some(Value::Null) => {}
        Some(Value::Array(values)) => {
            for (index, value) in values.iter().enumerate() {
                let Some(channel) = value.as_str() else {
                    return Err(format!("channels[{index}] must be a string"));
                };
                let channel = channel.trim();
                if channel.is_empty() {
                    return Err(format!("channels[{index}] must not be empty"));
                }
                if !channels.iter().any(|existing: &String| existing == channel) {
                    channels.push(channel.to_owned());
                }
            }
        }
        Some(_) => return Err("channels must be an array of channel ID strings".into()),
    }

    Ok((ignore_bots, channels))
}

#[cfg(test)]
mod event_option_tests {
    use super::parse_event_options;
    use serde_json::json;

    #[test]
    fn typed_event_filters_validate_and_deduplicate_channels() {
        assert_eq!(
            parse_event_options(&json!({
                "ignore_bots": true,
                "channels": ["123", "456", "123"]
            }))
            .expect("valid event filters should parse"),
            (true, vec!["123".to_owned(), "456".to_owned()])
        );
        assert_eq!(
            parse_event_options(&json!({}))
                .expect("missing optional filters should use defaults"),
            (false, Vec::new())
        );
        assert_eq!(
            parse_event_options(&json!({"channels": null}))
                .expect("null optional filters should use defaults"),
            (false, Vec::new())
        );
        assert!(parse_event_options(&json!({"ignore_bots": "yes"})).is_err());
        assert!(parse_event_options(&json!({"channels": "123"})).is_err());
        assert!(parse_event_options(&json!({"channels": ["  "]})).is_err());
    }
}

/// Parse the policy subset shared by command, component, modal and API routes.
/// Event/job-specific COMMENT keys are left in the metadata object for their
/// respective resolvers.
fn policy_from_meta(meta: &Value) -> std::result::Result<Policy, String> {
    let Some(object) = meta.as_object() else {
        return if meta.is_null() {
            Ok(Policy::default())
        } else {
            Err("API policy COMMENT must contain a JSON object".into())
        };
    };

    let defer = match object.get("defer") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => Some(match value.as_str() {
            "ephemeral" => Defer::Ephemeral,
            "public" => Defer::Public,
            "update" => Defer::Update,
            _ => {
                return Err(format!(
                    "defer must be one of ephemeral, public, or update; got '{value}'"
                ));
            }
        }),
        Some(_) => return Err("defer must be a string".into()),
    };

    let cooldown = match object.get("cooldown") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let parsed: CooldownDef = serde_json::from_value(value.clone()).map_err(|error| {
                format!("cooldown must be an object with mode and positive time: {error}")
            })?;
            if parsed.time == 0 {
                return Err("cooldown time must be positive".into());
            }
            Some(parsed)
        }
    };

    let limit = match object.get("limit") {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_u64() {
            Some(value) if value > 0 => Some(value),
            _ => return Err("limit must be a positive integer".into()),
        },
    };

    let ttl_secs = match object.get("ttl").or_else(|| object.get("ttl_secs")) {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_i64() {
            Some(value) if value > 0 => Some(value),
            _ => return Err("ttl must be a positive number of seconds".into()),
        },
    };

    let mut params = HashMap::new();
    if let Some(value) = object.get("params") {
        let Some(values) = value.as_object() else {
            return Err("params must be an object of named parameter schemas".into());
        };
        for (name, value) in values {
            let Some(schema) = value.as_object() else {
                return Err(format!("param '{name}' must be an object"));
            };
            let schema = crate::parsers::parse_param_schema(schema)
                .map_err(|error| format!("param '{name}': {error}"))?;
            params.insert(name.clone(), schema);
        }
    }

    Ok(Policy {
        defer,
        cooldown,
        limit,
        ttl_secs,
        params,
    })
}

/// Resolve declarations and API definitions installed from the same cached
/// feature sources. Diagnostics use the exact SQL text executed by the installer.
pub async fn resolve_feature_sources(
    declarations: &crate::types::Routes,
    sources: &[database::apis::AppliedFeatureSource],
    project_root: &Path,
    db: &Connection,
) -> (RouteTable, Vec<Error>) {
    let mut table = RouteTable::default();
    let mut errors = Vec::new();
    let apis = match database::apis::inventory(db).await {
        Ok(apis) => apis,
        Err(error) => {
            return (
                table,
                vec![Error::internal(format!(
                    "could not read API inventory: {error}"
                ))],
            );
        }
    };

    let mut locations: HashMap<String, (usize, (usize, usize))> = HashMap::new();
    for (index, source) in sources.iter().enumerate() {
        for definition in &source.api_definitions {
            locations.insert(definition.path.clone(), (index, definition.span));
        }
    }
    let mut used_apis = std::collections::HashSet::new();

    for (route, metadata) in &declarations.commands {
        let expected = convention(crate::project::APPLICATION_NAME, "commands", route);
        let Some(api) = apis.get(&expected) else {
            if metadata.render.is_some() {
                let inserted = insert_declared(
                    &mut table,
                    "commands",
                    route.clone(),
                    CommandRoute {
                        system: crate::project::APPLICATION_NAME.to_owned(),
                        api: None,
                        render: metadata.render.clone(),
                        pinned: Map::new(),
                        policy: Policy::default(),
                    },
                );
                if !inserted {
                    errors.push(Error::project(
                        format!("duplicate command route '{expected}'"),
                        "Discord command and subcommand routes must be unique",
                    ));
                }
                continue;
            }
            errors.push(Error::api_resolution(
                format!("no API handler is defined at '{expected}'"),
                format!(
                    "Define API OVERWRITE \"{expected}\" FOR post PERMISSIONS NONE in the same commands feature source."
                ),
            ));
            continue;
        };
        let Some((source_index, span)) = locations.get(&expected).copied() else {
            errors.push(Error::api_resolution(
                format!("API '{expected}' was not declared by a feature source"),
                "keep the API definition in the command's .surql source file",
            ));
            continue;
        };
        let source = &sources[source_index];
        let file = project_root.join(&source.path);
        if !validate_invocation_contract_source(
            &expected,
            api,
            &file,
            &source.source,
            span,
            &mut errors,
        ) {
            continue;
        }
        let (policy, _) = match policy_of_source(api, &file, &source.source, span) {
            Ok(value) => value,
            Err(error) => {
                errors.push(error);
                continue;
            }
        };
        used_apis.insert(expected.clone());
        if !insert_declared(
            &mut table,
            "commands",
            route.clone(),
            CommandRoute {
                system: crate::project::APPLICATION_NAME.to_owned(),
                api: Some(expected.clone()),
                render: metadata.render.clone(),
                pinned: Map::new(),
                policy,
            },
        ) {
            errors.push(Error::project(
                format!("duplicate command route '{route}'"),
                "Discord command and subcommand routes must be unique",
            ));
        }
    }

    for id in declarations.components.keys() {
        let expected = convention(crate::project::APPLICATION_NAME, "components", id);
        resolve_interaction_route(
            &expected,
            "components",
            id,
            &apis,
            &locations,
            sources,
            project_root,
            &mut table,
            &mut used_apis,
            &mut errors,
        );
    }
    for id in declarations.modals.keys() {
        let expected = convention(crate::project::APPLICATION_NAME, "modals", id);
        resolve_interaction_route(
            &expected,
            "modals",
            id,
            &apis,
            &locations,
            sources,
            project_root,
            &mut table,
            &mut used_apis,
            &mut errors,
        );
    }

    for route in declarations.autocomplete.keys() {
        let expected = convention(crate::project::APPLICATION_NAME, "autocomplete", route);
        let Some(api) = apis.get(&expected) else {
            errors.push(Error::api_resolution(
                format!("no API handler is defined at '{expected}'"),
                format!(
                    "Define API OVERWRITE \"{expected}\" FOR post PERMISSIONS NONE in the command feature source."
                ),
            ));
            continue;
        };
        let Some((source_index, span)) = locations.get(&expected).copied() else {
            errors.push(Error::api_resolution(
                format!("API '{expected}' was not declared by a feature source"),
                "keep the autocomplete API in the command's .surql source file",
            ));
            continue;
        };
        let source = &sources[source_index];
        let file = project_root.join(&source.path);
        if !validate_invocation_contract_source(
            &expected,
            api,
            &file,
            &source.source,
            span,
            &mut errors,
        ) {
            continue;
        }
        used_apis.insert(expected.clone());
        if table
            .autocomplete
            .insert(route.clone(), expected.clone())
            .is_some()
        {
            errors.push(Error::project(
                format!("duplicate autocomplete route '{route}'"),
                "autocomplete routes must be unique",
            ));
        }
    }

    for source in sources {
        let declaration = &source.declaration;
        let kind = match declaration.kind.as_str() {
            "event" => "events",
            "job" => "jobs",
            _ => continue,
        };
        let expected = convention(crate::project::APPLICATION_NAME, kind, &declaration.id);
        let Some(api) = apis.get(&expected) else {
            errors.push(Error::api_resolution(
                format!("no API handler is defined at '{expected}'"),
                format!(
                    "Define API OVERWRITE \"{expected}\" FOR post PERMISSIONS NONE in the same {kind} feature source."
                ),
            ));
            continue;
        };
        let Some(definition) = source
            .api_definitions
            .iter()
            .find(|definition| definition.path == expected)
        else {
            errors.push(Error::api_resolution(
                format!("API '{expected}' is not in its owning feature source"),
                format!("define '{expected}' in '{}'", source.path.display()),
            ));
            continue;
        };
        let file = project_root.join(&source.path);
        if !validate_invocation_contract_source(
            &expected,
            api,
            &file,
            &source.source,
            definition.span,
            &mut errors,
        ) {
            continue;
        }

        if kind == "events" {
            let Some(bits) = crate::intents::event_intents(&declaration.id) else {
                errors.push(Error::source(
                    &file,
                    &source.source,
                    definition.span,
                    format!("unknown gateway event '{}'", declaration.id),
                    "use a Discord Gateway event name such as message_create",
                ));
                continue;
            };
            let (ignore_bots, channels) = match parse_event_options(&declaration.spec) {
                Ok(options) => options,
                Err(message) => {
                    errors.push(Error::source(
                        &file,
                        &source.source,
                        definition.span,
                        format!(
                            "event declaration '{}' is invalid: {message}",
                            declaration.id
                        ),
                        "use ignore_bots: bool and channels: array<distime_snowflake>",
                    ));
                    continue;
                }
            };
            table.intents |= bits;
            table.events.push(EventRoute {
                system: crate::project::APPLICATION_NAME.to_owned(),
                name: declaration.id.clone(),
                api: expected.clone(),
                ignore_bots,
                channels,
            });
        } else {
            match crate::parsers::parse_job_meta(
                &declaration.id,
                &declaration.spec,
                &file,
                &source.source,
                definition.span,
            ) {
                Ok((cron, params)) => {
                    if table.jobs.contains_key(&declaration.id) {
                        errors.push(Error::project(
                            format!("duplicate job declaration '{}'", declaration.id),
                            "job file names must be unique",
                        ));
                        continue;
                    }
                    table.jobs.insert(
                        declaration.id.clone(),
                        JobRoute {
                            system: crate::project::APPLICATION_NAME.to_owned(),
                            name: declaration.id.clone(),
                            api: expected.clone(),
                            cron,
                            params,
                        },
                    );
                }
                Err(error) => errors.push(error),
            }
        }
        used_apis.insert(expected);
    }

    for source in sources {
        for definition in &source.api_definitions {
            if !used_apis.contains(&definition.path) {
                errors.push(Error::source(
                    &project_root.join(&source.path),
                    &source.source,
                    definition.span,
                    format!("API '{}' has no matching route in its declaration", definition.path),
                    "add the matching command option, component/modal ID, event or job declaration, or remove the API",
                ));
            }
        }
    }

    (table, errors)
}

fn resolve_interaction_route(
    expected: &str,
    kind: &str,
    route: &str,
    apis: &HashMap<String, ApiRef>,
    locations: &HashMap<String, (usize, (usize, usize))>,
    sources: &[database::apis::AppliedFeatureSource],
    project_root: &Path,
    table: &mut RouteTable,
    used_apis: &mut std::collections::HashSet<String>,
    errors: &mut Vec<Error>,
) {
    let Some(api) = apis.get(expected) else {
        errors.push(Error::api_resolution(
            format!("no API handler is defined at '{expected}'"),
            format!("define API OVERWRITE \"{expected}\" FOR post PERMISSIONS NONE in its owning view source"),
        ));
        return;
    };
    let Some((source_index, span)) = locations.get(expected).copied() else {
        errors.push(Error::api_resolution(
            format!("API '{expected}' was not declared by a feature source"),
            "keep the component/modal API in its owning views/<name>.surql file",
        ));
        return;
    };
    let source = &sources[source_index];
    let file = project_root.join(&source.path);
    if !validate_invocation_contract_source(expected, api, &file, &source.source, span, errors) {
        return;
    }
    let (policy, _) = match policy_of_source(api, &file, &source.source, span) {
        Ok(value) => value,
        Err(error) => {
            errors.push(error);
            return;
        }
    };
    used_apis.insert(expected.to_owned());
    let inserted = insert_declared(
        table,
        kind,
        route.to_owned(),
        CommandRoute {
            system: crate::project::APPLICATION_NAME.to_owned(),
            api: Some(expected.to_owned()),
            render: None,
            pinned: Map::new(),
            policy,
        },
    );
    if !inserted {
        errors.push(Error::project(
            format!("duplicate {kind} route '{route}'"),
            "interactive IDs must be unique",
        ));
    }
}

pub async fn resolve(root: &Path, db: &Connection) -> (RouteTable, Vec<Error>) {
    let mut table = RouteTable::default();
    let mut errors = Vec::new();

    let apis = match database::apis::inventory(db).await {
        Ok(a) => a,
        Err(e) => {
            return (
                table,
                vec![Error::internal(format!(
                    "could not read API inventory: {e}"
                ))],
            );
        }
    };
    let sources = scan_sources(root);
    errors.extend(sources.errors);

    // 1. Reserved namespace.
    for path in apis.keys() {
        if path.starts_with("/distime/") && sources.loc.contains_key(path) {
            errors.push(Error::project(
                format!("'{path}' is in the reserved /distime/ namespace"),
                "the standard library owns /distime/*; pick another prefix",
            ));
        }
    }

    // 2. Declared kinds: commands, components, modals, autocomplete.
    //    `declared` comes from the existing JSON transforms, minus route harvesting.
    for (system, kind, route, span_file, render) in declared_routes(root, &mut errors) {
        let expected = convention(&system, &kind, &route);
        let Some(api) = apis.get(&expected) else {
            if kind == "commands" && render.is_some() {
                let inserted = insert_declared(
                    &mut table,
                    &kind,
                    route,
                    CommandRoute {
                        system,
                        api: None,
                        render,
                        pinned: Map::new(),
                        policy: Policy::default(),
                    },
                );
                if !inserted {
                    errors.push(Error::project(
                        format!("duplicate {kind} route '{expected}'"),
                        "Discord command names and route paths must be unique",
                    ));
                }
                continue;
            }
            errors.push(Error::api_resolution(
                format!("no API handler is defined at '{expected}'"),
                format!("Create api/{kind}/{route}.surql and define API OVERWRITE \"{expected}\" FOR post PERMISSIONS NONE."),
            ));
            continue;
        };
        let loc = sources.loc.get(&expected);
        let (file, span) = loc
            .map(|(f, o, l)| (f.clone(), (*o, *l)))
            .unwrap_or((span_file.clone(), (0, 0)));
        if !validate_invocation_contract(&expected, api, &file, span, &mut errors) {
            continue;
        }
        match policy_of(api, &file, span) {
            Ok((policy, _)) => {
                let duplicate = route.clone();
                let inserted = insert_declared(
                    &mut table,
                    &kind,
                    route,
                    CommandRoute {
                        system,
                        api: Some(expected),
                        render,
                        pinned: Map::new(),
                        policy,
                    },
                );
                if !inserted {
                    errors.push(Error::project(
                        format!("duplicate {kind} route '{duplicate}'"),
                        "Discord command names, component IDs, modal IDs and autocomplete routes must be unique",
                    ));
                }
            }
            Err(e) => errors.push(e),
        }
    }

    // 3. Discovered kinds: events and jobs come from the database, not JSON.
    for (path, api) in &apis {
        let Some((system, kind, rest)) = parse_path(path) else {
            continue;
        };
        if !sources.loc.contains_key(path) {
            continue;
        } // std or external
        let (file, off, len) = &sources.loc[path];
        let span = (*off, *len);
        match kind {
            "events" => {
                let Some(bits) = crate::intents::event_intents(rest) else {
                    errors.push(Error::source(
                        file,
                        &read(file),
                        span,
                        format!("unknown gateway event '{rest}'"),
                        "the path segment must be a Discord event name, e.g. message_create",
                    ));
                    continue;
                };
                if !validate_invocation_contract(path, api, file, span, &mut errors) {
                    continue;
                }
                table.intents |= bits;
                let (_, meta) = match policy_of(api, file, span) {
                    Ok(value) => value,
                    Err(error) => {
                        errors.push(error);
                        continue;
                    }
                };
                let (ignore_bots, channels) = match parse_event_options(&meta) {
                    Ok(options) => options,
                    Err(message) => {
                        errors.push(Error::source(
                            file,
                            &read(file),
                            span,
                            format!("event API '{path}' has invalid COMMENT metadata: {message}"),
                            "use boolean ignore_bots and an array of non-empty channel ID strings",
                        ));
                        continue;
                    }
                };
                table.events.push(EventRoute {
                    system: system.to_owned(),
                    name: rest.to_owned(),
                    api: path.clone(),
                    ignore_bots,
                    channels,
                });
            }
            "jobs" => {
                if !validate_invocation_contract(path, api, file, span, &mut errors) {
                    continue;
                }
                let (_, meta) = match policy_of(api, file, span) {
                    Ok(v) => v,
                    Err(e) => {
                        errors.push(e);
                        continue;
                    }
                };
                match crate::parsers::parse_job_meta(rest, &meta, file, &read(file), span) {
                    Ok(job) => {
                        // The scheduler already carries the owning system separately.
                        // Keep the route-table key local so scheduling APIs, persisted
                        // instances, and worker lookup all use the declared job name.
                        table.jobs.insert(
                            rest.to_owned(),
                            JobRoute {
                                system: system.to_owned(),
                                name: rest.to_owned(),
                                api: path.clone(),
                                cron: job.0,
                                params: job.1,
                            },
                        );
                    }
                    Err(e) => errors.push(e),
                }
            }
            _ => {}
        }
    }

    (table, errors)
}

/// Insert a declaration into the route table selected by its source kind.
/// Autocomplete has no route policy of its own; it maps directly to the API.
#[cfg(test)]
mod invocation_contract_tests {
    use super::invocation_contract_issues;
    use database::apis::ApiRef;

    #[test]
    fn executable_api_routes_require_post_and_private_permissions() {
        let api = ApiRef {
            methods: vec!["get".into()],
            permissions_none: false,
            ..Default::default()
        };
        assert_eq!(
            invocation_contract_issues(&api),
            vec!["must accept POST", "must declare PERMISSIONS NONE"]
        );

        let post_without_private_permissions = ApiRef {
            methods: vec!["post".into()],
            permissions_none: false,
            ..Default::default()
        };
        assert_eq!(
            invocation_contract_issues(&post_without_private_permissions),
            vec!["must declare PERMISSIONS NONE"]
        );

        let private_post = ApiRef {
            methods: vec!["post".into()],
            permissions_none: true,
            ..Default::default()
        };
        assert!(invocation_contract_issues(&private_post).is_empty());

        let private_any = ApiRef {
            methods: vec!["any".into()],
            permissions_none: true,
            ..Default::default()
        };
        assert!(invocation_contract_issues(&private_any).is_empty());
    }
}

fn insert_declared(
    table: &mut RouteTable,
    kind: &str,
    route: String,
    declaration: CommandRoute,
) -> bool {
    match kind {
        "commands" => table.commands.insert(route, declaration).is_none(),
        "components" => table.components.insert(route, declaration).is_none(),
        "modals" => table.modals.insert(route, declaration).is_none(),
        "autocomplete" => match declaration.api {
            Some(api) => table.autocomplete.insert(route, api).is_none(),
            None => false,
        },
        _ => false,
    }
}

#[cfg(test)]
mod api_path_tests {
    use super::parse_path;

    #[test]
    fn api_paths_are_rooted_at_the_route_kind() {
        assert_eq!(
            parse_path("/autocomplete/something"),
            Some(("app", "autocomplete", "something"))
        );
        assert_eq!(
            parse_path("/jobs/daily-report"),
            Some(("app", "jobs", "daily-report"))
        );
        assert_eq!(
            parse_path("/events/message_create"),
            Some(("app", "events", "message_create"))
        );
        assert_eq!(parse_path("//jobs/daily-report"), None);
        assert_eq!(parse_path("/jobs/daily-report/"), None);
    }

    #[test]
    fn application_and_system_prefixes_are_not_route_segments() {
        assert_eq!(parse_path("/guild/autocomplete/something"), None);
        assert_eq!(parse_path("/app/jobs/daily-report"), None);
    }
}

#[cfg(test)]
mod api_source_path_tests {
    use super::api_path_issue;

    #[test]
    fn api_paths_match_their_source_folder_without_application_prefixes() {
        assert_eq!(api_path_issue("/jobs/daily-report", "jobs"), None);
        assert_eq!(api_path_issue("/events/message_create", "events"), None);
        assert!(
            api_path_issue("/guild/jobs/daily-report", "jobs")
                .is_some_and(|message| message.contains("without an application or system prefix"))
        );
        assert!(
            api_path_issue("/events/message_create", "jobs")
                .is_some_and(|message| message.contains("does not match its source folder"))
        );
    }
}
