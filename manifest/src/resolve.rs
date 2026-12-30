//! The API resolver: declarations + database inventory → one route table.
//! This is the symbol table every other subsystem reads.

use crate::types::RouteMiddleware;
use database::{Connection, apis::ApiRef};
use diagnostics::Error;
use serde_json::{Map, Value};
use std::{collections::HashMap, path::Path};

#[derive(Clone, Debug)]
pub struct CommandRoute {
    pub system: String,
    /// Global Distime execution ID, independent of the public Discord route.
    pub id: String,
    /// None = render-only: no API, no transaction, no DB round-trip.
    pub api: Option<String>,
    pub render: Option<String>,
    pub pinned: Map<String, Value>,
    pub middleware: RouteMiddleware,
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
    pub capabilities: Vec<crate::types::JobCapability>,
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

/// API paths are global to the single application: /<id>.
pub fn convention(_application: &str, _kind: &str, id: &str) -> String {
    format!("/{id}")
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

fn validate_invocation_contract_source(
    path: &str,
    api: &ApiRef,
    file: &Path,
    source: &str,
    span: (usize, usize),
    errors: &mut Vec<Error>,
) -> bool {
    let issues = invocation_contract_issues(api);
    if !issues.is_empty() {
        for issue in issues {
            errors.push(Error::contract_source(
                file,
                source,
                span,
                format!("API '{path}' {issue}"),
                "Every Distime API route must use FOR post and PERMISSIONS NONE.",
            ));
        }
        return false;
    }

    if let Some(comment) = api.comment.as_deref()
        && serde_json::from_str::<Value>(comment.trim()).is_ok_and(|value| value.is_object())
    {
        errors.push(Error::source(
            file,
            source,
            span,
            format!("API '{path}' COMMENT cannot contain machine-readable policy metadata"),
            "API COMMENT is human documentation only; move route behavior into fn::distime::build::middleware({ ... }) on the owning command, subcommand, component, or modal. Handler inputs belong in typed API path segments.",
        ));
        return false;
    }
    true
}

fn command_leaf_options<'a>(
    spec: &'a Value,
    feature_name: &str,
    route: &str,
) -> std::result::Result<&'a [Value], String> {
    let segments: Vec<&str> = route.split('/').collect();
    if segments.first().copied() != Some(feature_name) {
        return Err(format!(
            "command route '{route}' does not belong to feature '{feature_name}'"
        ));
    }

    let mut options = spec
        .get("options")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();

    for segment in segments.iter().skip(1) {
        let selected = options
            .iter()
            .find(|option| option.get("name").and_then(Value::as_str) == Some(segment))
            .ok_or_else(|| {
                format!("command route '{route}' is missing option group '{segment}'")
            })?;
        match selected.get("type").and_then(Value::as_str) {
            Some("subcommand") | Some("subcommand_group") => {
                options = selected
                    .get("options")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
            }
            Some(kind) => {
                return Err(format!(
                    "command route '{route}' continues through non-group option '{segment}' of type '{kind}'"
                ));
            }
            None => return Err(format!("command option '{segment}' has no declared type")),
        }
    }

    Ok(options)
}

fn validate_command_inputs(
    spec: &Value,
    feature_name: &str,
    route: &str,
    template: &database::apis::ApiPathTemplate,
) -> std::result::Result<(), String> {
    let options = command_leaf_options(spec, feature_name, route)?;
    if options.len() != template.params.len() {
        return Err(format!(
            "command route '{route}' declares {} Discord option(s), but API path '{}' requires {} value(s)",
            options.len(),
            template.id,
            template.params.len()
        ));
    }

    for parameter in &template.params {
        let option = options
            .iter()
            .find(|option| option.get("name").and_then(Value::as_str) == Some(&parameter.name))
            .ok_or_else(|| {
                format!(
                    "API route parameter '{}' has no matching Discord option on '{route}'",
                    parameter.name
                )
            })?;
        if option.get("required").and_then(Value::as_bool) != Some(true) {
            return Err(format!(
                "Discord option '{}' must be required because API route '{}' needs its value",
                parameter.name, template.id
            ));
        }

        let option_type = option
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let compatible = matches!(
            (option_type, parameter.kind),
            ("string", database::apis::ApiPathParamType::String)
                | ("integer", database::apis::ApiPathParamType::Int)
                | ("number", database::apis::ApiPathParamType::Float)
                | ("boolean", database::apis::ApiPathParamType::Bool)
                | ("user", database::apis::ApiPathParamType::String)
                | ("channel", database::apis::ApiPathParamType::String)
                | ("role", database::apis::ApiPathParamType::String)
                | ("mentionable", database::apis::ApiPathParamType::String)
                | ("attachment", database::apis::ApiPathParamType::String)
        );
        if !compatible {
            return Err(format!(
                "Discord option '{}' has type '{}' but API route parameter '{}' has an incompatible type",
                parameter.name, option_type, parameter.name
            ));
        }
    }

    for option in options {
        let name = option
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !template
            .params
            .iter()
            .any(|parameter| parameter.name == name)
        {
            return Err(format!(
                "Discord option '{name}' on '{route}' has no matching typed API route segment"
            ));
        }
    }

    Ok(())
}

