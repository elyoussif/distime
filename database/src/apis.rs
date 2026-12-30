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
    pub body: Value,
}

impl Reply {
    /// Distime uses this optional header to correlate an API invocation with
    /// runtime diagnostics. Header names are matched case-insensitively.
    pub fn request_id(&self) -> Option<String> {
        self.headers
            .iter()
            .find(|(name, _)| {
                name.eq_ignore_ascii_case("x-request-id")
                    || name.eq_ignore_ascii_case("x-surreal-request-id")
            })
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
    body: Value,
    context: Value,
) -> Result<Reply, String> {
    if !path.starts_with('/') || path.starts_with("//") {
        return Err(format!(
            "API path must be an absolute database-local path, got '{path}'"
        ));
    }

    // Use SurrealDB's native ApiRequest fields. Context is not wrapped into
    // the body: handlers read $request.body and $request.context, while typed
    // route segments populate $request.params.
    let mut response = transaction
        .query("RETURN api::invoke($path, { method: 'post', body: $body, context: $context })")
        .bind(("path", path.to_owned()))
        .bind(("body", body))
        .bind(("context", context))
        .await
        .map_err(|error| format!("could not invoke API '{path}': {error}"))?
        .check()
        .map_err(|error| format!("could not invoke API '{path}': {error}"))?;

    let returned: surrealdb::types::Value = response
        .take(0)
        .map_err(|error| format!("could not decode API response for '{path}': {error}"))?;
    let result = returned.into_json_value();
    let status = result
        .get("status")
        .and_then(Value::as_u64)
        .and_then(|value| u16::try_from(value).ok())
        .ok_or_else(|| format!("API '{path}' returned a response without a valid status"))?;
    let headers = result
        .get("headers")
        .and_then(Value::as_object)
        .map(|headers| {
            headers
                .iter()
                .filter_map(|(name, value)| {
                    value.as_str().map(|value| (name.clone(), value.to_owned()))
                })
                .collect()
        })
        .unwrap_or_default();

    Ok(Reply {
        status,
        headers,
        body: result.get("body").cloned().unwrap_or(Value::Null),
    })
}

/// Validate an application-wide Distime identifier.
///
/// IDs are exactly three Unicode scalar values. They are not byte lengths or
/// grapheme-cluster counts. Characters that would alter the one-segment API
/// route or the component custom-ID delimiter are reserved.
pub fn validate_identifier(id: &str) -> Result<(), String> {
    let count = id.chars().count();
    if count != 3 {
        return Err(format!(
            "identifier '{id}' contains {count} Unicode scalar values; exactly 3 are required"
        ));
    }
    if id.chars().any(|character| {
        character.is_control() || matches!(character, '/' | ':' | '?' | '#' | '{' | '}')
    }) {
        return Err(format!(
            "identifier '{id}' contains a reserved character; control characters, '/', ':', '?', '#', '{{', and '}}' are not allowed"
        ));
    }
    Ok(())
}

/// The type of one parameter captured from a typed DEFINE API path segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApiPathParamType {
    String,
    Int,
    Float,
    Bool,
}

/// A named, typed parameter in an API path template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiPathParam {
    pub name: String,
    pub kind: ApiPathParamType,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ApiPathSegment {
    Static(String),
    Parameter(ApiPathParam),
}

/// A parsed Distime API path. The first segment is always the feature's
/// three-scalar identity; any later typed segments are the handler inputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiPathTemplate {
    pub id: String,
    pub params: Vec<ApiPathParam>,
    segments: Vec<ApiPathSegment>,
}

