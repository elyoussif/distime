use diagnostics::{Error, Result, suggest};

use crate::{
    parsers::{harvest_cooldown, harvest_defer, harvest_steps},
    types::{AutocompleteRef, CommandRoute, Defer, TransformedCommand, option_type_to_int},
};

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

/// Transforms a command JSON file into a TransformedCommand.
/// This is the single entry point called from build_routes.
pub fn transform_command(
    command_name: &str,
    file: &str,
    src: &str,
    system_name: &str,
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
    validate_description(&description, "command", file, src, &["description"])?;

    let mut routes = HashMap::new();
    let mut autocomplete = HashMap::new();

    let root_steps = harvest_steps(system_name, &mut command, file, src, &[])?;
    let root_render = command
        .remove("render")
        .and_then(|v| v.as_str().map(String::from));
    let root_defer = harvest_defer(&mut command, false, file, src, &[])?;
    let root_cooldown = harvest_cooldown(&mut command, file, src, &[])?;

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
        if !root_steps.is_empty() {
            return Err(Error::manifest(file, src)
                .at(&["steps"])
                .message("steps belong on a subcommand, not on the root of a subcommand tree")
                .label("misplaced")
                .help("give each subcommand its own steps")
                .build());
        }
        for (key, what) in [("render", "render"), ("cooldown", "cooldown")] {
            let present = match key {
                "render" => root_render.is_some(),
                _ => root_cooldown.is_some(),
            };
            if present {
                return Err(Error::manifest(file, src)
                    .at(&[key])
                    .message(format!(
                        "{what} belongs on a subcommand, not on a subcommand tree"
                    ))
                    .label("misplaced")
                    .help("move it onto the subcommand that actually runs")
                    .build());
            }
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
                system_name,
                command_name,
                &mut routes,
                &mut autocomplete,
                file,
                src,
                root_defer,
                &["options".to_string()],
            )?;
        }
    } else {
        if root_steps.is_empty() && root_render.is_none() {
            return Err(Error::manifest(file, src)
                .at(&["steps"])
                .message(format!(
                    "command '{command_name}' has no steps and no render"
                ))
                .label("nothing runs")
                .help("add \"steps\": [{ \"name\": \"handler_name\" }], or a \"render\"")
                .build());
        }
        routes.insert(
            command_name.to_string(),
            CommandRoute {
                defer: root_defer,
                steps: root_steps,
                render: root_render,
                cooldown: root_cooldown,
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

/// Recursively walks subcommand/group options, harvesting routes and
/// replacing type strings with Discord integers.
#[allow(clippy::too_many_arguments)]
fn walk_options_tree(
    options: &mut [Value],
    system_name: &str,
    path: &str,
    routes: &mut HashMap<String, CommandRoute>,
    autocomplete: &mut HashMap<String, AutocompleteRef>,
    file: &str,
    src: &str,
    inherited_defer: Option<Defer>,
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
                obj.insert("type".into(), json!(2));
                let group_defer = harvest_defer(obj, false, file, src, &opt_path)?;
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
                    system_name,
                    &current_path,
                    routes,
                    autocomplete,
                    file,
                    src,
                    group_defer.or(inherited_defer),
                    &crate::sub(&opt_path, "options"),
                )?;
            }
            "subcommand" => {
                obj.insert("type".into(), json!(1));
                let steps = harvest_steps(system_name, obj, file, src, &opt_path)?;
                let defer = harvest_defer(obj, false, file, src, &opt_path)?;
                let cooldown = harvest_cooldown(obj, file, src, &opt_path)?;
                let render = obj
                    .remove("render")
                    .and_then(|v| v.as_str().map(String::from));

                if steps.is_empty() && render.is_none() {
                    return Err(Error::manifest(file, src)
                        .at_path(&crate::sub(&opt_path, "steps"))
                        .message(format!("subcommand '{name}' has no steps and no render"))
                        .label("nothing runs")
                        .help(r#"add "steps": [{ "name": "handler_name" }], or a "render""#)
                        .build());
                }

                routes.insert(
                    current_path.clone(),
                    CommandRoute {
                        defer: defer.or(inherited_defer),
                        steps,
                        render,
                        cooldown,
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

/// Walks parameter options (non-subcommand), replacing type strings and
/// harvesting autocomplete handlers.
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

            let handler = match &ac_value {
                Value::String(h) => h.clone(),
                _ => {
                    return Err(Error::manifest(file, src)
                        .at_path(&crate::sub(&opt_path, "autocomplete"))
                        .message("autocomplete must be a handler name string")
                        .label("invalid autocomplete")
                        .build());
                }
            };

            if !database::functions::is_fn_name(&handler) || handler.contains("::") {
                return Err(Error::manifest(file, src)
                    .at_path(&crate::sub(&opt_path, "autocomplete"))
                    .message(format!("'{handler}' is not a function name"))
                    .label("invalid name")
                    .help("lowercase letters, numbers and '_' — no hyphens")
                    .build());
            }

            autocomplete.insert(
                format!("{command_path}/{name}"),
                AutocompleteRef { handler },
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
