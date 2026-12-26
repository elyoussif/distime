use diagnostics::{Error, Result, suggest};

use crate::types::{AutocompleteRef, CommandRoute, TransformedCommand, option_type_to_int};

use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// Discord-native top-level keys distime passes through untouched.
/// Everything else at the root is distime sugar (harvested) or a typo.
const DISCORD_COMMAND_KEYS: &[&str] = &[
    "description",
    "options",
    "nsfw",
    "default_member_permissions",
    "default_permission",
    "dm_permission",
    "contexts",
    "integration_types",
];

// ── Type mappings (Rule 1) ──────────────────────────────────────────

/// Validates and transforms the command object returned by `declare::command`.
/// This is the single entry point called from build_routes.
pub fn transform_command(
    command_name: &str,
    command_id: &str,
    file: &str,
    src: &str,
    _system_name: &str,
) -> Result<TransformedCommand> {
    let mut command: Map<String, Value> = serde_json::from_str(src).map_err(|e| {
        Error::manifest(file, src)
            .at(&[])
            .message(e.to_string())
            .label("parsing error")
            .build()
    })?;

    let description = command
        .get("description")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            Error::manifest(file, src)
                .at(&["description"])
                .message(format!("command '{command_name}' is missing 'description'"))
                .label("missing")
                .help("every command needs a description — Discord shows it in the picker")
                .build()
        })?
        .to_string();

    validate_name(command_name, "command", file, src, &[])?;
    database::apis::validate_identifier(command_id).map_err(|message| {
        Error::manifest(file, src)
            .at(&[])
            .message(format!(
                "command '{command_name}' has an invalid Distime ID: {message}"
            ))
            .label("invalid id")
            .help("every Distime ID contains exactly 3 Unicode scalar values")
            .build()
    })?;
    validate_description(&description, "command", file, src, &["description"])?;

    let mut routes = HashMap::new();
    let mut autocomplete = HashMap::new();

    let middleware_value = command.remove("middleware");
    let root_middleware = crate::parsers::parse_route_middleware(middleware_value.as_ref())
        .map_err(|message| {
            Error::manifest(file, src)
                .at(&["middleware"])
                .message(format!(
                    "command '{command_name}' has invalid middleware: {message}"
                ))
                .label("invalid middleware")
                .help("wrap the configuration with fn::distime::declare::middleware({ ... })")
                .build()
        })?;

    if root_middleware.defer == Some(crate::types::Defer::Update) {
        return Err(Error::manifest(file, src)
            .at(&["middleware", "defer"])
            .message("defer: update is only valid for message-component handlers")
            .label("invalid defer mode")
            .help("commands and subcommands must use ephemeral or public defer")
            .build());
    }
    if !root_middleware.params.is_empty()
        || root_middleware.limit.is_some()
        || root_middleware.ttl_secs.is_some()
    {
        return Err(Error::manifest(file, src)
            .at(&["middleware"])
            .message("command middleware supports defer and cooldown only")
            .label("unsupported middleware field")
            .help("limit, ttl, and params belong to interactive view components and modals")
            .build());
    }

    let root_render = match command.remove("render") {
        None => None,
        Some(Value::String(view)) => Some(view),
        Some(_) => {
            return Err(Error::manifest(file, src)
                .at(&["render"])
                .message("render must be a view name string")
                .label("invalid view")
                .build());
        }
    };
    for retired in ["steps", "defer", "cooldown"] {
        if command.contains_key(retired) {
            return Err(Error::manifest(file, src)
                .at(&[retired])
                .message(format!("'{retired}' is no longer command execution syntax"))
                .label("retired pipeline syntax")
                .help("declare executable behavior with DEFINE API; keep only the optional 'render' view name here")
                .build());
        }
    }

    for key in command.keys() {
        if DISCORD_COMMAND_KEYS.contains(&key.as_str()) {
            continue;
        }
        let help = match key.as_str() {
            "name" => "the command name comes from the file name".to_string(),
            "type" => "distime registers chat-input commands only".to_string(),
            _ => suggest(
                key.as_str(),
                &[
                    "description",
                    "options",
                    "steps",
                    "render",
                    "defer",
                    "cooldown",
                    "middleware",
                    "nsfw",
                    "default_member_permissions",
                ],
            )
            .map(|s| format!("did you mean '{s}'?"))
            .unwrap_or_else(|| {
                "distime sugar is harvested; anything left must be a Discord command field".into()
            }),
        };
        return Err(Error::manifest(file, src)
            .at(&[key])
            .message(format!("unknown command option '{key}'"))
            .label("unknown key")
            .help(help)
            .build());
    }

    let is_tree = |o: &Value| {
        o.get("type")
            .and_then(Value::as_str)
            .is_some_and(|t| t == "subcommand" || t == "subcommand_group")
    };
    let (has_subcommands, mixed_at) = match command.get("options") {
        Some(Value::Array(opts)) => (
            opts.iter().any(is_tree),
            opts.iter().position(|o| !is_tree(o)),
        ),
        Some(_) => {
            return Err(Error::manifest(file, src)
                .at(&["options"])
                .message("options must be an array")
                .label("invalid options")
                .build());
        }
        None => (false, None),
    };

    if has_subcommands {
        if middleware_value.is_some() {
            return Err(Error::manifest(file, src)
                .at(&["middleware"])
                .message("middleware belongs on executable subcommands, not a command group")
                .label("misplaced middleware")
                .help("move the typed middleware declaration onto each executable subcommand that needs it")
                .build());
        }
        if root_render.is_some() {
            return Err(Error::manifest(file, src)
                .at(&["render"])
                .message("render belongs on a leaf command or subcommand")
                .label("misplaced")
                .help("move it to the subcommand whose API response should be rendered")
                .build());
        }
        if let Some(bad) = mixed_at {
            return Err(Error::manifest(file, src)
                .at_path(&crate::sub(&["options".to_string()], bad.to_string()))
                .message("subcommands and plain parameters cannot share a level")
                .label("mixed tree")
                .help("Discord rejects this — wrap the parameters in a subcommand")
                .build());
        }
        if let Some(Value::Array(options)) = command.get_mut("options") {
            walk_options_tree(
                options,
                command_name,
                &mut routes,
                &mut autocomplete,
                file,
                src,
                &["options".to_string()],
            )?;
        }
    } else {
        routes.insert(
            command_name.to_string(),
            CommandRoute {
                id: command_id.to_owned(),
                render: root_render,
                middleware: root_middleware,
            },
        );
        if let Some(Value::Array(options)) = command.get_mut("options") {
            walk_param_options(
                options,
                command_name,
                &mut autocomplete,
                file,
                src,
                &["options".to_string()],
            )?;
        }
    }

    // The file IS the payload: whatever survived the harvest ships as-is.
    let mut payload = Value::Object(command);
    payload["name"] = json!(command_name);

    Ok(TransformedCommand {
        payload,
        routes,
        autocomplete,
    })
}
// ── Tree walking ────────────────────────────────────────────────────