/// Parse and validate a Distime API route template.
///
/// Examples: `/buy`, `/cmd/:what<string>/:when<string>`,
/// `/job/:page<int>`. Static suffix segments are allowed, but the first
/// segment is always the globally unique three-scalar Distime ID.
pub fn parse_api_path(path: &str) -> Result<ApiPathTemplate, String> {
    let Some(relative) = path.strip_prefix('/') else {
        return Err("API path must start with '/'".into());
    };
    if relative.is_empty()
        || path.starts_with("//")
        || path
            .chars()
            .any(|character| matches!(character, '?' | '#' | '%'))
    {
        return Err("API path must be a non-empty database-local path without query, fragment, or encoded segments".into());
    }

    let raw_segments: Vec<&str> = relative.split('/').collect();
    if raw_segments.iter().any(|segment| segment.is_empty()) {
        return Err("API path cannot contain empty segments".into());
    }

    let id = raw_segments[0];
    validate_identifier(id)?;

    let mut params = Vec::new();
    let mut segments = vec![ApiPathSegment::Static(id.to_owned())];
    let mut names = std::collections::HashSet::new();

    for raw in raw_segments.iter().skip(1) {
        if let Some(parameter) = raw.strip_prefix(':') {
            let Some(open) = parameter.find('<') else {
                return Err(format!(
                    "route parameter '{raw}' must include an explicit type such as :what<string>"
                ));
            };
            if !parameter.ends_with('>')
                || parameter[open + 1..parameter.len() - 1]
                    .chars()
                    .any(|character| matches!(character, '<' | '>'))
            {
                return Err(format!("route parameter '{raw}' has malformed type syntax"));
            }
            let name = &parameter[..open];
            let type_name = &parameter[open + 1..parameter.len() - 1];
            let mut chars = name.chars();
            let valid_name = chars
                .next()
                .is_some_and(|first| first.is_ascii_lowercase() || first == '_')
                && chars.all(|character| {
                    character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
                });
            if !valid_name {
                return Err(format!(
                    "route parameter name '{name}' must use lowercase ASCII letters, digits, and underscores"
                ));
            }
            if !names.insert(name.to_owned()) {
                return Err(format!(
                    "route parameter '{name}' is declared more than once"
                ));
            }
            let kind = match type_name {
                "string" => ApiPathParamType::String,
                "int" => ApiPathParamType::Int,
                "float" => ApiPathParamType::Float,
                "bool" => ApiPathParamType::Bool,
                _ => {
                    return Err(format!(
                        "route parameter '{name}' uses unsupported type '{type_name}'"
                    ));
                }
            };
            let param = ApiPathParam {
                name: name.to_owned(),
                kind,
            };
            params.push(param.clone());
            segments.push(ApiPathSegment::Parameter(param));
        } else {
            let valid_static = !raw.is_empty()
                && raw.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'_' | b'-')
                });
            if !valid_static {
                return Err(format!(
                    "static API path segment '{raw}' must use lowercase ASCII letters, digits, '_' or '-'"
                ));
            }
            segments.push(ApiPathSegment::Static((*raw).to_owned()));
        }
    }

    Ok(ApiPathTemplate {
        id: id.to_owned(),
        params,
        segments,
    })
}

/// Turn concrete handler values into the path SurrealDB will match. The
/// template owns names and types; this function only checks and encodes values.
pub fn materialize_api_path(path: &str, values: &Value) -> Result<String, String> {
    let template = parse_api_path(path)?;
    let Some(values) = values.as_object() else {
        return Err("route values must be an object".into());
    };
    if values.len() != template.params.len() {
        return Err(format!(
            "route expects {} value(s), but {} were supplied",
            template.params.len(),
            values.len()
        ));
    }

    let mut output = Vec::with_capacity(template.segments.len());
    for segment in &template.segments {
        match segment {
            ApiPathSegment::Static(value) => output.push(value.clone()),
            ApiPathSegment::Parameter(param) => {
                let value = values
                    .get(&param.name)
                    .ok_or_else(|| format!("missing route value '{}'", param.name))?;
                let text = match param.kind {
                    ApiPathParamType::String => value
                        .as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| format!("route value '{}' must be a string", param.name))?,
                    ApiPathParamType::Int => value
                        .as_i64()
                        .map(|number| number.to_string())
                        .ok_or_else(|| {
                            format!("route value '{}' must be an integer", param.name)
                        })?,
                    ApiPathParamType::Float => value
                        .as_f64()
                        .filter(|number| number.is_finite())
                        .map(|number| number.to_string())
                        .ok_or_else(|| {
                            format!("route value '{}' must be a finite number", param.name)
                        })?,
                    ApiPathParamType::Bool => value
                        .as_bool()
                        .map(|boolean| boolean.to_string())
                        .ok_or_else(|| format!("route value '{}' must be a boolean", param.name))?,
                };
                if text.contains('/') {
                    return Err(format!(
                        "route value '{}' cannot contain '/'; typed API parameters occupy one path segment",
                        param.name
                    ));
                }
                output.push(text);
            }
        }
    }

    Ok(format!("/{}", output.join("/")))
}

