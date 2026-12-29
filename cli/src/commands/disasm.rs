use std::path::Path;

use diagnostics::{Error, Result};
use manifest::project;

use crate::components::ui;

fn route_param_type(kind: database::apis::ApiPathParamType) -> &'static str {
    match kind {
        database::apis::ApiPathParamType::String => "string",
        database::apis::ApiPathParamType::Int => "int",
        database::apis::ApiPathParamType::Float => "float",
        database::apis::ApiPathParamType::Bool => "bool",
    }
}

fn route_groups(unit: &project::SystemUnit) -> serde_json::Value {
    serde_json::json!({
        "commands": unit
            .api_routes
            .commands
            .iter()
            .map(|(name, route)| {
                serde_json::json!({
                    "name": name,
                    "api": route.api,
                    "render": route.render,
                })
            })
            .collect::<Vec<_>>(),
        "components": unit
            .api_routes
            .components
            .iter()
            .map(|(id, route)| serde_json::json!({ "id": id, "api": route.api }))
            .collect::<Vec<_>>(),
        "modals": unit
            .api_routes
            .modals
            .iter()
            .map(|(id, route)| serde_json::json!({ "id": id, "api": route.api }))
            .collect::<Vec<_>>(),
        "autocomplete": unit
            .api_routes
            .autocomplete
            .iter()
            .map(|(name, api)| serde_json::json!({ "name": name, "api": api }))
            .collect::<Vec<_>>(),
        "events": unit
            .api_routes
            .events
            .iter()
            .map(|route| {
                serde_json::json!({
                    "name": route.name,
                    "api": route.api,
                    "ignore_bots": route.ignore_bots,
                })
            })
            .collect::<Vec<_>>(),
        "jobs": unit
            .api_routes
            .jobs
            .values()
            .map(|route| {
                serde_json::json!({
                    "name": route.name,
                    "api": route.api,
                    "recurring": route.cron.is_some(),
                    "params": database::apis::parse_api_path(&route.api)
                        .map(|template| {
                            template
                                .params
                                .into_iter()
                                .map(|parameter| {
                                    serde_json::json!({
                                        "name": parameter.name,
                                        "type": route_param_type(parameter.kind),
                                    })
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default(),
                })
            })
            .collect::<Vec<_>>(),
    })
}

pub async fn run(target: Option<&str>, json: bool) -> Result<()> {
    let (mut units, mut errors) = project::inspect(Path::new("."));
    errors.extend(project::resolve_apis(&mut units, Path::new(".")).await);
    errors.extend(project::check_collisions(&units));
    if !errors.is_empty() {
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "errors": errors.iter().map(ToString::to_string).collect::<Vec<_>>(),
                }))
                .unwrap_or_default()
            );
            crate::failed();
        }
        return Err(Error::batch(errors));
    }
    let Some(unit) = units.first() else {
        return Err(Error::project(
            "no application resources were found",
            "create commands/, views/, api/, and migrations/ at the project root",
        ));
    };

    let routes = route_groups(unit);
    if let Some(target) = target {
        let route = target.trim_start_matches('/');
        let (kind, name) = route.split_once('/').unwrap_or(("commands", route));
        let section = match kind {
            "commands" | "command" => "commands",
            "components" | "component" => "components",
            "modals" | "modal" => "modals",
            "autocomplete" => "autocomplete",
            "events" | "event" => "events",
            "jobs" | "job" => "jobs",
            _ => {
                return Err(Error::project(
                    format!("unknown route kind '{kind}'"),
                    "use commands, components, modals, autocomplete, events, or jobs",
                ));
            }
        };
        let entry = routes[section].as_array().and_then(|entries| {
            entries.iter().find(|entry| {
                entry["name"].as_str() == Some(name) || entry["id"].as_str() == Some(name)
            })
        });
        let Some(entry) = entry else {
            return Err(Error::project(
                format!("no resolved API route '{kind}/{name}'"),
                "run distime disasm to list all executable routes",
            ));
        };
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "application": "app",
                    "route": format!("{kind}/{name}"),
                    "entry": entry,
                }))
                .unwrap_or_default()
            );
            return Ok(());
        }
        ui::rule(&format!("application · {kind}/{name}"));
        ui::code_block(&serde_json::to_string_pretty(entry).unwrap_or_default());
        return Ok(());
    }

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "application": "app",
                "routes": routes,
                "intents": unit.api_routes.intents,
                "assets": unit.assets.keys().collect::<Vec<_>>(),
                "errors": [],
            }))
            .unwrap_or_default()
        );
        return Ok(());
    }

    ui::header(
        "resolved application",
        "distime disasm",
        "The executable API routes resolved from the project root.",
    );
    for kind in [
        "commands",
        "components",
        "modals",
        "autocomplete",
        "events",
        "jobs",
    ] {
        let entries = routes[kind].as_array().cloned().unwrap_or_default();
        ui::section(kind);
        if entries.is_empty() {
            ui::note("No routes declared.");
        } else {
            for entry in entries {
                let name = entry["name"]
                    .as_str()
                    .or_else(|| entry["id"].as_str())
                    .unwrap_or("?");
                let api = entry["api"].as_str().unwrap_or("—");
                ui::fields(&[("route", name), ("API", api)]);
            }
        }
    }
    ui::section("runtime");
    ui::fields(&[
        ("intents", &format!("{:#x}", unit.api_routes.intents)),
        ("assets", &unit.assets.len().to_string()),
    ]);
    Ok(())
}