/// Recursively walks Discord subcommands and replaces type strings with integers.
#[allow(clippy::too_many_arguments)]
fn walk_options_tree(
    options: &mut [Value],
    path: &str,
    routes: &mut HashMap<String, CommandRoute>,
    autocomplete: &mut HashMap<String, AutocompleteRef>,
    file: &str,
    src: &str,
    json_path: &[String],
) -> Result<()> {
    for (i, opt) in options.iter_mut().enumerate() {
        let opt_path = crate::sub(json_path, i.to_string());
        let refs: Vec<&str> = opt_path.iter().map(String::as_str).collect();
        let Some(obj) = opt.as_object_mut() else {
            return Err(Error::manifest(file, src)
                .at_path(&opt_path)
                .message("each option must be an object")
                .label("invalid option")
                .build());
        };

        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                Error::manifest(file, src)
                    .at_path(&crate::sub(&opt_path, "name"))
                    .message("option is missing 'name'")
                    .label("missing")
                    .build()
            })?
            .to_string();
        validate_name(&name, "option", file, src, &refs)?;

        let desc = obj
            .get("description")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                Error::manifest(file, src)
                    .at_path(&crate::sub(&opt_path, "description"))
                    .message(format!("option '{name}' is missing 'description'"))
                    .label("missing")
                    .help("Discord requires a 1–100 character description on every option")
                    .build()
            })?
            .to_string();
        validate_description(&desc, "option", file, src, &refs)?;

        let type_str = obj
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                Error::manifest(file, src)
                    .at_path(&crate::sub(&opt_path, "type"))
                    .message(format!("option '{name}' is missing 'type'"))
                    .label("missing")
                    .build()
            })?
            .to_string();

        let current_path = format!("{path}/{name}");

        match type_str.as_str() {
            "subcommand_group" => {
                if obj.contains_key("middleware") {
                    return Err(Error::manifest(file, src)
                        .at_path(&crate::sub(&opt_path, "middleware"))
                        .message("middleware belongs on an executable subcommand, not its group")
                        .label("misplaced middleware")
                        .build());
                }
                obj.insert("type".into(), json!(2));
                let children = match obj.get_mut("options") {
                    Some(Value::Array(children)) if !children.is_empty() => children,
                    _ => {
                        return Err(Error::manifest(file, src)
                            .at_path(&crate::sub(&opt_path, "options"))
                            .message(format!("subcommand group '{name}' has no subcommands"))
                            .label("empty group")
                            .help("a group must contain at least one subcommand")
                            .build());
                    }
                };
                walk_options_tree(
                    children,
                    &current_path,
                    routes,
                    autocomplete,
                    file,
                    src,
                    &crate::sub(&opt_path, "options"),
                )?;
            }
            "subcommand" => {
                obj.insert("type".into(), json!(1));
                let id = match obj.remove("id") {
                    Some(Value::String(id)) => id,
                    None => {
                        return Err(Error::manifest(file, src)
                            .at_path(&crate::sub(&opt_path, "id"))
                            .message(format!("subcommand '{name}' is missing 'id'"))
                            .label("missing id")
                            .help("each executable subcommand needs its own 3-scalar Distime ID")
                            .build());
                    }
                    Some(_) => {
                        return Err(Error::manifest(file, src)
                            .at_path(&crate::sub(&opt_path, "id"))
                            .message(format!("subcommand '{name}' id must be a string"))
                            .label("invalid id")
                            .build());
                    }
                };
                database::apis::validate_identifier(&id).map_err(|message| {
                    Error::manifest(file, src)
                        .at_path(&crate::sub(&opt_path, "id"))
                        .message(format!("subcommand '{name}' has an invalid ID: {message}"))
                        .label("invalid id")
                        .help("every Distime ID contains exactly 3 Unicode scalar values")
                        .build()
                })?;
                let middleware_value = obj.remove("middleware");
                let middleware = crate::parsers::parse_route_middleware(middleware_value.as_ref())
                    .map_err(|message| {
                        Error::manifest(file, src)
                            .at_path(&crate::sub(&opt_path, "middleware"))
                            .message(format!("subcommand '{name}' has invalid middleware: {message}"))
                            .label("invalid middleware")
                            .help("wrap the configuration with fn::distime::declare::middleware({ ... })")
                            .build()
                    })?;
                if middleware.defer == Some(crate::types::Defer::Update) {
                    return Err(Error::manifest(file, src)
                        .at_path(&crate::sub(&opt_path, "middleware"))
                        .message(format!("subcommand '{name}' cannot use defer: update"))
                        .label("invalid defer mode")
                        .help("defer: update is only valid for message-component handlers; use ephemeral or public here")
                        .build());
                }
                if !middleware.params.is_empty()
                    || middleware.limit.is_some()
                    || middleware.ttl_secs.is_some()
                {
                    return Err(Error::manifest(file, src)
                        .at_path(&crate::sub(&opt_path, "middleware"))
                        .message(format!(
                            "subcommand '{name}' middleware supports defer and cooldown only"
                        ))
                        .label("unsupported middleware field")
                        .help("limit, ttl, and params belong to interactive view components and modals")
                        .build());
                }
                let render = match obj.remove("render") {
                    None => None,
                    Some(Value::String(view)) => Some(view),
                    Some(_) => {
                        return Err(Error::manifest(file, src)
                            .at_path(&crate::sub(&opt_path, "render"))
                            .message("render must be a view name string")
                            .label("invalid view")
                            .build());
                    }
                };
                for retired in ["steps", "defer", "cooldown"] {
                    if obj.contains_key(retired) {
                        return Err(Error::manifest(file, src)
                            .at_path(&crate::sub(&opt_path, retired))
                            .message(format!("'{retired}' is no longer command execution syntax"))
                            .label("retired pipeline syntax")
                            .help("declare executable behavior with DEFINE API")
                            .build());
                    }
                }
                routes.insert(
                    current_path.clone(),
                    CommandRoute {
                        id,
                        render,
                        middleware,
                    },
                );

                if let Some(Value::Array(params)) = obj.get_mut("options") {
                    walk_param_options(
                        params,
                        &current_path,
                        autocomplete,
                        file,
                        src,
                        &crate::sub(&opt_path, "options"),
                    )?;
                }
            }
            other => {
                return Err(Error::manifest(file, src)
                    .at_path(&crate::sub(&opt_path, "type"))
                    .message(format!("'{other}' is not a subcommand or subcommand_group"))
                    .label("mixed tree")
                    .help("a level containing subcommands cannot also contain plain parameters")
                    .build());
            }
        }
    }
    Ok(())
}