fn feature_name_for_source(path: &std::path::Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default()
        .to_owned()
}

fn parse_event_options(spec: &Value) -> std::result::Result<(bool, Vec<String>), String> {
    let Some(object) = spec.as_object() else {
        return Err("event declaration spec must be an object".into());
    };
    const ALLOWED_FIELDS: &[&str] = &["ignore_bots", "channels"];
    for field in object.keys() {
        if !ALLOWED_FIELDS.contains(&field.as_str()) {
            return Err(format!("event declaration has unknown field '{field}'"));
        }
    }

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
                if !is_snowflake_id(channel) {
                    return Err(format!(
                        "channels[{index}] must be a 17–20 digit Discord snowflake ID"
                    ));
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

fn is_snowflake_id(value: &str) -> bool {
    (17..=20).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn validate_event_route(
    template: &database::apis::ApiPathTemplate,
) -> std::result::Result<(), String> {
    if template.params.is_empty() {
        Ok(())
    } else {
        Err("Gateway event routes cannot require typed path values".into())
    }
}

fn declaration_source_error(
    file: &Path,
    source: &str,
    declaration: &database::apis::FeatureDeclaration,
    message: impl Into<String>,
    help: impl Into<String>,
) -> Error {
    Error::source(file, source, declaration.span, message, help)
}

fn api_resolution_for_feature(
    location: Option<&crate::types::FeatureLocation>,
    sources: &[database::apis::AppliedFeatureSource],
    project_root: &Path,
    message: impl Into<String>,
    help: impl Into<String>,
) -> Error {
    let message = message.into();
    let help = help.into();
    if let Some(location) = location
        && let Some(source) = sources.iter().find(|source| source.path == location.path)
    {
        Error::api_resolution_source(
            &project_root.join(&source.path),
            &source.source,
            location.span,
            message,
            help,
        )
    } else {
        Error::api_resolution(message, help)
    }
}

#[cfg(test)]
mod command_route_input_tests {
    use super::validate_command_inputs;
    use database::apis::parse_api_path;
    use serde_json::json;

    #[test]
    fn command_option_names_and_types_must_match_the_typed_api_path() {
        let spec = json!({
            "options": [
                {
                    "name": "target",
                    "type": "string",
                    "required": true
                },
                {
                    "name": "days",
                    "type": "integer",
                    "required": true
                }
            ]
        });
        let template =
            parse_api_path("/ban/:target<string>/:days<int>").expect("API route should parse");
        assert!(validate_command_inputs(&spec, "ban", "ban", &template).is_ok());
    }

    #[test]
    fn command_route_rejects_missing_optional_extra_and_wrong_typed_options() {
        let template =
            parse_api_path("/ban/:target<string>/:days<int>").expect("API route should parse");
        let missing = json!({"options":[{"name":"target","type":"string","required":true}]});
        assert!(validate_command_inputs(&missing, "ban", "ban", &template).is_err());

        let optional = json!({"options":[
            {"name":"target","type":"string","required":true},
            {"name":"days","type":"integer","required":false}
        ]});
        assert!(validate_command_inputs(&optional, "ban", "ban", &template).is_err());

        let wrong_type = json!({"options":[
            {"name":"target","type":"string","required":true},
            {"name":"days","type":"string","required":true}
        ]});
        assert!(validate_command_inputs(&wrong_type, "ban", "ban", &template).is_err());

        let extra = json!({"options":[
            {"name":"target","type":"string","required":true},
            {"name":"days","type":"integer","required":true},
            {"name":"reason","type":"string","required":false}
        ]});
        assert!(validate_command_inputs(&extra, "ban", "ban", &template).is_err());
    }

    #[test]
    fn command_options_cannot_bypass_the_typed_route_schema() {
        let no_params = parse_api_path("/ban").expect("API route should parse");
        let empty = json!({"options":[]});
        assert!(validate_command_inputs(&empty, "ban", "ban", &no_params).is_ok());

        let undeclared_input = json!({
            "options": [{
                "name": "target",
                "type": "string",
                "required": true
            }]
        });
        let error = validate_command_inputs(&undeclared_input, "ban", "ban", &no_params)
            .expect_err("a Discord option must have a matching typed API route parameter");
        assert!(error.contains("declares 1 Discord option(s)"));
    }

    #[test]
    fn command_subcommand_routes_use_the_leaf_option_list() {
        let spec = json!({
            "options": [{
                "name": "moderation",
                "type": "subcommand_group",
                "options": [{
                    "name": "ban",
                    "type": "subcommand",
                    "options": [{
                        "name": "target",
                        "type": "user",
                        "required": true
                    }]
                }]
            }]
        });
        let template = parse_api_path("/b01/:target<string>").expect("API route should parse");
        assert!(
            validate_command_inputs(&spec, "moderate", "moderate/moderation/ban", &template)
                .is_ok()
        );
    }
}

#[cfg(test)]
mod event_option_tests {
    use super::{declaration_source_error, parse_event_options, validate_event_route};
    use database::apis::FeatureDeclaration;
    use database::apis::parse_api_path;
    use diagnostics::Error;
    use serde_json::{Value, json};
    use std::path::Path;

    #[test]
    fn event_declaration_errors_keep_the_declaration_source_span() {
        let declaration = FeatureDeclaration {
            kind: "event".to_owned(),
            id: "evt".to_owned(),
            spec: Value::Null,
            span: (7, 29),
        };
        let source = "RETURN fn::distime::declare::event({ id: 'evt' });";
        let error = declaration_source_error(
            Path::new("events/message_create.surql"),
            source,
            &declaration,
            "event declaration is invalid",
            "fix the declaration",
        );

        match error {
            Error::Manifest(source_error) => assert_eq!(source_error.span.offset(), 7),
            other => panic!("expected a source-backed event diagnostic, got {other:?}"),
        }
    }

    #[test]
    fn event_routes_are_static_because_payload_fields_live_in_the_body() {
        let static_path = parse_api_path("/evt").expect("static event route should parse");
        assert!(validate_event_route(&static_path).is_ok());

        let static_suffix =
            parse_api_path("/evt/observe").expect("static event suffix should parse");
        assert!(validate_event_route(&static_suffix).is_ok());

        let dynamic_path =
            parse_api_path("/evt/:channel<string>").expect("typed event route should parse");
        let error = validate_event_route(&dynamic_path)
            .expect_err("Gateway event routes cannot require route values");
        assert!(error.contains("cannot require typed path values"));
    }

    #[test]
    fn typed_event_filters_validate_and_deduplicate_channels() {
        assert_eq!(
            parse_event_options(&json!({
                "ignore_bots": true,
                "channels": [
                    "12345678901234567",
                    "123456789012345678",
                    "12345678901234567"
                ]
            }))
            .expect("valid event filters should parse"),
            (
                true,
                vec![
                    "12345678901234567".to_owned(),
                    "123456789012345678".to_owned()
                ]
            )
        );
        assert_eq!(
            parse_event_options(&json!({})).expect("missing optional filters should use defaults"),
            (false, Vec::new())
        );
        assert_eq!(
            parse_event_options(&json!({"channels": null}))
                .expect("null optional filters should use defaults"),
            (false, Vec::new())
        );
        assert!(parse_event_options(&json!({"ignore_bots": "yes"})).is_err());
        assert!(parse_event_options(&json!({"channels": "12345678901234567"})).is_err());

        for channel in [
            "1234567890123456",
            "123456789012345678901",
            "1234567890123456a",
            " 12345678901234567",
            "１２３４５６７８９０１２３４５６７",
        ] {
            let error = parse_event_options(&json!({"channels": [channel]}))
                .expect_err("malformed Discord snowflakes must be rejected");
            assert!(error.contains("17–20 digit"), "unexpected error: {error}");
        }

        let error = parse_event_options(&json!({
            "ignore_bots": false,
            "channels": null,
            "channel": "12345678901234567"
        }))
        .expect_err("unknown event metadata fields must not be ignored");
        assert!(error.contains("unknown field 'channel'"));
    }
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
    let mut api_paths_by_id: HashMap<String, String> = HashMap::new();
    for (index, source) in sources.iter().enumerate() {
        for definition in &source.api_definitions {
            locations.insert(definition.path.clone(), (index, definition.span));
            match database::apis::parse_api_path(&definition.path) {
                Ok(template) => {
                    api_paths_by_id.insert(template.id, definition.path.clone());
                }
                Err(message) => errors.push(Error::api_resolution(
                    format!("invalid API route '{}': {message}", definition.path),
                    "start the API path with its three-scalar Distime ID and use supported typed route segments",
                )),
            }
        }
    }
    let mut used_apis = std::collections::HashSet::new();

    for (route, metadata) in &declarations.commands {
        let expected = api_paths_by_id.get(&metadata.id).cloned();
        let Some(expected) = expected else {
            if metadata.render.is_some() {
                let inserted = insert_declared(
                    &mut table,
                    "commands",
                    route.clone(),
                    CommandRoute {
                        system: crate::project::APPLICATION_NAME.to_owned(),
                        id: metadata.id.clone(),
                        api: None,
                        render: metadata.render.clone(),
                        pinned: Map::new(),
                        middleware: metadata.middleware.clone(),
                    },
                );
                if !inserted {
                    errors.push(Error::project(
                        format!("duplicate command route '{route}'"),
                        "Discord command and subcommand routes must be unique",
                    ));
                }
                continue;
            }
            errors.push(api_resolution_for_feature(
                declarations.locations.commands.get(route),
                sources,
                project_root,
                format!("no API handler is defined for command ID '{}'", metadata.id),
                format!(
                    "Define API OVERWRITE \"/{}\" or a typed route template beginning with that ID in the same commands feature source.",
                    metadata.id
                ),
            ));
            continue;
        };
        let Some(api) = apis.get(&expected) else {
            errors.push(Error::api_resolution(
                format!("API inventory does not contain the declared route '{expected}'"),
                "check that the DEFINE API path was installed with the same typed template",
            ));
            continue;
        };
        let Some((source_index, span)) = locations.get(&expected).copied() else {
            errors.push(api_resolution_for_feature(
                declarations.locations.commands.get(route),
                sources,
                project_root,
                format!("API '{expected}' was not declared by a feature source"),
                "keep the API definition in the command's .surql source file",
            ));
            continue;
        };
        let source = &sources[source_index];
        if declarations
            .locations
            .commands
            .get(route)
            .is_some_and(|location| location.path != source.path)
        {
            errors.push(api_resolution_for_feature(
                declarations.locations.commands.get(route),
                sources,
                project_root,
                format!("API '{expected}' is not in the command's owning feature source"),
                "keep the API definition beside the command declaration that owns its Distime ID",
            ));
            continue;
        }
        let template = match database::apis::parse_api_path(&expected) {
            Ok(template) => template,
            Err(message) => {
                errors.push(Error::source(
                    &project_root.join(&source.path),
                    &source.source,
                    span,
                    format!("invalid command API route '{expected}': {message}"),
                    "use the owning three-scalar ID followed by typed path segments",
                ));
                continue;
            }
        };
        if let Err(message) = validate_command_inputs(
            &source.declaration.spec,
            &feature_name_for_source(&source.path),
            route,
            &template,
        ) {
            errors.push(Error::source(
                &project_root.join(&source.path),
                &source.source,
                span,
                message,
                "make every typed API path segment match one required Discord option by name and type",
            ));
            continue;
        }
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
        if !insert_declared(
            &mut table,
            "commands",
            route.clone(),
            CommandRoute {
                system: crate::project::APPLICATION_NAME.to_owned(),
                id: metadata.id.clone(),
                api: Some(expected.clone()),
                render: metadata.render.clone(),
                pinned: Map::new(),
                middleware: metadata.middleware.clone(),
            },
        ) {
            errors.push(Error::project(
                format!("duplicate command route '{route}'"),
                "Discord command and subcommand routes must be unique",
            ));
        }
    }

    for (id, metadata) in &declarations.components {
        let Some(expected) = api_paths_by_id.get(id) else {
            errors.push(api_resolution_for_feature(
                declarations.locations.components.get(id),
                sources,
                project_root,
                format!("no API handler is defined for component ID '{id}'"),
                format!("define API OVERWRITE \"/{id}\" or a typed route template beginning with that ID in the owning view source"),
            ));
            continue;
        };
        resolve_interaction_route(
            expected,
            "components",
            id,
            &metadata.middleware,
            declarations.locations.components.get(id),
            &apis,
            &locations,
            sources,
            project_root,
            &mut table,
            &mut used_apis,
            &mut errors,
        );
    }
    for (id, metadata) in &declarations.modals {
        let Some(expected) = api_paths_by_id.get(id) else {
            errors.push(api_resolution_for_feature(
                declarations.locations.modals.get(id),
                sources,
                project_root,
                format!("no API handler is defined for modal ID '{id}'"),
                format!("define API OVERWRITE \"/{id}\" or a typed route template beginning with that ID in the owning view source"),
            ));
            continue;
        };
        resolve_interaction_route(
            expected,
            "modals",
            id,
            &metadata.middleware,
            declarations.locations.modals.get(id),
            &apis,
            &locations,
            sources,
            project_root,
            &mut table,
            &mut used_apis,
            &mut errors,
        );
    }

    for (route, metadata) in &declarations.autocomplete {
        let expected = convention(
            crate::project::APPLICATION_NAME,
            "autocomplete",
            &metadata.id,
        );
        let Some(api) = apis.get(&expected) else {
            errors.push(api_resolution_for_feature(
                declarations.locations.autocomplete.get(route),
                sources,
                project_root,
                format!("no API handler is defined at '{expected}'"),
                format!(
                    "Define API OVERWRITE \"{expected}\" FOR post PERMISSIONS NONE in the command feature source."
                ),
            ));
            continue;
        };
        let Some((source_index, span)) = locations.get(&expected).copied() else {
            errors.push(api_resolution_for_feature(
                declarations.locations.autocomplete.get(route),
                sources,
                project_root,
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
        let Some(expected) = api_paths_by_id.get(&declaration.id).cloned() else {
            errors.push(Error::source(
                &project_root.join(&source.path),
                &source.source,
                declaration.span,
                format!("no API handler is defined for {kind} ID '{}'", declaration.id),
                format!(
                    "define API OVERWRITE \"/{}\" or a typed route template beginning with that ID in this feature source",
                    declaration.id
                ),
            ));
            continue;
        };
        let source_location = crate::types::FeatureLocation {
            path: source.path.clone(),
            span: declaration.span,
        };
        let feature_name = source
            .path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        let Some(api) = apis.get(&expected) else {
            errors.push(api_resolution_for_feature(
                Some(&source_location),
                sources,
                project_root,
                format!("API inventory does not contain declared route '{expected}'"),
                "check that the feature's DEFINE API route was installed",
            ));
            continue;
        };
        let Some(definition) = source
            .api_definitions
            .iter()
            .find(|definition| definition.path == expected)
        else {
            errors.push(api_resolution_for_feature(
                Some(&source_location),
                sources,
                project_root,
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
            let template = match database::apis::parse_api_path(&expected) {
                Ok(template) => template,
                Err(message) => {
                    errors.push(declaration_source_error(
                        &file,
                        &source.source,
                        declaration,
                        format!("event API route '{expected}' is invalid: {message}"),
                        "use the event's three-scalar ID with a static path; Gateway data is supplied in $request.body.event",
                    ));
                    continue;
                }
            };
            if let Err(message) = validate_event_route(&template) {
                errors.push(declaration_source_error(
                    &file,
                    &source.source,
                    declaration,
                    format!("event API route '{expected}' is invalid: {message}"),
                    "use a static event API path; read event fields from $request.body.event and runtime metadata from $request.context",
                ));
                continue;
            }

            let Some(bits) = crate::intents::event_intents(feature_name) else {
                errors.push(declaration_source_error(
                    &file,
                    &source.source,
                    declaration,
                    format!("unknown gateway event '{feature_name}'"),
                    "use a Discord Gateway event name such as message_create",
                ));
                continue;
            };
            let (ignore_bots, channels) = match parse_event_options(&declaration.spec) {
                Ok(options) => options,
                Err(message) => {
                    errors.push(declaration_source_error(
                        &file,
                        &source.source,
                        declaration,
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
                name: feature_name.to_owned(),
                api: expected.clone(),
                ignore_bots,
                channels,
            });
        } else {
            match crate::parsers::parse_job_meta(
                feature_name,
                &declaration.spec,
                &file,
                &source.source,
                declaration.span,
            ) {
                Ok((cron, capabilities)) => {
                    let template = match database::apis::parse_api_path(&expected) {
                        Ok(template) => template,
                        Err(message) => {
                            errors.push(declaration_source_error(
                                &file,
                                &source.source,
                                declaration,
                                format!("job API route '{expected}' is invalid: {message}"),
                                "use the job's three-scalar ID followed by typed route segments",
                            ));
                            continue;
                        }
                    };
                    if cron.is_some() && !template.params.is_empty() {
                        errors.push(declaration_source_error(
                            &file,
                            &source.source,
                            declaration,
                            format!("recurring job '{feature_name}' cannot require route values"),
                            "recurring jobs have no invocation payload; use a static API route or make the job one-shot and supply values when scheduling it",
                        ));
                        continue;
                    }
                    if table.jobs.contains_key(feature_name) {
                        errors.push(Error::project(
                            format!("duplicate job declaration '{feature_name}'"),
                            "job file names must be unique",
                        ));
                        continue;
                    }
                    table.jobs.insert(
                        feature_name.to_owned(),
                        JobRoute {
                            system: crate::project::APPLICATION_NAME.to_owned(),
                            name: feature_name.to_owned(),
                            api: expected.clone(),
                            cron,
                            capabilities,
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
    middleware: &RouteMiddleware,
    source_location: Option<&crate::types::FeatureLocation>,
    apis: &HashMap<String, ApiRef>,
    locations: &HashMap<String, (usize, (usize, usize))>,
    sources: &[database::apis::AppliedFeatureSource],
    project_root: &Path,
    table: &mut RouteTable,
    used_apis: &mut std::collections::HashSet<String>,
    errors: &mut Vec<Error>,
) {
    let Some(api) = apis.get(expected) else {
        errors.push(api_resolution_for_feature(
            source_location,
            sources,
            project_root,
            format!("API inventory does not contain declared route '{expected}'"),
            "check that the owning view feature installed its API route template",
        ));
        return;
    };
    let Some((source_index, span)) = locations.get(expected).copied() else {
        errors.push(api_resolution_for_feature(
            source_location,
            sources,
            project_root,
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
    used_apis.insert(expected.to_owned());
    let inserted = insert_declared(
        table,
        kind,
        route.to_owned(),
        CommandRoute {
            system: crate::project::APPLICATION_NAME.to_owned(),
            id: route.to_owned(),
            api: Some(expected.to_owned()),
            render: None,
            pinned: Map::new(),
            middleware: middleware.clone(),
        },
    );
    if !inserted {
        errors.push(Error::project(
            format!("duplicate {kind} route '{route}'"),
            "interactive IDs must be unique",
        ));
    }
}

/// Insert a declaration into the route table selected by its source kind.
/// Autocomplete has no route policy of its own; it maps directly to the API.
#[cfg(test)]
mod invocation_contract_tests {
    use super::invocation_contract_issues;
    use database::apis::ApiRef;

    #[test]
    fn api_comment_is_documentation_not_machine_policy() {
        use super::validate_invocation_contract_source;
        use std::path::Path;

        let json_comment = ApiRef {
            methods: vec!["post".into()],
            permissions_none: true,
            comment: Some(r#"{"defer":"ephemeral"}"#.into()),
            ..Default::default()
        };
        let mut errors = Vec::new();
        let accepted = validate_invocation_contract_source(
            "/cmd",
            &json_comment,
            Path::new("commands/buy.surql"),
            "DEFINE API OVERWRITE \"/cmd\" COMMENT \"{\\\"defer\\\":\\\"ephemeral\\\"}\";",
            (0, 1),
            &mut errors,
        );
        assert!(!accepted);
        assert!(
            errors.iter().any(|error| error
                .to_string()
                .contains("COMMENT cannot contain machine-readable policy metadata")),
            "JSON policy comments should produce a source diagnostic"
        );

        let prose_comment = ApiRef {
            comment: Some("Handles a purchase.".into()),
            ..json_comment
        };
        let mut errors = Vec::new();
        assert!(validate_invocation_contract_source(
            "/cmd",
            &prose_comment,
            Path::new("commands/buy.surql"),
            "DEFINE API OVERWRITE \"/cmd\" COMMENT \"Handles a purchase.\";",
            (0, 1),
            &mut errors,
        ));
        assert!(errors.is_empty());
    }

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