/// Extract only the concrete values named by a route template from a
/// rendered data row. This is value capture, not a second parameter schema.
pub fn extract_api_path_values(path: &str, row: &Value) -> Result<Value, String> {
    let template = parse_api_path(path)?;
    let Some(object) = row.as_object() else {
        if template.params.is_empty() {
            return Ok(Value::Object(serde_json::Map::new()));
        }
        return Err("route values must be extracted from an object row".into());
    };

    let mut values = serde_json::Map::new();
    for parameter in &template.params {
        let value = object
            .get(&parameter.name)
            .ok_or_else(|| format!("rendered row is missing route value '{}'", parameter.name))?;
        values.insert(parameter.name.clone(), value.clone());
    }

    let values = Value::Object(values);
    materialize_api_path(path, &values)?;
    Ok(values)
}

// api::invoke() consumes a database-local path, not an HTTP URL. Keep
// typed values intact so native $request.params contains the caller's value;
// a slash is the one character that cannot belong to a single path segment.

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
    let mut entries = entries
        .map(|entry| {
            entry
                .map_err(|error| format!("could not read an entry in '{}': {error}", dir.display()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(std::fs::DirEntry::path);

    for entry in entries {
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|error| format!("could not inspect '{}': {error}", path.display()))?;
        if file_type.is_dir() {
            return Err(format!(
                "feature directory '{}' must be flat; nested directory '{}' is not supported",
                dir.display(),
                path.display()
            ));
        }
        if file_type.is_symlink()
            && path.extension().and_then(|extension| extension.to_str()) == Some("surql")
        {
            return Err(format!(
                "feature source '{}' must be a regular file, not a symbolic link",
                path.display()
            ));
        }
        if file_type.is_file()
            && path.extension().and_then(|extension| extension.to_str()) == Some("surql")
        {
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
    /// Byte span of the declaration helper (or its final RETURN expression).
    pub span: (usize, usize),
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
    let name = Path::new(file)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .ok_or_else(|| {
            format!(
                "feature source '{}' has no usable file name",
                path.display()
            )
        })?;
    let valid_name = name.len() <= 32
        && name.chars().all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || matches!(character, '_' | '-')
        });
    if !valid_name {
        return Err(format!(
            "feature source '{}' has an invalid file name '{name}'; use up to 32 lowercase letters, numbers, '_' or '-'",
            path.display()
        ));
    }
    Ok((folder, name))
}

fn feature_api_path_allowed(folder: &str, _name: &str, path: &str) -> bool {
    let Ok(template) = parse_api_path(path) else {
        return false;
    };
    // Gateway payloads already provide their event data. Event routes stay at
    // the declaration ID; dynamic paths belong to commands, views, and jobs.
    folder != "events" || (template.params.is_empty() && path == format!("/{}", template.id))
}

fn feature_declaration(
    folder: &str,
    file_name: &str,
    path: &Path,
    source: &str,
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
    let Some(wrapper) = value.as_object() else {
        return Err(format!(
            "feature source '{}' returned a non-object declaration wrapper",
            path.display()
        ));
    };
    if wrapper.get("$distime").and_then(Value::as_str) != Some("declaration") {
        return Err(format!(
            "feature source '{}' must end with RETURN fn::distime::build::{expected_kind}({{ id: ..., ... }})",
            path.display()
        ));
    }
    const WRAPPER_FIELDS: &[&str] = &["$distime", "kind", "id", "spec"];
    for field in wrapper.keys() {
        if !WRAPPER_FIELDS.contains(&field.as_str()) {
            return Err(format!(
                "feature source '{}' returned a declaration with unknown wrapper field '{field}'",
                path.display()
            ));
        }
    }
    let actual_kind = wrapper
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if actual_kind != expected_kind {
        return Err(format!(
            "feature source '{}' returned a '{actual_kind}' declaration; expected '{expected_kind}'",
            path.display()
        ));
    }
    let actual_id = wrapper
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    validate_identifier(actual_id).map_err(|error| {
        format!(
            "feature source '{}' has an invalid declaration ID: {error}",
            path.display()
        )
    })?;

    let mut spec = wrapper.get("spec").cloned().ok_or_else(|| {
        format!(
            "feature source '{}' returned a declaration without a spec object",
            path.display()
        )
    })?;
    let Some(object) = spec.as_object_mut() else {
        return Err(format!(
            "feature source '{}' returned a non-object declaration spec",
            path.display()
        ));
    };
    if object.get("id").and_then(Value::as_str) != Some(actual_id) {
        return Err(format!(
            "feature source '{}' returned inconsistent declaration IDs",
            path.display()
        ));
    }
    object.remove("id");
    if wrapper.len() != WRAPPER_FIELDS.len() {
        return Err(format!(
            "feature source '{}' must return exactly the declaration fields '$distime', 'kind', 'id', and 'spec'",
            path.display()
        ));
    }

    let _ = file_name; // The filename supplies the public name, not the identity.
    let span =
        crate::surql_scan::declaration_span(source, expected_kind).unwrap_or((0, source.len()));
    Ok(FeatureDeclaration {
        kind: expected_kind.to_owned(),
        id: actual_id.to_owned(),
        spec,
        span,
    })
}

/// Install feature sources as one atomic database change.
///
/// Every feature source returns one tagged declaration through its final
/// RETURN statement. Event filters and job schedules/capabilities are part of
/// their returned declarations; job inputs come from typed API route segments.
pub async fn apply_feature_sources(
    db: &Connection,
    sources: &[FeatureSource],
) -> Result<Vec<AppliedFeatureSource>, String> {
    let mut ordered: Vec<&FeatureSource> = sources.iter().collect();
    ordered.sort_by(|left, right| left.path.cmp(&right.path));

    let mut prepared = Vec::with_capacity(ordered.len());
    let mut api_paths: HashMap<String, PathBuf> = HashMap::new();
    let mut api_ids: HashMap<String, (String, PathBuf)> = HashMap::new();

    for feature in ordered {
        let (folder, file_name) = feature_identity(&feature.path)?;
        let definitions = crate::surql_scan::api_definitions(&feature.source);

        if matches!(folder, "events" | "jobs") && definitions.len() != 1 {
            return Err(format!(
                "feature source '{}' must define exactly one API for its declared ID",
                feature.path.display()
            ));
        }
        for definition in &definitions {
            if !feature_api_path_allowed(folder, file_name, &definition.path) {
                return Err(format!(
                    "API '{}' in '{}' must start with its valid three-scalar ID and use supported typed path segments",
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
            let template = parse_api_path(&definition.path)?;
            if let Some((previous_path, previous_file)) = api_ids.insert(
                template.id.clone(),
                (definition.path.clone(), feature.path.clone()),
            ) {
                return Err(format!(
                    "Distime API ID '{}' is used by both '{}' in '{}' and '{}' in '{}'",
                    template.id,
                    previous_path,
                    previous_file.display(),
                    definition.path,
                    feature.path.display()
                ));
            }
        }

        prepared.push((
            feature,
            folder.to_owned(),
            file_name.to_owned(),
            definitions,
        ));
    }

    let transaction = db
        .clone()
        .begin()
        .await
        .map_err(|error| format!("could not begin feature-source installation: {error}"))?;
    let mut applied = Vec::with_capacity(prepared.len());

    let mut declaration_ids = std::collections::HashSet::new();
    for (feature, folder, file_name, definitions) in prepared {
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
        let declaration = feature_declaration(
            &folder,
            &file_name,
            &feature.path,
            &feature.source,
            returned,
        )?;
        if !declaration_ids.insert(declaration.id.clone()) {
            return Err(format!(
                "Distime ID '{}' is declared more than once (including '{}')",
                declaration.id,
                feature.path.display()
            ));
        }
        if matches!(folder.as_str(), "events" | "jobs") {
            let definition = definitions
                .first()
                .expect("event and job feature sources were checked for one API");
            let template = parse_api_path(&definition.path)?;
            if template.id != declaration.id {
                return Err(format!(
                    "feature source '{}' must define its API under declaration ID '{}': expected '/{}', got '{}'",
                    feature.path.display(),
                    declaration.id,
                    declaration.id,
                    definition.path
                ));
            }
        }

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
mod api_path_template_tests {
    use super::{ApiPathParamType, materialize_api_path, parse_api_path};
    use serde_json::json;

    #[test]
    fn parses_a_typed_route_template_after_the_feature_id() {
        let path = parse_api_path("/cmd/:what<string>/:when<string>")
            .expect("a typed API route should parse");
        assert_eq!(path.id, "cmd");
        assert_eq!(
            path.params,
            vec![
                super::ApiPathParam {
                    name: "what".into(),
                    kind: ApiPathParamType::String,
                },
                super::ApiPathParam {
                    name: "when".into(),
                    kind: ApiPathParamType::String,
                },
            ]
        );
    }

    #[test]
    fn materializes_typed_values_without_changing_their_native_string_values() {
        let path = materialize_api_path(
            "/cmd/:what<string>/:count<int>/:enabled<bool>",
            &json!({
                "what": "Bellharbor evening review",
                "count": 4,
                "enabled": true
            }),
        )
        .expect("matching route values should materialize");
        assert_eq!(path, "/cmd/Bellharbor evening review/4/true");
    }

    #[test]
    fn rejects_slashes_inside_a_typed_path_segment() {
        let error = materialize_api_path(
            "/cmd/:what<string>",
            &json!({ "what": "hello/world" }),
        )
        .expect_err("a typed path value must remain one route segment");
        assert!(error.contains("cannot contain '/'"));
    }

    #[test]
    fn extracts_only_the_fields_named_by_a_route_template() {
        let values = super::extract_api_path_values(
            "/buy/:what<string>/:count<int>",
            &json!({
                "what": "lantern",
                "count": 3,
                "unrelated": "do not persist"
            }),
        )
        .expect("route values should be extracted");
        assert_eq!(values, json!({"what": "lantern", "count": 3}));
    }

    #[test]
    fn rejects_a_rendered_row_with_missing_or_wrong_typed_route_values() {
        assert!(
            super::extract_api_path_values("/buy/:what<string>", &json!({"different": "lantern"}))
                .is_err()
        );
        assert!(
            super::extract_api_path_values("/buy/:count<int>", &json!({"count": "three"})).is_err()
        );
    }

    #[test]
    fn event_features_reject_any_path_suffix_but_jobs_can_use_typed_inputs() {
        assert!(!super::feature_api_path_allowed(
            "events",
            "message_create",
            "/evt/:message_id<string>"
        ));
        assert!(!super::feature_api_path_allowed(
            "events",
            "message_create",
            "/evt/archive"
        ));
        assert!(super::feature_api_path_allowed(
            "jobs",
            "refresh_prices",
            "/job/:market<string>"
        ));
    }

    #[test]
    fn rejects_duplicate_names_unsupported_types_and_malformed_segments() {
        for path in [
            "/cmd/:value<string>/:value<int>",
            "/cmd/:value<decimal>",
            "/cmd/:value",
            "/cmd/:value<string",
            "/cmd//:value<string>",
            "/:bad/:value<string>",
        ] {
            assert!(parse_api_path(path).is_err(), "accepted route {path}");
        }
    }

    #[test]
    fn materialization_requires_exactly_the_declared_values_and_types() {
        assert!(materialize_api_path("/cmd/:page<int>", &json!({"page": "2"})).is_err());
        assert!(materialize_api_path("/cmd/:page<int>", &json!({"page": 2, "unused": 3})).is_err());
        assert!(materialize_api_path("/cmd/:page<int>", &json!({})).is_err());
    }
}

#[cfg(test)]
mod identifier_tests {
    use super::validate_identifier;

    #[test]
    fn counts_unicode_scalar_values_not_bytes_or_graphemes() {
        assert!(validate_identifier("🦊a!").is_ok());
        assert!(validate_identifier("e\u{301}x").is_ok());
        assert!(validate_identifier("e\u{301}").is_err());
        assert!(validate_identifier("👨‍👩‍👧‍👦").is_err());
        assert!(validate_identifier("ab").is_err());
    }

    #[test]
    fn rejects_route_delimiters_and_controls() {
        for id in ["/ab", "a:b", "a?b", "a#b", "a{b", "a}b", "a\nb"] {
            assert!(
                validate_identifier(id).is_err(),
                "accepted reserved ID {id:?}"
            );
        }
    }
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
            "/buy",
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
                            context: $request.context,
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
        let reply = invoke(
            &transaction,
            "/test/echo",
            json!({"message": "hello"}),
            json!({"system": "test"}),
        )
        .await
        .expect("defined API should be invoked");

        assert_eq!(reply.status, 201);
        assert_eq!(reply.request_id().as_deref(), Some("req-123"));
        assert_eq!(
            reply.body,
            json!({
                "$distime": "reply",
                "tx": "commit",
                "payload": {"message": "hello"},
                "context": {"system": "test"}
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
        let rejected = invoke(
            &transaction,
            "/test/rollback",
            json!({"attempt": 1}),
            json!({"system": "test"}),
        )
        .await
        .expect("non-2xx API response should remain an ordinary reply");
        assert_eq!(rejected.status, 429);
        assert_eq!(
            rejected.body,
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
    #[tokio::test]
    async fn typed_path_parameters_preserve_spaces_and_unicode_through_native_invoke() {
        let db = Surreal::new::<surrealdb::engine::local::Mem>(surrealdb::opt::Config::default())
            .await
            .expect("in-memory database should start");
        db.use_ns("distime")
            .use_db("distime")
            .await
            .expect("test namespace and database should be selected");
        db.query(
            r#"
            DEFINE API OVERWRITE "/test/:title"
                FOR post
                PERMISSIONS NONE
                THEN {
                    {
                        status: 200,
                        body: {
                            "$distime": "reply",
                            "tx": "commit",
                            payload: $request.params.title
                        }
                    }
                };
            "#,
        )
        .await
        .expect("typed path test API should be defined")
        .check()
        .expect("typed path test API should install");

        let path = materialize_api_path(
            "/test/:title<string>",
            &json!({ "title": "Bellharbor evening review — café" }),
        )
        .expect("the native string value should materialize without URL encoding");
        assert_eq!(path, "/test/Bellharbor evening review — café");

        let tx = db.clone().begin().await.expect("transaction should begin");
        let reply = super::invoke(
            &tx,
            &path,
            json!({}),
            json!({ "system": "test" }),
        )
        .await
        .expect("the local API route should accept spaces and Unicode");
        assert_eq!(
            reply.body["payload"],
            "Bellharbor evening review — café",
            "native $request.params must expose the original string value"
        );
        tx.cancel().await.expect("test transaction should cancel");
    }

    async fn rejects_non_absolute_and_network_paths_before_invocation() {
        let db = Surreal::new::<surrealdb::engine::local::Mem>(surrealdb::opt::Config::default())
            .await
            .expect("in-memory database should start");
        db.use_ns("distime")
            .use_db("distime")
            .await
            .expect("test namespace and database should be selected");
        let transaction = db.begin().await.expect("transaction should begin");

        assert!(
            invoke(&transaction, "test/echo", json!({}), json!({}))
                .await
                .is_err()
        );
        assert!(
            invoke(&transaction, "//other/path", json!({}), json!({}))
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
                    RETURN fn::distime::declare::view({
                        id: "éx",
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

                    DEFINE API OVERWRITE "/h3y"
                        FOR post
                        PERMISSIONS NONE
                        THEN {
                            { status: 200, body: { "$distime": "none", "tx": "commit" } };
                        };

                    RETURN fn::distime::declare::command({
                        id: "h3y",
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
        assert_eq!(command.id, "h3y");
        assert_eq!(command.spec["description"], "Say hello");

        let view = applied
            .iter()
            .map(|source| &source.declaration)
            .find(|declaration| declaration.kind == "view")
            .expect("the view source should return a declaration");
        assert_eq!(view.id, "éx");
        assert_eq!(view.spec["type"], "container");

        let apis = inventory(&db)
            .await
            .expect("the installed API inventory should be readable");
        assert!(apis.contains_key("/h3y"));
    }

    #[tokio::test]
    async fn event_and_job_sources_return_typed_declarations_without_comment_metadata() {
        let db = database().await;
        let sources = vec![
            FeatureSource {
                path: PathBuf::from("events/message_create.surql"),
                source: r#"
                    DEFINE API OVERWRITE "/evt"
                        FOR post
                        PERMISSIONS NONE
                        THEN {
                            { status: 200, body: { "$distime": "none", "tx": "commit" } };
                        };

                    RETURN fn::distime::declare::event({
                        id: "evt",
                        ignore_bots: true,
                        channels: ["12345678901234567"]
                    });
                "#
                .to_owned(),
            },
            FeatureSource {
                path: PathBuf::from("jobs/refresh_prices.surql"),
                source: r#"
                    DEFINE API OVERWRITE "/job/:market<string>"
                        FOR post
                        PERMISSIONS NONE
                        THEN {
                            { status: 200, body: { "$distime": "none", "tx": "commit" } };
                        };

                    RETURN fn::distime::declare::job({
                        id: "job",
                        cron: "*/5 * * * *"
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
        assert_eq!(event.id, "evt");
        assert!(event.spec["ignore_bots"].as_bool().unwrap_or(false));
        assert_eq!(event.spec["channels"][0], "12345678901234567");

        let job = applied
            .iter()
            .map(|source| &source.declaration)
            .find(|declaration| declaration.kind == "job")
            .expect("job declaration should be retained");
        assert_eq!(job.id, "job");
        assert_eq!(job.spec["cron"], "*/5 * * * *");
        assert!(job.spec.get("params").is_none());

        let apis = inventory(&db)
            .await
            .expect("API inventory should be readable");
        assert!(apis.contains_key("/evt"));
        assert!(apis.contains_key("/job/:market<string>"));
    }

    #[tokio::test]
    async fn rejects_unknown_fields_in_tagged_declaration_wrappers() {
        let db = database().await;
        let forged = FeatureSource {
            path: PathBuf::from("commands/hello.surql"),
            source: r#"
                RETURN {
                    "$distime": "declaration",
                    "kind": "command",
                    "id": "cmd",
                    "spec": { id: "cmd" },
                    "extra": true
                };
            "#
            .to_owned(),
        };

        let error = apply_feature_sources(&db, &[forged])
            .await
            .expect_err("declaration wrappers must match the builder's exact shape");
        assert!(error.contains("unknown wrapper field 'extra'"));
    }

    #[tokio::test]
    async fn event_and_job_sources_must_own_their_single_conventional_route() {
        let db = database().await;
        let invalid_event = FeatureSource {
            path: PathBuf::from("events/message_create.surql"),
            source: r#"
                DEFINE API OVERWRITE "/bad"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        { status: 200, body: { "$distime": "none", "tx": "commit" } };
                    };
                RETURN fn::distime::declare::event({
                    id: "evt",
                    ignore_bots: false,
                    channels: []
                });
            "#
            .to_owned(),
        };
        let error = apply_feature_sources(&db, &[invalid_event])
            .await
            .expect_err("event must own its conventional route");
        assert!(error.contains("/evt"));
        assert!(error.contains("/bad"));
    }

    #[tokio::test]
    async fn event_filters_are_checked_by_the_declared_surql_type() {
        let db = database().await;
        let invalid = FeatureSource {
            path: PathBuf::from("events/message_create.surql"),
            source: r#"
                DEFINE API OVERWRITE "/evt"
                    FOR post
                    PERMISSIONS NONE
                    THEN {
                        { status: 200, body: { "$distime": "none", "tx": "commit" } };
                    };
                RETURN fn::distime::declare::event({
                    id: "evt",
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
        assert!(!apis.contains_key("/evt"));
    }

    #[tokio::test]
    async fn reads_feature_sources_once_in_sorted_order_and_rejects_nested_layout() {
        let nonce = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("distime-features-{nonce}"));
        fs::create_dir_all(root.join("commands")).expect("commands directory should be created");
        fs::write(root.join("commands/z.surql"), "RETURN 2;").expect("z source should be written");
        fs::write(root.join("commands/a.surql"), "RETURN 1;").expect("a source should be written");

        let sources = collect_feature_sources(&root).expect("flat sources should be read");
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0].path, PathBuf::from("commands/a.surql"));
        assert_eq!(sources[0].source, "RETURN 1;");
        assert_eq!(sources[1].path, PathBuf::from("commands/z.surql"));

        fs::create_dir_all(root.join("views/nested"))
            .expect("nested views directory should be created");
        fs::write(root.join("views/nested/b.surql"), "RETURN 3;")
            .expect("nested source should be written");
        let error = collect_feature_sources(&root)
            .expect_err("nested feature directories must be rejected during discovery");
        assert!(error.contains("must be flat"));
        fs::remove_dir_all(&root).expect("temporary sources should be removed");
    }

    #[tokio::test]
    async fn api_invoke_accepts_native_request_context_without_a_body_wrapper() {
        let db = database().await;
        db.query(
            r#"
            DEFINE API OVERWRITE "/request-context/:page<int>"
                FOR post
                PERMISSIONS NONE
                THEN {
                    {
                        status: 200,
                        body: {
                            body: $request.body,
                            context: $request.context,
                            params: $request.params
                        }
                    }
                };
            "#,
        )
        .await
        .expect("native request API should be defined")
        .check()
        .expect("native request API definition should succeed");

        let mut response = db
            .query(
                r#"
                RETURN api::invoke(
                    "/request-context/7",
                    {
                        method: "post",
                        body: { message: "hello" },
                        context: { system: "lantern", kind: "command" }
                    }
                );
                "#,
            )
            .await
            .expect("native API request should execute")
            .check()
            .expect("native API invocation should succeed");
        let returned: surrealdb::types::Value = response
            .take(0)
            .expect("native API response should be returned");
        let result = returned.into_json_value();

        assert_eq!(
            result["body"]["body"],
            serde_json::json!({"message":"hello"})
        );
        assert_eq!(
            result["body"]["context"],
            serde_json::json!({"system":"lantern","kind":"command"})
        );
        assert_eq!(result["body"]["params"]["page"], 7);
    }
}