/// Walks parameter options, replacing type strings and preserving Discord's
/// boolean autocomplete marker. The API resolver discovers the matching route.
fn walk_param_options(
    options: &mut [Value],
    command_path: &str,
    autocomplete: &mut HashMap<String, AutocompleteRef>,
    file: &str,
    src: &str,
    json_path: &[String],
) -> Result<()> {
    for (i, opt) in options.iter_mut().enumerate() {
        let opt_path = crate::sub(json_path, i.to_string());
        let refs: Vec<&str> = opt_path.iter().map(String::as_str).collect();
        let Some(obj) = opt.as_object_mut() else {
            return Err(Error::manifest(file, src)
                .at_path(&opt_path)
                .message("each option must be an object")
                .label("invalid option")
                .build());
        };

        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                Error::manifest(file, src)
                    .at_path(&crate::sub(&opt_path, "name"))
                    .message("option is missing 'name'")
                    .label("missing")
                    .build()
            })?
            .to_string();
        validate_name(&name, "option", file, src, &refs)?;

        let desc = obj
            .get("description")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                Error::manifest(file, src)
                    .at_path(&crate::sub(&opt_path, "description"))
                    .message(format!("option '{name}' is missing 'description'"))
                    .label("missing")
                    .help("Discord requires a 1–100 character description on every option")
                    .build()
            })?
            .to_string();
        validate_description(&desc, "option", file, src, &refs)?;

        let type_str = obj
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                Error::manifest(file, src)
                    .at_path(&crate::sub(&opt_path, "type"))
                    .message(format!("option '{name}' is missing 'type'"))
                    .label("missing")
                    .build()
            })?
            .to_string();

        let Some(type_int) = option_type_to_int(&type_str) else {
            return Err(Error::manifest(file, src)
                .at_path(&crate::sub(&opt_path, "type"))
                .message(format!("option '{name}' has unknown type '{type_str}'"))
                .label("unknown type")
                .help("expected: string, integer, boolean, user, channel, role, mentionable, number, attachment")
                .build());
        };
        if matches!(type_int, 1 | 2) {
            return Err(Error::manifest(file, src)
                .at_path(&crate::sub(&opt_path, "type"))
                .message(format!(
                    "option '{name}' is a subcommand inside a parameter list"
                ))
                .label("mixed tree")
                .help("subcommands and plain parameters cannot share a level")
                .build());
        }
        obj.insert("type".into(), json!(type_int));

        if let Some(ac_value) = obj.remove("autocomplete") {
            if !matches!(type_int, 3 | 4 | 10) {
                return Err(Error::manifest(file, src)
                    .at_path(&crate::sub(&opt_path, "autocomplete"))
                    .message(
                        "autocomplete is only supported for string, integer, and number options",
                    )
                    .label("invalid type")
                    .build());
            }

            let autocomplete_id = ac_value.as_str().ok_or_else(|| {
                Error::manifest(file, src)
                    .at_path(&crate::sub(&opt_path, "autocomplete"))
                    .message("autocomplete must be a 3-scalar Distime ID string")
                    .label("invalid autocomplete")
                    .help("set autocomplete to an ID, then define the matching API at /<id>")
                    .build()
            })?;
            database::apis::validate_identifier(autocomplete_id).map_err(|message| {
                Error::manifest(file, src)
                    .at_path(&crate::sub(&opt_path, "autocomplete"))
                    .message(format!("autocomplete has an invalid ID: {message}"))
                    .label("invalid id")
                    .help("every Distime ID contains exactly 3 Unicode scalar values")
                    .build()
            })?;

            autocomplete.insert(
                format!("{command_path}/{name}"),
                AutocompleteRef {
                    id: autocomplete_id.to_owned(),
                },
            );
            obj.insert("autocomplete".into(), json!(true));
        }

        for key in ["defer", "steps", "render", "cooldown"] {
            if obj.contains_key(key) {
                return Err(Error::manifest(file, src)
                    .at_path(&crate::sub(&opt_path, key))
                    .message(format!(
                        "{key} belongs on a command or subcommand, not on a parameter"
                    ))
                    .label("misplaced")
                    .build());
            }
        }
    }
    sort_options(options);
    Ok(())
}

fn validate_name(name: &str, kind: &str, file: &str, src: &str, path: &[&str]) -> Result<()> {
    if name.is_empty()
        || name.len() > 32
        || name.contains(':')
        || !name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
    {
        return Err(Error::manifest(file, src)
            .at(path)
            .message(format!(
                "{kind} name '{name}' must be 1-32 lowercase letters, numbers, '_' or '-'"
            ))
            .label("invalid name")
            .build());
    }
    Ok(())
}

fn validate_description(
    desc: &str,
    kind: &str,
    file: &str,
    src: &str,
    path: &[&str],
) -> Result<()> {
    let len = desc.chars().count();
    if !(1..=100).contains(&len) {
        return Err(Error::manifest(file, src)
            .at(path)
            .message(format!("{kind} description must be 1-100 characters"))
            .label("invalid description")
            .build());
    }
    Ok(())
}

fn sort_options(options: &mut [Value]) {
    options.sort_by_key(|o| !o.get("required").and_then(Value::as_bool).unwrap_or(false));
}

#[cfg(test)]
mod identifier_route_tests {
    use super::transform_command;
    use serde_json::json;

    #[test]
    fn command_and_autocomplete_use_independent_global_ids() {
        let transformed = transform_command(
            "buy",
            "cmd",
            "commands/buy.surql",
            r#"{
                "description": "Buy an item",
                "options": [{
                    "name": "item",
                    "description": "Which item?",
                    "type": "string",
                    "autocomplete": "ac3"
                }]
            }"#,
            "app",
        )
        .expect("command declaration should transform");

        assert_eq!(transformed.routes["buy"].id, "cmd");
        assert_eq!(transformed.autocomplete["buy/item"].id, "ac3");
        assert_eq!(
            transformed.payload["options"][0]["autocomplete"],
            json!(true)
        );
    }

    #[test]
    fn executable_subcommands_require_their_own_ids() {
        let transformed = transform_command(
            "admin",
            "adm",
            "commands/admin.surql",
            r#"{
                "description": "Administration",
                "options": [{
                    "name": "close",
                    "description": "Close the incident",
                    "type": "subcommand",
                    "id": "cls",
                    "options": []
                }]
            }"#,
            "app",
        )
        .expect("subcommand should transform");

        assert_eq!(transformed.routes["admin/close"].id, "cls");
        assert!(transformed.payload["options"][0].get("id").is_none());
    }

    #[test]
    fn root_command_middleware_is_typed_and_removed_from_discord_payload() {
        let transformed = transform_command(
            "buy",
            "cmd",
            "commands/buy.surql",
            r#"{
                "description": "Buy an item",
                "middleware": {
                    "$distime": "middleware",
                    "spec": {
                        "defer": "ephemeral",
                        "cooldown": { "mode": "user", "time": 5 }
                    }
                },
                "options": []
            }"#,
            "app",
        )
        .expect("typed command middleware should transform");

        let middleware = &transformed.routes["buy"].middleware;
        assert_eq!(middleware.defer, Some(crate::types::Defer::Ephemeral));
        assert_eq!(middleware.cooldown.expect("cooldown should exist").time, 5);
        assert!(transformed.payload.get("middleware").is_none());
    }

    #[test]
    fn subcommand_middleware_belongs_to_the_executable_leaf() {
        let transformed = transform_command(
            "admin",
            "adm",
            "commands/admin.surql",
            r#"{
                "description": "Administration",
                "options": [{
                    "name": "close",
                    "description": "Close the incident",
                    "type": "subcommand",
                    "id": "cls",
                    "middleware": {
                        "$distime": "middleware",
                        "spec": {
                            "defer": "ephemeral",
                            "cooldown": { "mode": "user", "time": 15 }
                        }
                    },
                    "options": []
                }]
            }"#,
            "app",
        )
        .expect("leaf middleware should transform");

        let middleware = &transformed.routes["admin/close"].middleware;
        assert_eq!(middleware.defer, Some(crate::types::Defer::Ephemeral));
        assert_eq!(middleware.cooldown.expect("cooldown should exist").time, 15);
        assert!(
            transformed.payload["options"][0]
                .get("middleware")
                .is_none()
        );
    }

    #[test]
    fn command_group_cannot_hide_middleware_above_its_executable_leaves() {
        let error = transform_command(
            "admin",
            "adm",
            "commands/admin.surql",
            r#"{
                "description": "Administration",
                "middleware": {
                    "$distime": "middleware",
                    "spec": { "defer": "ephemeral" }
                },
                "options": [{
                    "name": "close",
                    "description": "Close the incident",
                    "type": "subcommand",
                    "id": "cls",
                    "options": []
                }]
            }"#,
            "app",
        )
        .expect_err("command-tree middleware must live on executable leaves");
        assert!(error.to_string().contains("executable subcommands"));
    }

    #[test]
    fn command_middleware_rejects_update_defer() {
        let error = transform_command(
            "buy",
            "cmd",
            "commands/buy.surql",
            r#"{
                "description": "Buy an item",
                "middleware": {
                    "$distime": "middleware",
                    "spec": { "defer": "update" }
                }
            }"#,
            "app",
        )
        .expect_err("message-update defer cannot acknowledge a command");
        assert!(
            error
                .to_string()
                .contains("only valid for message-component handlers")
        );
    }

    #[test]
    fn command_middleware_rejects_component_state_fields() {
        let error = transform_command(
            "buy",
            "cmd",
            "commands/buy.surql",
            r#"{
                "description": "Buy an item",
                "middleware": {
                    "$distime": "middleware",
                    "spec": { "limit": 1 }
                }
            }"#,
            "app",
        )
        .expect_err("component state limits are not command middleware");
        assert!(
            error
                .to_string()
                .contains("supports defer and cooldown only")
        );
    }

    #[test]
    fn autocomplete_must_be_an_id_not_a_boolean() {
        let error = transform_command(
            "buy",
            "cmd",
            "commands/buy.surql",
            r#"{
                "description": "Buy an item",
                "options": [{
                    "name": "item",
                    "description": "Which item?",
                    "type": "string",
                    "autocomplete": true
                }]
            }"#,
            "app",
        )
        .expect_err("boolean autocomplete should be rejected");
        assert!(error.to_string().contains("3-scalar Distime ID"));
    }
}
